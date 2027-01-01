package io.github.janoschbl.amboso

import android.Manifest
import android.content.Intent
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.PredictiveBackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Snackbar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.core.net.toUri
import androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

class MainActivity : ComponentActivity() {
    private val model: Model by viewModels()

    override fun onCreate(state: Bundle?) {
        installSplashScreen().setKeepOnScreenCondition { !model.ready }
        super.onCreate(state)
        enableEdgeToEdge()
        if (state == null) arrive(intent)
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                AmbosoApp.visible = true
                try {
                    model.follow()
                } finally {
                    AmbosoApp.visible = false
                }
            }
        }
        setContent { AmbosoTheme { App(model) } }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        arrive(intent)
    }

    /** From a notification. */
    private fun arrive(intent: Intent) {
        val row = intent.getStringExtra("row") ?: return
        intent.removeExtra("row")
        runCatching { json.decodeFromString<Row>(row) }.onSuccess { found ->
            lifecycleScope.launch {
                if (AmbosoApp.signedIn.await() == null) return@launch
                model.stack.clear()
                model.tab = 0
                model.open(found)
                if (found.number == 0L && found.url.isNotEmpty()) browse(this@MainActivity, found.url)
            }
        }
    }
}

fun browse(context: android.content.Context, url: String) {
    val address = url.toUri()
    // Texts of other people decide what is in here, so only web addresses leave the app.
    if (address.scheme != "https" && address.scheme != "http") return
    runCatching { CustomTabsIntent.Builder().setShowTitle(true).build().launchUrl(context, address) }
        .recoverCatching { context.startActivity(Intent(Intent.ACTION_VIEW, address)) }
}

@Composable
fun App(model: Model) {
    val context = LocalContext.current
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(Unit) {
        while (true) {
            now = System.currentTimeMillis()
            delay(30_000)
        }
    }
    val open: (String) -> Unit = remember(model) {
        { url ->
            model.act {
                when (val target = Core.ask<Target?>("link", "url" to url)) {
                    null -> browse(context, url)
                    else -> model.open(Screen.Talk(target.repo, target.number, target.anchor))
                }
            }
        }
    }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {}
    LaunchedEffect(model.account != null) {
        // Once, after signing in. Whoever says no finds the button in the settings.
        if (model.account != null && Build.VERSION.SDK_INT >= 33 && !Watch.allowed(context) && Watch.firstTime(context)) {
            ask.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }
    CompositionLocalProvider(
        LocalNow provides now,
        LocalOpen provides open,
        LocalZoom provides { model.open(Screen.Picture(it)) },
    ) {
        Box(Modifier.fillMaxSize().background(p.background)) {
            if (model.ready) {
                if (model.account == null) Login(model, null) else Pages(model)
            }
            model.message?.let { text ->
                LaunchedEffect(text) {
                    delay(5000)
                    model.message = null
                }
                Snackbar(
                    Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(16.dp),
                    shape = RoundedCornerShape(12.dp),
                    containerColor = p.raised,
                    contentColor = p.text,
                ) { androidx.compose.material3.Text(text) }
            }
        }
    }
}

/** A page on its way in or out. 0 is there, 1 is out to the right. */
private class Leaf(val screen: Screen, val id: Long, start: Float) {
    val slide = Animatable(start)
}

/** The pages on top of each other. A page slides in from the right, and back follows the finger. */
@Composable
private fun Pages(model: Model) {
    val scope = rememberCoroutineScope()
    val holder = rememberSaveableStateHolder()
    val leaves = remember { mutableStateListOf<Leaf>().apply { model.stack.forEach { add(Leaf(it, nextId++, 0f)) } } }
    LaunchedEffect(model.stack.toList()) {
        val wanted = model.stack.toList()
        var same = 0
        while (same < wanted.size && same < leaves.size && leaves[same].screen == wanted[same]) same++
        val gone = leaves.drop(same)
        val added = wanted.drop(same).map { Leaf(it, nextId++, 1f) }
        leaves.addAll(added)
        gone.forEach { leaf ->
            scope.launch {
                leaf.slide.animateTo(1f, spring(stiffness = 700f))
                leaves.remove(leaf)
                holder.removeState(leaf.id)
            }
        }
        added.forEach { leaf -> scope.launch { leaf.slide.animateTo(0f, spring(stiffness = 700f)) } }
    }
    PredictiveBackHandler(model.stack.isNotEmpty()) { progress ->
        val top = leaves.lastOrNull { it.screen == model.stack.lastOrNull() }
        try {
            progress.collect { top?.slide?.snapTo(it.progress * 0.35f) }
            model.back()
        } catch (stopped: CancellationException) {
            scope.launch { top?.slide?.animateTo(0f) }
            throw stopped
        }
    }
    // What is fully covered is not drawn, but it keeps its place.
    val covered = leaves.indexOfLast { it.slide.value == 0f && !it.slide.isRunning }
    if (covered < 0) {
        holder.SaveableStateProvider("home") {
            Box(Modifier.fillMaxSize().graphicsLayer { translationX = -size.width * 0.18f * (1 - front(leaves)) }) {
                Home(model)
            }
        }
    }
    leaves.forEachIndexed { index, leaf ->
        if (index >= covered) key(leaf.id) {
            holder.SaveableStateProvider(leaf.id) {
                Box(
                    Modifier.fillMaxSize()
                        .graphicsLayer {
                            translationX = size.width * leaf.slide.value
                            shadowElevation = if (leaf.slide.value > 0f) 24f else 0f
                        }
                        .background(p.background)
                        // Taps must not fall through to the page below.
                        .pointerInput(Unit) {},
                ) { Page(model, leaf.screen) }
            }
        }
    }
}

private var nextId = 1L

private fun front(leaves: List<Leaf>) = leaves.minOfOrNull { it.slide.value } ?: 1f

@Composable
private fun Page(model: Model, screen: Screen) {
    when (screen) {
        is Screen.Talk -> TalkPage(model, screen)
        is Screen.RepoPage -> RepoPage(model, screen.name)
        is Screen.Picture -> PicturePage(model, screen.url)
        Screen.Search -> SearchPage(model)
        Screen.Settings -> SettingsPage(model)
        Screen.Login -> Login(model) { model.back() }
    }
}

