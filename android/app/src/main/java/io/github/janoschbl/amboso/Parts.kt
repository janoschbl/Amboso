package io.github.janoschbl.amboso

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row as Across
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import java.text.DateFormat
import java.util.Date

/** The time by the minute, so that "5 min" becomes "6 min" without a reload. */
val LocalNow = compositionLocalOf { System.currentTimeMillis() }

@Composable
fun ago(time: Long): String {
    val minutes = ((LocalNow.current - time) / 60_000).coerceAtLeast(0)
    return when {
        minutes < 1 -> t("jetzt", "now")
        minutes < 60 -> "$minutes min"
        minutes < 1440 -> "${minutes / 60} ${t("Std.", "h")}"
        minutes < 10080 -> "${minutes / 1440} ${t("Tg.", "d")}"
        else -> DateFormat.getDateInstance(DateFormat.SHORT).format(Date(time))
    }
}

@Composable
fun Glyph(name: String, color: Color = p.muted, size: Dp = 16.dp, modifier: Modifier = Modifier, says: String? = null) {
    Icon(octicon(name), says, modifier.size(size), tint = color)
}

@Composable
fun tone(name: String) = when (name) {
    "good" -> p.green
    "bad" -> p.red
    "warn" -> p.amber
    "merged" -> p.merged
    else -> p.muted
}

class StateLook(val icon: String, val color: Color, val label: String)

@Composable
fun stateLook(kind: String, state: String): StateLook = when {
    kind == "other" -> StateLook("bell", p.muted, "")
    state == "merged" -> StateLook("git-merge", p.merged, t("Gemergt", "Merged"))
    state == "draft" -> StateLook("git-pull-request-draft", p.faint, t("Entwurf", "Draft"))
    kind == "pull" && state == "closed" ->
        StateLook("git-pull-request-closed", p.red, t("Geschlossen", "Closed"))
    kind == "pull" -> StateLook("git-pull-request", p.green, t("Offen", "Open"))
    state == "closed" -> StateLook("issue-closed", p.merged, t("Geschlossen", "Closed"))
    else -> StateLook("issue-opened", p.green, t("Offen", "Open"))
}

@Composable
fun IconAction(name: String, says: String, color: Color = p.soft, enabled: Boolean = true, onClick: () -> Unit) {
    Box(
        Modifier
            .size(48.dp)
            .clip(RoundedCornerShape(24.dp))
            .clickable(enabled, says, Role.Button, onClick = onClick),
        Alignment.Center,
    ) {
        Glyph(name, if (enabled) color else p.borderStrong, 20.dp, says = says)
    }
}

@Composable
fun Action(
    text: String,
    modifier: Modifier = Modifier,
    main: Boolean = false,
    color: Color = p.text,
    icon: String? = null,
    enabled: Boolean = true,
    onClick: () -> Unit,
) {
    val fill = if (main && enabled) p.accent else p.raised
    val ink = if (!enabled) p.faint else if (main) p.onAccent else color
    Across(
        modifier
            .clip(RoundedCornerShape(12.dp))
            .background(fill)
            .clickable(enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = 16.dp, vertical = 13.dp),
        Arrangement.Center,
        Alignment.CenterVertically,
    ) {
        if (icon != null) {
            Glyph(icon, ink, 16.dp)
            Spacer(Modifier.width(8.dp))
        }
        Text(text, color = ink, style = MaterialTheme.typography.labelLarge, maxLines = 1)
    }
}

@Composable
fun Empty(icon: String, title: String, text: String = "", action: String? = null, onClick: () -> Unit = {}) {
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 40.dp, vertical = 72.dp),
        Arrangement.Center,
        Alignment.CenterHorizontally,
    ) {
        Glyph(icon, p.borderStrong, 36.dp)
        Spacer(Modifier.height(16.dp))
        Text(title, style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center)
        if (text.isNotEmpty()) {
            Spacer(Modifier.height(4.dp))
            Text(text, style = MaterialTheme.typography.bodySmall, textAlign = TextAlign.Center)
        }
        if (action != null) {
            Spacer(Modifier.height(20.dp))
            Action(action, onClick = onClick)
        }
    }
}

/** The bar at the top of every page but the first. */
@Composable
fun TopBar(title: String, subtitle: String = "", onBack: () -> Unit, actions: @Composable () -> Unit = {}) {
    Across(Modifier.fillMaxWidth().height(56.dp).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        IconAction("arrow-left", t("Zurück", "Back"), onClick = onBack)
        Column(Modifier.weight(1f).padding(horizontal = 4.dp)) {
            Text(title, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (subtitle.isNotEmpty()) {
                Text(subtitle, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        actions()
    }
}

/** A few choices next to each other, one of them taken. */
@Composable
fun Choice(names: List<String>, chosen: Int, modifier: Modifier = Modifier, onChoose: (Int) -> Unit) {
    Across(modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(p.raised).padding(3.dp)) {
        names.forEachIndexed { index, name ->
            val on = index == chosen
            Box(
                Modifier
                    .weight(1f)
                    .clip(RoundedCornerShape(10.dp))
                    .background(if (on) p.surface else Color.Transparent)
                    .clickable(role = Role.Tab) { onChoose(index) }
                    .padding(vertical = 10.dp),
                Alignment.Center,
            ) {
                Text(
                    name,
                    color = if (on) p.text else p.muted,
                    style = MaterialTheme.typography.labelLarge,
                    maxLines = 1,
                )
            }
        }
    }
}
