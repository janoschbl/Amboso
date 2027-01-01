package io.github.janoschbl.amboso

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** One sign-in at a time. It belongs to the app, not to a screen that may be gone when the browser is done. */
object SignIn {
    var busy by mutableStateOf(false)
        private set
    var error by mutableStateOf<String?>(null)

    /** Signed in, already kept safe, and not yet on the screen. */
    val done = MutableStateFlow<Account?>(null)

    fun withBrowser(activity: Context, address: String) = run {
        val app = activity.applicationContext
        val page = Core.ask<String>("sign_in", "address" to address)
        // Before the browser covers the app: a service may only start while it is in front.
        runCatching { ContextCompat.startForegroundService(app, Intent(app, SignInService::class.java)) }
        browse(activity, page)
        Core.ask<Account>("signed_in")
    }

    fun withToken(address: String, token: String) = run {
        Core.ask<Account>("use_token", "address" to address, "token" to token)
    }

    fun cancel() {
        AmbosoApp.scope.launch { runCatching { Core.tell("cancel") } }
    }

    private fun run(work: suspend () -> Account) {
        if (busy) return
        busy = true
        error = null
        AmbosoApp.scope.launch(Dispatchers.Main) {
            try {
                val account = work()
                withContext(Dispatchers.IO) { Vault.use(account) }
                done.value = account
            } catch (problem: Exception) {
                error = problem.message
            } finally {
                busy = false
                SignInService.stop()
            }
        }
    }
}

/**
 * Keeps the app awake while the browser is in front. Android freezes other apps in the background
 * after some seconds, and a frozen app cannot answer the browser when it comes back with the login.
 */
class SignInService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, id: Int): Int {
        val manager = getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL, t("Anmeldung", "Sign-in"), NotificationManager.IMPORTANCE_LOW),
        )
        val back = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE,
        )
        val note = NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_note)
            .setColor(0xFFCE6A3B.toInt())
            .setContentTitle(t("Anmeldung läuft", "Signing in"))
            .setContentText(t("Amboso wartet auf den Browser.", "Amboso is waiting for the browser."))
            .setContentIntent(back)
            .build()
        val type = if (Build.VERSION.SDK_INT >= 34) ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0
        ServiceCompat.startForeground(this, 1, note, type)
        running = this
        // The sign-in may be over before the service has started.
        if (!SignIn.busy) stop()
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        running = null
    }

    companion object {
        private const val CHANNEL = "sign-in"

        /** Only touched on the main thread. */
        private var running: SignInService? = null

        fun stop() {
            running?.let {
                ServiceCompat.stopForeground(it, ServiceCompat.STOP_FOREGROUND_REMOVE)
                it.stopSelf()
            }
        }
    }
}
