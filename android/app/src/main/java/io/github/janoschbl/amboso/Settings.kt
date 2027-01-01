package io.github.janoschbl.amboso

import android.Manifest
import android.annotation.SuppressLint
import android.content.Intent
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row as Across
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.core.net.toUri
import androidx.lifecycle.compose.LifecycleResumeEffect
import kotlinx.coroutines.Dispatchers

@Composable
fun Login(model: Model, onBack: (() -> Unit)?) {
    val context = LocalContext.current
    var address by rememberSaveable { mutableStateOf("") }
    var token by remember { mutableStateOf("") }
    var withToken by rememberSaveable { mutableStateOf(false) }
    DisposableEffect(Unit) { onDispose { SignIn.error = null } }
    Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().imePadding()) {
        if (onBack != null) TopBar(t("Konto hinzufügen", "Add account"), onBack = onBack)
        Column(
            Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 28.dp, vertical = 40.dp),
            Arrangement.Center,
        ) {
            Glyph("amboso", p.accent, 60.dp)
            Spacer(Modifier.height(20.dp))
            Text("Amboso", style = MaterialTheme.typography.titleLarge)
            Text(
                t("Pull Requests, Issues und Benachrichtigungen von deinem Forgejo.", "Pull requests, issues and notifications from your Forgejo."),
                color = p.muted, style = MaterialTheme.typography.bodyLarge,
            )
            Spacer(Modifier.height(32.dp))
            val plain = KeyboardOptions(keyboardType = KeyboardType.Uri, autoCorrectEnabled = false)
            Input(address, { address = it }, "git.example.org", Modifier.fillMaxWidth(), options = plain, single = true)
            if (withToken) {
                Spacer(Modifier.height(10.dp))
                Input(
                    token, { token = it }, t("Zugangstoken", "Access token"), Modifier.fillMaxWidth(),
                    options = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
                    secret = true, single = true,
                )
            }
            SignIn.error?.let { Text(it, Modifier.padding(top = 12.dp), color = p.red, style = MaterialTheme.typography.bodyMedium) }
            Spacer(Modifier.height(16.dp))
            if (SignIn.busy) {
                Across(Modifier.fillMaxWidth(), Arrangement.SpaceBetween, Alignment.CenterVertically) {
                    CircularProgressIndicator(Modifier.size(22.dp), p.accent, 2.5.dp)
                    Action(t("Abbrechen", "Cancel")) { SignIn.cancel() }
                }
            } else {
                Action(
                    if (withToken) t("Anmelden", "Sign in") else t("Im Browser anmelden", "Sign in with browser"),
                    Modifier.fillMaxWidth(), true, enabled = address.isNotBlank() && (!withToken || token.isNotBlank()),
                ) { if (withToken) SignIn.withToken(address, token) else SignIn.withBrowser(context, address) }
                Text(
                    if (withToken) t("Lieber im Browser anmelden", "Use the browser instead") else t("Zugangstoken verwenden", "Use an access token"),
                    Modifier.fillMaxWidth().padding(top = 6.dp).clip(RoundedCornerShape(12.dp)).clickable { withToken = !withToken }.padding(14.dp),
                    color = p.muted, textAlign = TextAlign.Center, style = MaterialTheme.typography.bodyMedium,
                )
            }
        }
    }
}

@SuppressLint("BatteryLife")
@Composable
fun SettingsPage(model: Model) {
    val context = LocalContext.current
    val type = MaterialTheme.typography
    var allowed by remember { mutableStateOf(Watch.allowed(context)) }
    var free by remember { mutableStateOf(true) }
    var every by remember { mutableIntStateOf(Watch.every(context)) }
    val accounts by produceState(listOfNotNull(model.account), model.account) {
        value = kotlinx.coroutines.withContext(Dispatchers.IO) { Vault.accounts() }
    }
    LifecycleResumeEffect(Unit) {
        allowed = Watch.allowed(context)
        free = context.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(context.packageName)
        onPauseOrDispose {}
    }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { yes ->
        allowed = yes
        // Asked twice already: the system shows nothing any more, only its settings help.
        if (!yes) context.startActivity(
            Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName),
        )
    }
    Column(Modifier.fillMaxSize().statusBarsPadding()) {
        TopBar(t("Einstellungen", "Settings"), onBack = model::back)
        Column(Modifier.verticalScroll(rememberScrollState()).navigationBarsPadding().padding(horizontal = 20.dp, vertical = 8.dp)) {
            Text(t("Benachrichtigungen", "Notifications"), color = p.muted, style = type.labelLarge)
            Spacer(Modifier.height(10.dp))
            if (!allowed && Build.VERSION.SDK_INT >= 33) {
                Action(t("Benachrichtigungen erlauben", "Allow notifications"), Modifier.fillMaxWidth(), true, icon = "bell") {
                    ask.launch(Manifest.permission.POST_NOTIFICATIONS)
                }
                Spacer(Modifier.height(12.dp))
            }
            val steps = listOf(1, 5, 15, 0)
            Choice(steps.map { if (it == 0) t("Aus", "Off") else "$it min" }, steps.indexOf(every).coerceAtLeast(0)) {
                every = steps[it]
                Watch.setEvery(context, every)
            }
            Text(
                t(
                    "So oft fragt Amboso deinen Server, auch wenn die App zu ist. Kein anderer Dienst ist beteiligt. Öfter kostet mehr Akku.",
                    "How often Amboso asks your server, also while the app is closed. No other service is involved. More often costs more battery.",
                ),
                Modifier.padding(top = 10.dp), style = type.bodySmall,
            )
            if (!free && every in 1..14) {
                Spacer(Modifier.height(12.dp))
                Action(t("Ohne Akku-Beschränkung laufen lassen", "Run without battery limits"), Modifier.fillMaxWidth(), icon = "clock") {
                    context.startActivity(
                        Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, "package:${context.packageName}".toUri()),
                    )
                }
                Text(
                    t("Sonst verzögert Android die Abfragen, wenn das Handy lange liegt.", "Otherwise Android delays the checks when the phone lies still for long."),
                    Modifier.padding(top = 8.dp), style = type.bodySmall,
                )
            }
            Spacer(Modifier.height(28.dp))
            Text(t("Konten", "Accounts"), color = p.muted, style = type.labelLarge)
            Spacer(Modifier.height(6.dp))
            for (account in accounts) {
                val on = account.key == model.account?.key
                Across(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable(!on) { model.switchTo(account.key) }.padding(vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Avatar(Person(account.login, account.avatar), 36.dp)
                    Spacer(Modifier.width(14.dp))
                    Column(Modifier.weight(1f)) {
                        Text(account.login, style = type.bodyLarge)
                        Text(account.host, style = type.bodySmall)
                    }
                    if (on) Glyph("check", p.accentText, 18.dp, says = t("Aktiv", "Active"))
                }
            }
            Spacer(Modifier.height(10.dp))
            Action(t("Konto hinzufügen", "Add account"), Modifier.fillMaxWidth(), icon = "plus") { model.open(Screen.Login) }
            Spacer(Modifier.height(8.dp))
            Action(t("Abmelden", "Sign out"), Modifier.fillMaxWidth(), color = p.red, icon = "sign-out") { model.signOut() }
        }
    }
}

/** A picture over the whole screen. Pinch or tap twice to zoom. */
@Composable
fun PicturePage(model: Model, url: String) {
    val picture by produceState<ImageBitmap?>(Pictures.now(url, 1080), url) { value = Pictures.load(url, 2160) ?: value }
    var scale by remember { mutableFloatStateOf(1f) }
    var shift by remember { mutableStateOf(Offset.Zero) }
    Box(
        Modifier.fillMaxSize().background(Color.Black)
            .pointerInput(Unit) {
                detectTransformGestures { center, pan, zoom, _ ->
                    val next = (scale * zoom).coerceIn(1f, 8f)
                    val middle = Offset(size.width / 2f, size.height / 2f)
                    // The point between the fingers stays there.
                    shift = if (next == 1f) Offset.Zero else (shift - (center - middle)) * (next / scale) + (center - middle) + pan
                    scale = next
                }
            }
            .pointerInput(Unit) {
                detectTapGestures(onDoubleTap = { at ->
                    val middle = Offset(size.width / 2f, size.height / 2f)
                    if (scale > 1f) {
                        scale = 1f
                        shift = Offset.Zero
                    } else {
                        scale = 2.5f
                        shift = (at - middle) * -1.5f
                    }
                })
            },
        Alignment.Center,
    ) {
        picture?.let {
            Image(it, t("Bild", "Image"), Modifier.fillMaxSize().graphicsLayer {
                scaleX = scale
                scaleY = scale
                translationX = shift.x
                translationY = shift.y
            })
        } ?: CircularProgressIndicator(Modifier.size(26.dp), p.accent, 2.5.dp)
        Box(Modifier.align(Alignment.TopStart).statusBarsPadding().padding(4.dp)) {
            IconAction("x", t("Schließen", "Close"), Color.White, onClick = model::back)
        }
    }
}
