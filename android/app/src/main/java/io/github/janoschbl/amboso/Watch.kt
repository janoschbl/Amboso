package io.github.janoschbl.amboso

import android.Manifest
import android.app.AlarmManager
import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapShader
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Shader
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.os.SystemClock
import androidx.core.app.NotificationCompat
import androidx.core.app.Person as Sender
import androidx.core.content.ContextCompat
import androidx.core.graphics.drawable.IconCompat
import androidx.core.net.toUri
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.NetworkType
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull

class AmbosoApp : Application() {
    override fun onCreate() {
        super.onCreate()
        Vault.open(this)
        Pictures.open(cacheDir)
        Native.start(filesDir.path + "/kept", german)
        Watch.channels(this)
        scope.launch {
            // A login nobody can read any more means signing in again, not waiting forever.
            val account = Vault.accounts().firstOrNull()?.takeIf { runCatching { resume(it) }.isSuccess }
            signedIn.complete(account)
            if (account != null) Watch.begin(this@AmbosoApp)
            Pictures.tidy()
        }
    }

    companion object {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

        /** Done once Rust knows the login, `null` when there is none. */
        val signedIn = CompletableDeferred<Account?>()

        /** Whether somebody is looking. Then the lists show what is new, not a notification. */
        @Volatile var visible = false
    }
}

/** Rust uses this login from here on. */
fun resume(account: Account) {
    Core.raw("resume", json.encodeToString(account))
}

/** Looks for news while nobody has the app open. */
object Watch {
    private const val CHANNEL = "news"
    private const val MENTIONS = "mentions"
    private const val GROUP = "news"
    private val one = Mutex()

    fun channels(context: Context) {
        val manager = context.getSystemService(NotificationManager::class.java)
        val high = NotificationManager.IMPORTANCE_HIGH
        manager.createNotificationChannels(
            listOf(
                NotificationChannel(MENTIONS, t("Erwähnungen und Reviews", "Mentions and reviews"), high),
                NotificationChannel(CHANNEL, t("Alles andere", "Everything else"), high),
            ),
        )
    }

    private fun settings(context: Context) = context.getSharedPreferences("settings", Context.MODE_PRIVATE)

    /** True once: whether to ask for the permission without being told to. */
    fun firstTime(context: Context): Boolean {
        val first = !settings(context).getBoolean("asked", false)
        if (first) settings(context).edit().putBoolean("asked", true).apply()
        return first
    }

    /** Minutes between two looks, 0 for none. */
    fun every(context: Context) = settings(context).getInt("every", 1)

    fun setEvery(context: Context, minutes: Int) {
        settings(context).edit().putInt("every", minutes).apply()
        begin(context)
    }

    fun begin(context: Context) {
        plan(context)
        val work = WorkManager.getInstance(context)
        if (every(context) == 0) {
            work.cancelUniqueWork("watch")
            return
        }
        // A second leg to stand on, should the system drop the alarm.
        work.enqueueUniquePeriodicWork(
            "watch",
            ExistingPeriodicWorkPolicy.KEEP,
            PeriodicWorkRequestBuilder<WatchWorker>(15, TimeUnit.MINUTES)
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                .build(),
        )
    }

    fun end(context: Context) {
        context.getSystemService(AlarmManager::class.java).cancel(alarm(context))
        WorkManager.getInstance(context).cancelUniqueWork("watch")
        context.getSystemService(NotificationManager::class.java).cancelAll()
    }

    private fun alarm(context: Context) = PendingIntent.getBroadcast(
        context,
        0,
        Intent(context, WatchReceiver::class.java),
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
    )

    /** Sets the next look. Each one sets the one after it. */
    fun plan(context: Context) {
        val alarms = context.getSystemService(AlarmManager::class.java)
        val minutes = every(context)
        if (minutes == 0) return alarms.cancel(alarm(context))
        val at = SystemClock.elapsedRealtime() + minutes * 60_000L
        val type = AlarmManager.ELAPSED_REALTIME_WAKEUP
        if (Build.VERSION.SDK_INT < 31 || alarms.canScheduleExactAlarms()) {
            alarms.setExactAndAllowWhileIdle(type, at, alarm(context))
        } else {
            alarms.setAndAllowWhileIdle(type, at, alarm(context))
        }
    }

    suspend fun look(context: Context) = one.withLock {
        if (AmbosoApp.signedIn.await() == null && Vault.accounts().isEmpty()) return@withLock
        val news = Core.ask<News>("news")
        val manager = context.getSystemService(NotificationManager::class.java)
        // Read on another device: gone here as well.
        manager.activeNotifications
            .filter { it.tag == GROUP && it.id != 0 && it.id.toLong() !in news.unread.map { id -> id.toInt().toLong() } }
            .forEach { manager.cancel(it.tag, it.id) }
        if (!AmbosoApp.visible) news.rows.forEach { show(context, manager, it) }
        if (manager.activeNotifications.none { it.tag == GROUP && it.id != 0 }) manager.cancel(GROUP, 0)
        // Tapping one should show the new entry at once, so it is fetched while the phone is awake anyway.
        news.rows.filter { it.number > 0 }.take(3).forEach {
            runCatching { Core.tell("conversation", "repo" to it.repo, "number" to it.number) }
        }
    }

    /** Read in the app: the notification has done its job. */
    fun drop(context: Context, id: Long) =
        context.getSystemService(NotificationManager::class.java).cancel(GROUP, id.toInt())

    fun allowed(context: Context) = Build.VERSION.SDK_INT < 33 ||
        ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
        PackageManager.PERMISSION_GRANTED

    private fun show(context: Context, manager: NotificationManager, row: Row) {
        if (!allowed(context)) return
        val open = Intent(context, MainActivity::class.java)
            .setAction(Intent.ACTION_VIEW)
            // Two intents are the same to the system unless their address differs.
            .setData("amboso-open:${row.id}/${row.time}".toUri())
            .putExtra("row", json.encodeToString(row))
        val click = PendingIntent.getActivity(
            context,
            row.id.toInt(),
            open,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val number = if (row.number > 0) " #${row.number}" else ""
        val who = row.who.ifEmpty { row.repo }
        val icon = Pictures.bytes(row.avatar)?.let { decode(it, 128) }?.let(::round)
        val sender = Sender.Builder().setName(who).setKey(who)
            .apply { if (icon != null) setIcon(IconCompat.createWithBitmap(icon)) }
            .build()
        val style = NotificationCompat.MessagingStyle(Sender.Builder().setName(t("Du", "You")).build())
            .setConversationTitle("${row.title}$number")
            .setGroupConversation(true)
            .addMessage(row.text.ifEmpty { row.title }, row.time, sender)
        val channel = if (row.mention || row.review) MENTIONS else CHANNEL
        manager.notify(
            GROUP,
            row.id.toInt(),
            NotificationCompat.Builder(context, channel)
                .setSmallIcon(R.drawable.ic_note)
                .setColor(0xFFCE6A3B.toInt())
                .setStyle(style)
                .setLargeIcon(icon)
                .setSubText(row.repo)
                .setContentIntent(click)
                .setAutoCancel(true)
                .setCategory(NotificationCompat.CATEGORY_MESSAGE)
                .setGroup(GROUP)
                .addAction(0, t("Als gelesen markieren", "Mark as read"), read(context, row.id))
                .build(),
        )
        manager.notify(
            GROUP,
            0,
            NotificationCompat.Builder(context, CHANNEL)
                .setSmallIcon(R.drawable.ic_note)
                .setColor(0xFFCE6A3B.toInt())
                .setGroup(GROUP)
                .setGroupSummary(true)
                .setAutoCancel(true)
                .setGroupAlertBehavior(NotificationCompat.GROUP_ALERT_CHILDREN)
                .build(),
        )
    }

    private fun read(context: Context, id: Long) = PendingIntent.getBroadcast(
        context,
        id.toInt(),
        Intent(context, WatchReceiver::class.java).setAction("read").setData(Uri.parse("amboso-read:$id")).putExtra("id", id),
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
    )

    private fun round(picture: Bitmap): Bitmap {
        val size = minOf(picture.width, picture.height)
        val out = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG)
        paint.shader = BitmapShader(picture, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP)
        Canvas(out).drawCircle(size / 2f, size / 2f, size / 2f, paint)
        return out
    }
}

/** The alarm, a restart of the phone, an update of the app, and the button of a notification. */
class WatchReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val app = context.applicationContext
        val pending = goAsync()
        val lock = app.getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "amboso:watch")
        lock.acquire(30_000)
        AmbosoApp.scope.launch {
            try {
                if (intent.action == "read") {
                    val id = intent.getLongExtra("id", 0)
                    app.getSystemService(NotificationManager::class.java).cancel("news", id.toInt())
                    AmbosoApp.signedIn.await()
                    runCatching { Core.tell("read", "id" to id) }
                } else {
                    Watch.plan(app)
                    withTimeoutOrNull(25_000) { runCatching { Watch.look(app) } }
                }
            } finally {
                if (lock.isHeld) lock.release()
                pending.finish()
            }
        }
    }
}

class WatchWorker(context: Context, parameters: WorkerParameters) : CoroutineWorker(context, parameters) {
    override suspend fun doWork(): Result {
        Watch.plan(applicationContext)
        return if (runCatching { Watch.look(applicationContext) }.isSuccess) Result.success() else Result.retry()
    }
}
