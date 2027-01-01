package io.github.janoschbl.amboso

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.DragInteraction
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row as Across
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.delay

/** What is open at the bottom of the page. */
private sealed interface Sheet {
    data object Details : Sheet
    data object Review : Sheet
    data object Merge : Sheet
    data object Rename : Sheet
    data class Message(val entry: Entry) : Sheet
    data class CodeLine(val path: String, val line: Line) : Sheet
}

@Composable
fun TalkPage(model: Model, screen: Screen.Talk) {
    val state = remember(screen) { model.talk(screen.repo, screen.number) }
    val talk = state.talk.value
    var page by rememberSaveable { mutableIntStateOf(0) }
    var sheet by remember { mutableStateOf<Sheet?>(null) }
    val owner = LocalLifecycleOwner.current
    LaunchedEffect(state) {
        state.talk.warm()
        state.talk.load().join()
        owner.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) {
                delay(4000)
                state.refresh()
            }
        }
    }
    Column(Modifier.fillMaxSize().statusBarsPadding()) {
        TopBar("${screen.repo.substringAfter('/')} #${screen.number}", screen.repo.substringBefore('/'), model::back) {
            if (talk != null) {
                if (state.working) {
                    Box(Modifier.size(48.dp), Alignment.Center) { CircularProgressIndicator(Modifier.size(20.dp), p.accent, 2.dp) }
                } else if (talk.pull && talk.state in listOf("open", "draft")) {
                    IconAction("eye", t("Review", "Review")) { sheet = Sheet.Review }
                    if (talk.canPush && talk.state == "open") {
                        IconAction("git-merge", t("Mergen", "Merge"), p.accentText) { sheet = Sheet.Merge }
                    }
                }
                IconAction("kebab-horizontal", t("Mehr", "More")) { sheet = Sheet.Details }
            }
        }
        if (talk != null && talk.pull) {
            val files = if (talk.files > 0) " ${talk.files}" else ""
            Choice(
                listOf(t("Gespräch", "Conversation"), t("Dateien", "Files") + files, "Commits"),
                page,
                Modifier.padding(horizontal = 16.dp).padding(bottom = 8.dp),
            ) { page = it }
        }
        if (talk != null) Stale(state.talk.error)
        when {
            talk == null && state.talk.error != null -> Empty(
                "x-circle", t("Das hat nicht geklappt", "That did not work"), state.talk.error.orEmpty(),
                t("Nochmal", "Try again"),
            ) { state.talk.load() }
            talk == null -> Waiting(screen.title)
            page == 1 -> Files(state) { path, line -> sheet = Sheet.CodeLine(path, line) }
            page == 2 -> Commits(state)
            else -> Conversation(model, state, talk, screen.anchor) { sheet = Sheet.Message(it) }
        }
    }
    val open = sheet
    if (open != null && talk != null) Bottom({ sheet = null }) { close ->
        when (open) {
            Sheet.Details -> DetailsSheet(model, state, talk, { sheet = Sheet.Rename }, close)
            Sheet.Rename -> RenameSheet(model, state, talk, close)
            Sheet.Review -> ReviewSheet(model, state, talk, close)
            Sheet.Merge -> MergeSheet(model, state, talk, close)
            is Sheet.Message -> MessageSheet(model, state, talk, open.entry, close)
            is Sheet.CodeLine -> LineSheet(model, state, open.path, open.line, close)
        }
    }
}

@Composable
private fun Waiting(title: String) {
    Column(Modifier.fillMaxSize().padding(20.dp)) {
        Text(title, style = MaterialTheme.typography.titleLarge)
        Box(Modifier.fillMaxWidth().padding(top = 72.dp), Alignment.Center) {
            CircularProgressIndicator(Modifier.size(26.dp), p.accent, 2.5.dp)
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Bottom(onGone: () -> Unit, content: @Composable (close: () -> Unit) -> Unit) {
    ModalBottomSheet(onGone, sheetState = rememberModalBottomSheetState(true), containerColor = p.popup, contentColor = p.text) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp)
                .padding(bottom = 20.dp),
        ) { content(onGone) }
    }
}

@Composable
private fun Conversation(model: Model, state: TalkState, talk: Conversation, anchor: Long, onHold: (Entry) -> Unit) {
    val entries = talk.entries
    // The entry a notification is about, or the newest one. The title is item 0.
    fun target(): Int {
        val at = if (anchor > 0) entries.indexOfFirst { entry -> entry.id == anchor || entry.remarks.any { it.id == anchor } } else -1
        return if (at >= 0) at + 1 else if (entries.size > 1) entries.size else 0
    }
    val list = rememberLazyListState(target())
    var moved by rememberSaveable { mutableStateOf(false) }
    var known by remember { mutableIntStateOf(entries.size) }
    var sent by remember { mutableIntStateOf(state.sent) }
    LaunchedEffect(list) {
        list.interactionSource.interactions.collect { if (it is DragInteraction.Start) moved = true }
    }
    LaunchedEffect(entries.size, state.sent) {
        val last = list.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0
        if (entries.size > known) {
            if (state.sent != sent || (moved && last >= known)) {
                // Follow along at the end, and after something of your own.
                moved = true
                list.animateScrollToItem(entries.size)
            } else if (!moved) {
                // The kept copy did not have the newest entries yet.
                list.scrollToItem(target())
            }
            sent = state.sent
        }
        known = entries.size
    }
    // The keyboard pushes the text up instead of covering it.
    LaunchedEffect(list) {
        var height = 0
        snapshotFlow { list.layoutInfo.viewportSize.height }.collect { now ->
            val less = height - now
            if (height > 0 && now > 0 && (less > 0 || list.canScrollForward)) list.dispatchRawDelta(less.toFloat())
            height = now
        }
    }
    Column(Modifier.fillMaxSize().imePadding()) {
        LazyColumn(Modifier.weight(1f).fillMaxWidth(), list, PaddingValues(start = 16.dp, end = 16.dp, bottom = 16.dp)) {
            item("title", "title") { Title(model, state, talk) }
            items(entries, { it.id }, { if (it.speech) "speech" else "note" }) { entry ->
                Box(Modifier.animateItem()) { EntryItem(entry, onHold) }
            }
        }
        Composer(model, state)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Title(model: Model, state: TalkState, talk: Conversation) {
    val look = stateLook(talk.kind, talk.state)
    Column(Modifier.padding(start = 4.dp, end = 4.dp, top = 8.dp, bottom = 12.dp)) {
        Text(talk.title, style = MaterialTheme.typography.titleLarge)
        Spacer(Modifier.height(8.dp))
        FlowRow(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Across(verticalAlignment = Alignment.CenterVertically) {
                Glyph(look.icon, look.color)
                Spacer(Modifier.width(6.dp))
                Text(look.label, color = look.color, style = MaterialTheme.typography.labelLarge)
            }
            if (talk.pull) {
                Text("${talk.head} → ${talk.base}", color = p.muted, fontFamily = mono, fontSize = 12.sp, lineHeight = 20.sp)
                Size(talk.added.toInt(), talk.removed.toInt())
            }
        }
        if (talk.state == "draft" && talk.mayEdit) {
            Spacer(Modifier.height(12.dp))
            Action(t("WIP entfernen", "Remove WIP"), icon = "git-pull-request", enabled = !state.working) { removeWip(model, state) }
        }
    }
}

/** On Forgejo a draft is a title that starts with "WIP:". */
private fun removeWip(model: Model, state: TalkState) {
    state.change(model) { Core.tell("remove_wip", "repo" to state.repo, "number" to state.number) }
}

@Composable
private fun Size(added: Int, removed: Int) {
    Text(
        buildAnnotatedString {
            withStyle(SpanStyle(p.green)) { append("+$added") }
            append(" ")
            withStyle(SpanStyle(p.red)) { append("−$removed") }
        },
        fontFamily = mono, fontSize = 12.sp, lineHeight = 20.sp,
    )
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun EntryItem(entry: Entry, onHold: (Entry) -> Unit) {
    val type = MaterialTheme.typography
    val open = LocalOpen.current
    val haptic = LocalHapticFeedback.current
    Column(Modifier.fillMaxWidth().padding(vertical = if (entry.speech) 8.dp else 6.dp)) {
        Across(Modifier.padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            if (entry.speech) Avatar(entry.person, 26.dp) else Box(Modifier.width(26.dp), Alignment.Center) {
                Glyph(entry.icon, tone(entry.tone), 16.dp)
            }
            Spacer(Modifier.width(10.dp))
            Text(
                buildAnnotatedString {
                    withStyle(SpanStyle(p.text, fontWeight = FontWeight.SemiBold)) { append(entry.person.login) }
                    if (entry.action.isNotEmpty()) append(" ${entry.action}")
                },
                Modifier.weight(1f), color = p.muted, style = type.bodyMedium,
            )
            Spacer(Modifier.width(8.dp))
            Text(ago(entry.time), color = p.faint, style = type.labelMedium)
        }
        for (link in entry.links) {
            Text(
                link.label,
                Modifier.padding(start = 36.dp).clip(RoundedCornerShape(6.dp)).clickable { open(link.url) }
                    .padding(horizontal = 4.dp, vertical = 5.dp),
                color = p.accentText, style = type.bodyMedium,
            )
        }
        if (entry.blocks.isNotEmpty()) {
            val shape = RoundedCornerShape(14.dp)
            Box(
                Modifier.padding(top = 8.dp).fillMaxWidth().clip(shape)
                    .background(if (entry.own) p.own else p.raised)
                    .then(if (entry.mention) Modifier.border(1.dp, p.accent, shape) else Modifier)
                    .combinedClickable(
                        interactionSource = null, indication = null, onClick = {},
                        onLongClickLabel = t("Aktionen", "Actions"),
                        onLongClick = {
                            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                            onHold(entry)
                        },
                    )
                    .padding(14.dp),
            ) { Blocks(entry.blocks) }
        }
        for (remark in entry.remarks) RemarkItem(remark)
    }
}

@Composable
private fun RemarkItem(remark: Remark) {
    val shape = RoundedCornerShape(14.dp)
    var shut by rememberSaveable(remark.id) { mutableStateOf(remark.resolved) }
    Column(
        Modifier.padding(top = 8.dp).fillMaxWidth().clip(shape)
            .border(1.dp, if (remark.mention) p.accent else p.borderStrong, shape),
    ) {
        Across(
            Modifier.fillMaxWidth().clickable { shut = !shut }.padding(horizontal = 14.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(remark.path, Modifier.weight(1f), color = p.muted, fontFamily = mono, fontSize = 12.sp, lineHeight = 16.sp)
            if (remark.resolved) {
                Glyph("check", p.green, 13.dp)
                Spacer(Modifier.width(5.dp))
                Text(t("Erledigt", "Resolved"), color = p.green, style = MaterialTheme.typography.labelMedium)
            }
        }
        if (shut) return@Column
        remark.code.forEach { CodeRow(it, false, null) }
        Column(Modifier.padding(14.dp)) {
            Across(verticalAlignment = Alignment.CenterVertically) {
                Avatar(remark.person, 20.dp)
                Spacer(Modifier.width(8.dp))
                Text(remark.person.login, Modifier.weight(1f), style = MaterialTheme.typography.labelLarge)
                Text(ago(remark.time), color = p.faint, style = MaterialTheme.typography.labelMedium)
            }
            Spacer(Modifier.height(8.dp))
            Blocks(remark.blocks)
        }
    }
}

@Composable
private fun Composer(model: Model, state: TalkState) {
    val editing = state.editing
    val at = arrayOf<Pair<String, Any>>("repo" to state.repo, "number" to state.number)
    val focus = remember { FocusRequester() }
    var handed by remember { mutableIntStateOf(state.handed) }
    LaunchedEffect(state.handed) {
        if (state.handed == handed) return@LaunchedEffect
        handed = state.handed
        // The menu has to be gone, it holds the keyboard.
        delay(300)
        focus.requestFocus()
    }
    var people by remember { mutableStateOf<List<Person>>(emptyList()) }
    val name = Regex("(?:^|\\s)@([\\w.-]*)$").find(state.draft)?.groupValues?.get(1)
    LaunchedEffect(name) {
        people = emptyList()
        if (name != null) {
            delay(120)
            people = runCatching { Core.ask<List<Person>>("suggest", "text" to name) }.getOrDefault(emptyList()).take(8)
        }
    }
    Column(Modifier.fillMaxWidth().background(p.surface).navigationBarsPadding()) {
        if (editing != null) Across(
            Modifier.fillMaxWidth().padding(start = 20.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically,
        ) {
            Glyph("pencil", p.accentText, 14.dp)
            Spacer(Modifier.width(8.dp))
            Text(t("Kommentar bearbeiten", "Edit comment"), Modifier.weight(1f), color = p.muted, style = MaterialTheme.typography.bodySmall)
            IconAction("x", t("Abbrechen", "Cancel")) {
                state.editing = null
                state.draft = ""
            }
        }
        if (people.isNotEmpty()) Across(
            Modifier.horizontalScroll(rememberScrollState()).padding(start = 12.dp, end = 12.dp, top = 8.dp),
            Arrangement.spacedBy(8.dp),
        ) {
            for (person in people) Across(
                Modifier.clip(CircleShape).background(p.raised).clickable {
                    state.draft = state.draft.dropLast(name.orEmpty().length) + person.login + " "
                }.padding(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Avatar(person, 24.dp)
                Text(person.login, Modifier.padding(horizontal = 8.dp), style = MaterialTheme.typography.bodyMedium)
            }
        }
        Across(Modifier.padding(start = 12.dp, end = 6.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.Bottom) {
            Input(state.draft, { state.draft = it }, t("Kommentar schreiben", "Write a comment"), Modifier.weight(1f).focusRequester(focus))
            val ready = state.draft.isNotBlank() && !state.sending
            Box(
                Modifier.padding(start = 4.dp).size(48.dp).clip(CircleShape).clickable(ready, role = Role.Button) {
                    val body = state.draft.trim()
                    state.sending = true
                    model.act {
                        try {
                            if (editing != null) {
                                Core.tell("edit", "repo" to state.repo, "id" to editing.id, "body" to body)
                            } else {
                                Core.tell("comment", *at, "body" to body)
                            }
                            state.draft = ""
                            state.editing = null
                            state.sent++
                            state.talk.load().join()
                        } finally {
                            state.sending = false
                        }
                    }
                },
                Alignment.Center,
            ) {
                Box(Modifier.size(38.dp).clip(CircleShape).background(if (ready) p.accent else p.raised), Alignment.Center) {
                    if (state.sending) CircularProgressIndicator(Modifier.size(18.dp), p.accent, 2.dp)
                    else Glyph("arrow-up", if (ready) p.onAccent else p.faint, 18.dp, says = t("Senden", "Send"))
                }
            }
        }
    }
}

@Composable
fun Input(
    text: String,
    onText: (String) -> Unit,
    hint: String,
    modifier: Modifier = Modifier,
    lines: Int = 1,
    options: KeyboardOptions = KeyboardOptions(KeyboardCapitalization.Sentences),
    actions: KeyboardActions = KeyboardActions.Default,
    secret: Boolean = false,
    single: Boolean = false,
) {
    val style = MaterialTheme.typography.bodyLarge
    var value by remember { mutableStateOf(TextFieldValue(text, TextRange(text.length))) }
    // Text that did not come from the keyboard: go on at its end.
    if (value.text != text) value = TextFieldValue(text, TextRange(text.length))
    BasicTextField(
        value,
        {
            value = it
            if (it.text != text) onText(it.text)
        },
        modifier.clip(RoundedCornerShape(22.dp)).background(p.raised).semantics { contentDescription = hint },
        textStyle = style, cursorBrush = SolidColor(p.accent), minLines = lines, maxLines = if (single) 1 else 8,
        singleLine = single, keyboardOptions = options, keyboardActions = actions,
        visualTransformation = if (secret) androidx.compose.ui.text.input.PasswordVisualTransformation()
        else androidx.compose.ui.text.input.VisualTransformation.None,
        decorationBox = { field ->
            Box(Modifier.heightIn(min = 46.dp).padding(horizontal = 18.dp, vertical = 12.dp)) {
                if (text.isEmpty()) Text(hint, color = p.faint, style = style)
                field()
            }
        },
    )
}

@Composable
private fun Files(state: TalkState, onLine: (String, Line) -> Unit) {
    val open = LocalOpen.current
    LaunchedEffect(state) { if (!state.files.busy) state.files.load() }
    Listing(state.files, { it.isEmpty() }, { Empty("file-diff", t("Keine Änderungen", "No changes")) }) { files ->
        for (file in files) {
            // Lock files and huge diffs start folded.
            val shut = state.folded[file.path] ?: (file.path.endsWith(".lock") || file.path.endsWith("lock.json") || file.lines.size > 1200)
            stickyHeader("file ${file.path}", "file") {
                FileHead(file, shut) { state.folded[file.path] = !shut }
            }
            if (!shut) {
                items(file.lines.size, { "${file.path} $it" }, { if (file.lines[it].c == "@") "hunk" else "line" }) { index ->
                    val line = file.lines[index]
                    CodeRow(line, true) { onLine(file.path, line) }
                }
                if (file.binary) item("binary ${file.path}") {
                    Text(t("Binärdatei", "Binary file"), Modifier.padding(16.dp), style = MaterialTheme.typography.bodySmall)
                }
                if (file.more > 0) item("more ${file.path}") {
                    Action(
                        "${file.more} ${t("weitere Zeilen im Browser", "more lines in the browser")}",
                        Modifier.fillMaxWidth().padding(16.dp),
                    ) { state.talk.value?.let { open("${it.url}/files") } }
                }
            }
        }
    }
}

@Composable
private fun FileHead(file: FileView, shut: Boolean, onClick: () -> Unit) {
    val icon = when (file.change) {
        "added" -> "file-added"
        "removed" -> "file-removed"
        "moved" -> "file-moved"
        else -> "file-diff"
    }
    Column(Modifier.fillMaxWidth().background(p.surface).clickable(onClick = onClick)) {
        Across(Modifier.padding(horizontal = 16.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Glyph(if (shut) "chevron-right" else "chevron-down", p.muted, 14.dp)
            Spacer(Modifier.width(8.dp))
            Glyph(icon, if (file.change == "added") p.green else if (file.change == "removed") p.red else p.muted)
            Spacer(Modifier.width(10.dp))
            Column(Modifier.weight(1f)) {
                Text(file.path.substringAfterLast('/'), style = MaterialTheme.typography.labelLarge)
                val folder = if (file.change == "moved") "${file.oldPath} →" else file.path.substringBeforeLast('/', "")
                if (folder.isNotEmpty()) Text(folder, color = p.faint, style = MaterialTheme.typography.labelMedium)
            }
            Size(file.added, file.removed)
        }
        HorizontalDivider(color = p.border)
    }
}

@Composable
private fun CodeRow(line: Line, numbers: Boolean, onClick: (() -> Unit)?) {
    if (line.c == "@") {
        Text(
            line.t.ifEmpty { "⋯" }, Modifier.fillMaxWidth().background(p.raised).padding(horizontal = 16.dp, vertical = 6.dp),
            color = p.faint, fontFamily = mono, fontSize = 11.sp, lineHeight = 15.sp, maxLines = 1,
        )
        return
    }
    val fill = if (line.c == "+") p.added else if (line.c == "-") p.removed else Color.Transparent
    val colors = p.code
    Across(
        Modifier.fillMaxWidth().background(fill)
            .then(if (onClick != null) Modifier.clickable(onClickLabel = t("Zeile kommentieren", "Comment on line"), onClick = onClick) else Modifier),
    ) {
        if (numbers) Text(
            "${if (line.n > 0) line.n else line.o}", Modifier.width(38.dp).padding(top = 1.dp), color = p.faint, fontFamily = mono,
            fontSize = 10.sp, lineHeight = 19.sp, textAlign = androidx.compose.ui.text.style.TextAlign.End,
        )
        Text(
            line.c, Modifier.width(if (numbers) 20.dp else 28.dp), fontFamily = mono, fontSize = 12.sp, lineHeight = 19.sp,
            color = if (line.c == "+") p.green else p.red, textAlign = androidx.compose.ui.text.style.TextAlign.Center,
        )
        Text(
            remember(line, colors) { coloured(line.t, line.s, colors) }, Modifier.weight(1f).padding(end = 10.dp),
            color = colors[0], fontFamily = mono, fontSize = 12.sp, lineHeight = 19.sp,
        )
    }
}

@Composable
private fun Commits(state: TalkState) {
    val open = LocalOpen.current
    Listing(state.commits, { it.isEmpty() }, { Empty("git-commit", t("Keine Commits", "No commits")) }) { commits ->
        items(commits, { it.sha }) { commit ->
            Across(
                Modifier.fillMaxWidth().clickable { open(commit.url) }.padding(horizontal = 20.dp, vertical = 12.dp),
            ) {
                Avatar(commit.person, 26.dp)
                Spacer(Modifier.width(12.dp))
                Column(Modifier.weight(1f)) {
                    Text(commit.title, style = MaterialTheme.typography.bodyLarge)
                    Spacer(Modifier.height(2.dp))
                    Text(
                        buildAnnotatedString {
                            append("${commit.person.login}  ")
                            withStyle(SpanStyle(fontFamily = mono)) { append(commit.sha.take(8)) }
                        },
                        style = MaterialTheme.typography.bodySmall,
                    )
                }
                Spacer(Modifier.width(8.dp))
                Text(ago(commit.time), color = p.faint, style = MaterialTheme.typography.labelMedium)
            }
        }
    }
}

@Composable
private fun SheetTitle(text: String) {
    Text(text, Modifier.padding(bottom = 14.dp), style = MaterialTheme.typography.titleMedium)
}

@Composable
private fun SheetRow(icon: String, text: String, color: Color = p.text, onClick: () -> Unit) {
    Across(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 8.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Glyph(icon, if (color == p.text) p.muted else color, 18.dp)
        Spacer(Modifier.width(16.dp))
        Text(text, color = color, style = MaterialTheme.typography.bodyLarge)
    }
}

@Composable
private fun Group(title: String, content: @Composable () -> Unit) {
    Text(title, Modifier.padding(top = 10.dp, bottom = 6.dp), color = p.muted, style = MaterialTheme.typography.labelLarge)
    content()
}

@Composable
private fun Fact(lead: @Composable () -> Unit, text: String, detail: String = "", icon: String, color: Color, onClick: (() -> Unit)? = null) {
    Across(
        Modifier.fillMaxWidth().then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier).padding(vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        lead()
        Column(Modifier.weight(1f)) {
            Text(text, style = MaterialTheme.typography.bodyLarge)
            if (detail.isNotEmpty()) Text(detail, style = MaterialTheme.typography.bodySmall)
        }
        Glyph(icon, color, 18.dp)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun DetailsSheet(model: Model, state: TalkState, talk: Conversation, onRename: () -> Unit, close: () -> Unit) {
    val context = LocalContext.current
    if (talk.verdicts.isNotEmpty()) Group("Reviews") {
        for (verdict in talk.verdicts) {
            val (icon, color, text) = when (verdict.state) {
                "APPROVED" -> Triple("check-circle-fill", p.green, t("Freigegeben", "Approved"))
                "REQUEST_CHANGES" -> Triple("x-circle-fill", p.red, t("Will Änderungen", "Requested changes"))
                "" -> Triple("dot-fill", p.amber, t("Angefragt", "Requested"))
                else -> Triple("comment", p.muted, t("Hat kommentiert", "Commented"))
            }
            Fact({ Avatar(verdict.person, 28.dp, Modifier.padding(end = 0.dp)); Spacer(Modifier.width(12.dp)) }, verdict.person.login, text, icon, color)
        }
    }
    if (talk.checks.isNotEmpty()) Group("Checks") {
        for (check in talk.checks) {
            val (icon, color) = when (check.status) {
                "success" -> "check-circle-fill" to p.green
                "failure", "error" -> "x-circle-fill" to p.red
                "skipped" -> "skip" to p.faint
                else -> "dot-fill" to p.amber
            }
            val link: (() -> Unit)? = if (check.url.isEmpty()) null else ({ browse(context, check.url) })
            Fact({}, check.name, check.text, icon, color, link)
        }
    }
    if (talk.labels.isNotEmpty()) Group("Labels") {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            for (label in talk.labels) Across(verticalAlignment = Alignment.CenterVertically) {
                val color = label.color.trimStart('#').toLongOrNull(16)?.let { Color(0xFF000000 or it) } ?: p.muted
                Box(Modifier.size(9.dp).clip(CircleShape).background(color))
                Spacer(Modifier.width(7.dp))
                Text(label.name, style = MaterialTheme.typography.bodyMedium)
            }
        }
    }
    if (talk.assignees.isNotEmpty()) Group(t("Zugewiesen", "Assigned")) {
        Text(talk.assignees.joinToString { it.login }, style = MaterialTheme.typography.bodyLarge)
    }
    Group(t("Beteiligt", "Participants")) {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            talk.participants.forEach { Avatar(it, 30.dp) }
        }
    }
    HorizontalDivider(Modifier.padding(vertical = 14.dp), color = p.border)
    if (talk.mayEdit) {
        if (talk.state == "draft") SheetRow("git-pull-request", t("WIP entfernen", "Remove WIP")) {
            close()
            removeWip(model, state)
        }
        SheetRow("pencil", t("Umbenennen", "Rename"), onClick = onRename)
    }
    SheetRow("share-android", t("Teilen", "Share")) {
        val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, talk.url)
        context.startActivity(Intent.createChooser(send, null))
        close()
    }
    SheetRow("link-external", t("Im Browser öffnen", "Open in browser")) {
        browse(context, talk.url)
        close()
    }
    if (talk.state != "merged" && talk.mayEdit) {
        val shut = talk.state == "closed"
        SheetRow(
            if (shut) "issue-opened" else "issue-closed",
            if (shut) t("Wieder öffnen", "Reopen") else t("Schließen", "Close"),
            if (shut) p.text else p.red,
        ) {
            close()
            state.change(model) {
                Core.tell("set_open", "repo" to state.repo, "number" to state.number, "open" to shut)
            }
        }
    }
}

@Composable
private fun RenameSheet(model: Model, state: TalkState, talk: Conversation, close: () -> Unit) {
    var title by rememberSaveable { mutableStateOf(talk.title) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) {
        // The sheet has to be there first, or the keyboard stays away.
        delay(300)
        focus.requestFocus()
    }
    // The server counts bytes and cuts off the rest without a word.
    val long = title.trim().toByteArray().size > 255
    val ready = title.isNotBlank() && !long && title.trim() != talk.title.trim()
    fun save() {
        if (!ready) return
        close()
        state.change(model) {
            Core.tell("rename", "repo" to state.repo, "number" to state.number, "title" to title)
        }
    }
    SheetTitle(t("Umbenennen", "Rename"))
    Input(
        title, { title = it.replace('\n', ' ') }, t("Titel", "Title"), Modifier.fillMaxWidth().focusRequester(focus),
        options = KeyboardOptions(KeyboardCapitalization.Sentences, imeAction = ImeAction.Done),
        actions = KeyboardActions(onDone = { save() }),
    )
    if (long) Text(
        t("Der Titel ist zu lang.", "The title is too long."), Modifier.padding(start = 18.dp, top = 8.dp),
        color = p.red, style = MaterialTheme.typography.bodySmall,
    )
    Spacer(Modifier.height(14.dp))
    Action(t("Speichern", "Save"), Modifier.fillMaxWidth(), true, enabled = ready) { save() }
}

@Composable
private fun ReviewSheet(model: Model, state: TalkState, talk: Conversation, close: () -> Unit) {
    var text by rememberSaveable { mutableStateOf("") }
    // What was looked at, even if more was pushed since.
    val seen = remember { state.files.value?.firstOrNull()?.head?.ifEmpty { null } ?: talk.sha }
    fun send(event: String) {
        state.change(model, true) {
            Core.tell(
                "review", "repo" to state.repo, "number" to state.number, "event" to event, "body" to text.trim(),
                "commit" to seen,
            )
        }
        close()
    }
    SheetTitle("Review")
    Input(text, { text = it }, t("Was denkst du?", "What do you think?"), Modifier.fillMaxWidth(), 3)
    Spacer(Modifier.height(14.dp))
    // Nobody can approve their own work, the server refuses it.
    if (!talk.own) {
        Action(t("Freigeben", "Approve"), Modifier.fillMaxWidth(), true, icon = "check") { send("APPROVED") }
        Spacer(Modifier.height(8.dp))
        Action(t("Änderungen verlangen", "Request changes"), Modifier.fillMaxWidth(), color = p.red, icon = "x", enabled = text.isNotBlank()) {
            send("REQUEST_CHANGES")
        }
        Spacer(Modifier.height(8.dp))
    }
    Action(t("Nur kommentieren", "Only comment"), Modifier.fillMaxWidth(), icon = "comment", enabled = text.isNotBlank()) { send("COMMENT") }
}

@Composable
private fun MergeSheet(model: Model, state: TalkState, talk: Conversation, close: () -> Unit) {
    var style by rememberSaveable { mutableStateOf(talk.style.takeIf { wanted -> talk.styles.any { it.id == wanted } } ?: talk.styles.firstOrNull()?.id.orEmpty()) }
    SheetTitle(t("Nach ${talk.base} mergen", "Merge into ${talk.base}"))
    val failed = talk.checks.count { it.status == "failure" || it.status == "error" }
    val against = talk.verdicts.filter { it.state == "REQUEST_CHANGES" }.joinToString { it.person.login }
    val warnings = listOfNotNull(
        t("Es gibt Konflikte mit ${talk.base}.", "There are conflicts with ${talk.base}.").takeIf { !talk.mergeable },
        t("$failed Checks sind fehlgeschlagen.", "$failed checks have failed.").takeIf { failed > 0 },
        t("$against will Änderungen.", "$against requested changes.").takeIf { against.isNotEmpty() },
    )
    for (warning in warnings) Across(Modifier.padding(bottom = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Glyph("dot-fill", p.amber)
        Spacer(Modifier.width(10.dp))
        Text(warning, style = MaterialTheme.typography.bodyMedium)
    }
    for (choice in talk.styles) Across(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable(role = Role.RadioButton) { style = choice.id }
            .padding(horizontal = 4.dp, vertical = 13.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val on = style == choice.id
        Glyph(if (on) "check-circle-fill" else "issue-opened", if (on) p.accentText else p.faint, 18.dp)
        Spacer(Modifier.width(14.dp))
        Text(choice.label, style = MaterialTheme.typography.bodyLarge)
    }
    Spacer(Modifier.height(10.dp))
    Action(t("Mergen", "Merge"), Modifier.fillMaxWidth(), true, icon = "git-merge", enabled = talk.mergeable && style.isNotEmpty()) {
        close()
        state.change(model) {
            Core.tell("merge", "repo" to state.repo, "number" to state.number, "style" to style, "sha" to talk.sha)
        }
    }
}

@Composable
private fun MessageSheet(model: Model, state: TalkState, talk: Conversation, entry: Entry, close: () -> Unit) {
    val context = LocalContext.current
    var sure by remember { mutableStateOf(false) }
    fun copy(text: String) {
        context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Amboso", text))
        close()
    }
    SheetRow("comment", t("Zitieren", "Quote reply")) {
        state.draft = entry.source.trim().lines().joinToString("\n") { "> $it" } + "\n\n" + state.draft
        state.handed++
        close()
    }
    SheetRow("code", t("Text kopieren", "Copy text")) { copy(entry.source) }
    SheetRow("link-external", t("Link kopieren", "Copy link")) {
        copy(if (entry.id > 0) "${talk.url}#issuecomment-${entry.id}" else talk.url)
    }
    // The description and reviews have ways of their own on the server.
    if (entry.own && entry.id > 0 && entry.speech) {
        SheetRow("pencil", t("Bearbeiten", "Edit")) {
            state.editing = entry
            state.draft = entry.source
            state.handed++
            close()
        }
        SheetRow("x", if (sure) t("Wirklich löschen?", "Really delete?") else t("Löschen", "Delete"), p.red) {
            if (!sure) {
                sure = true
            } else {
                close()
                state.change(model) { Core.tell("delete", "repo" to state.repo, "id" to entry.id) }
            }
        }
    }
}

@Composable
private fun LineSheet(model: Model, state: TalkState, path: String, line: Line, close: () -> Unit) {
    var text by rememberSaveable { mutableStateOf("") }
    // The line has this number in the changes on screen, and maybe another one after a push.
    val head = remember { state.files.value?.firstOrNull { it.path == path }?.head.orEmpty() }
    SheetTitle(t("Zeile kommentieren", "Comment on line"))
    Text(path, Modifier.padding(bottom = 8.dp), color = p.muted, fontFamily = mono, fontSize = 12.sp)
    Box(Modifier.clip(RoundedCornerShape(8.dp)).background(p.background).padding(vertical = 6.dp)) { CodeRow(line, true, null) }
    Spacer(Modifier.height(12.dp))
    Input(text, { text = it }, t("Dein Kommentar", "Your comment"), Modifier.fillMaxWidth(), 3)
    Spacer(Modifier.height(12.dp))
    Action(t("Senden", "Send"), Modifier.fillMaxWidth(), true, enabled = text.isNotBlank()) {
        close()
        state.change(model, true) {
            // The server wants the line on one side only.
            Core.tell(
                "review", "repo" to state.repo, "number" to state.number, "event" to "COMMENT", "body" to text.trim(),
                "commit" to head, "path" to path, "new" to line.n, "old" to if (line.n > 0) 0 else line.o,
            )
        }
    }
}
