package io.github.janoschbl.amboso

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row as Across
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.key
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** What a tap on a link does. A pull request opens here, everything else in the browser. */
val LocalOpen = compositionLocalOf<(String) -> Unit> { {} }
val LocalZoom = compositionLocalOf<(String) -> Unit> { {} }

private fun annotated(runs: List<Run>, p: Palette, mono: FontFamily, open: (String) -> Unit) = buildAnnotatedString {
    for (run in runs) {
        val code = run.s and 8 != 0
        val style = SpanStyle(
            fontWeight = if (run.s and 1 != 0) FontWeight.SemiBold else null,
            fontStyle = if (run.s and 2 != 0) FontStyle.Italic else null,
            textDecoration = if (run.s and 4 != 0) TextDecoration.LineThrough else null,
            fontFamily = if (code) mono else null,
            fontSize = if (code) 13.sp else androidx.compose.ui.unit.TextUnit.Unspecified,
            background = if (run.s and 16 != 0) p.mark else if (code) p.borderStrong.copy(alpha = 0.45f) else Color.Unspecified,
        )
        if (run.u.isEmpty()) {
            withStyle(style) { append(run.t) }
        } else {
            val look = TextLinkStyles(style.copy(color = p.accentText))
            withLink(LinkAnnotation.Clickable(run.u, look) { open(run.u) }) { append(run.t) }
        }
    }
}

/** Colours of a line of code: start, length and kind, three numbers each. */
fun coloured(text: String, spans: List<Int>, colors: List<Color>): AnnotatedString = buildAnnotatedString {
    append(text)
    for (at in 0..spans.size - 3 step 3) {
        val end = (spans[at] + spans[at + 1]).coerceAtMost(text.length)
        if (spans[at] < end) addStyle(SpanStyle(colors.getOrElse(spans[at + 2]) { colors[0] }), spans[at], end)
    }
}

@Composable
private fun Words(runs: List<Run>, style: TextStyle) {
    val (colors, font, open) = Triple(p, mono, LocalOpen.current)
    Text(remember(runs, colors, open) { annotated(runs, colors, font, open) }, style = style)
}

@Composable
fun Blocks(blocks: List<Block>, modifier: Modifier = Modifier) {
    Column(modifier, Arrangement.spacedBy(10.dp)) {
        for (block in blocks) One(block)
    }
}

@Composable
private fun One(block: Block) {
    val type = MaterialTheme.typography
    when (block) {
        is Block.Text -> Words(block.runs, type.bodyLarge)
        is Block.Head -> Words(
            block.runs,
            type.titleMedium.copy(fontSize = when (block.level) { 1 -> 20.sp; 2 -> 18.sp; else -> 16.sp }, lineHeight = 26.sp),
        )
        is Block.Code -> Code(block.lines)
        is Block.Quote -> Box(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(p.borderStrong.copy(alpha = 0.28f))
                .padding(horizontal = 12.dp, vertical = 8.dp),
        ) { Blocks(block.blocks) }
        is Block.Bullets -> Column(verticalArrangement = Arrangement.spacedBy(5.dp)) {
            block.items.forEachIndexed { index, item ->
                Across {
                    when (item.done) {
                        null -> Text(
                            if (block.start > 0) "${block.start + index}." else "•",
                            Modifier.widthIn(min = 18.dp).padding(end = 7.dp),
                            color = p.muted,
                            style = type.bodyLarge,
                        )
                        else -> Box(Modifier.width(25.dp).height(22.dp), Alignment.CenterStart) {
                            Glyph(
                                if (item.done) "check-circle-fill" else "issue-opened",
                                if (item.done) p.green else p.faint,
                                says = if (item.done) t("Erledigt", "Done") else t("Offen", "Open"),
                            )
                        }
                    }
                    Blocks(item.blocks, Modifier.weight(1f))
                }
            }
        }
        is Block.Table -> Table(block.rows)
        is Block.Image -> Picture(block.url)
        is Block.Video -> {
            val open = LocalOpen.current
            Action(t("Video ansehen", "Watch video"), icon = "play") { open(block.url) }
        }
        Block.Rule -> HorizontalDivider(color = p.borderStrong)
    }
}

@Composable
fun Code(lines: List<CodeLine>) {
    val colors = p.code
    val text = remember(lines, colors) {
        buildAnnotatedString {
            lines.forEachIndexed { index, line ->
                if (index > 0) append('\n')
                append(coloured(line.t, line.s, colors))
            }
        }
    }
    Box(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(p.background)
            .horizontalScroll(rememberScrollState()).padding(12.dp),
    ) {
        Text(text, fontFamily = mono, fontSize = 12.5.sp, lineHeight = 19.sp, color = colors[0], softWrap = false)
    }
}

@Composable
private fun Table(rows: List<List<List<Run>>>) {
    val columns = rows.maxOfOrNull { it.size } ?: return
    val shape = RoundedCornerShape(8.dp)
    Across(
        Modifier.clip(shape).border(1.dp, p.borderStrong, shape).horizontalScroll(rememberScrollState())
            .height(IntrinsicSize.Min),
    ) {
        // By column, so that each is as wide as its widest cell.
        for (column in 0 until columns) {
            Column(Modifier.width(IntrinsicSize.Max).fillMaxHeight()) {
                rows.forEachIndexed { index, row ->
                    val style = MaterialTheme.typography.bodyMedium
                    Box(
                        Modifier.fillMaxWidth().weight(1f)
                            .background(if (index == 0) p.borderStrong.copy(alpha = 0.35f) else Color.Transparent)
                            .padding(horizontal = 12.dp, vertical = 8.dp).widthIn(max = 260.dp),
                    ) {
                        Words(
                            row.getOrElse(column) { emptyList() },
                            if (index == 0) style.copy(fontWeight = FontWeight.SemiBold) else style,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun Picture(url: String) = key(url) {
    val width = 1080
    val zoom = LocalZoom.current
    val failed = remember { mutableStateOf(false) }
    val picture by produceState<ImageBitmap?>(Pictures.now(url, width)) {
        if (value == null) {
            value = Pictures.load(url, width)
            failed.value = value == null
        }
    }
    val shape = RoundedCornerShape(8.dp)
    when (val image = picture) {
        null -> if (failed.value) {
            val open = LocalOpen.current
            Action(t("Bild im Browser öffnen", "Open image in browser"), icon = "link-external") { open(url) }
        } else {
            Box(Modifier.fillMaxWidth().height(180.dp).clip(shape).background(p.borderStrong.copy(alpha = 0.25f)))
        }
        else -> Image(
            image,
            t("Bild", "Image"),
            Modifier.heightIn(max = 420.dp).aspectRatio(image.width.toFloat() / image.height, true).clip(shape)
                .clickable(role = Role.Image) { zoom(url) },
            contentScale = ContentScale.Fit,
        )
    }
}
