package io.github.janoschbl.amboso

import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row as Across
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.roundToInt
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

@Composable
fun Home(model: Model) {
    val holder = rememberSaveableStateHolder()
    Column(Modifier.fillMaxSize().statusBarsPadding()) {
        Head(model)
        Box(Modifier.weight(1f)) {
            holder.SaveableStateProvider(model.tab) {
                when (model.tab) {
                    0 -> InboxList(model)
                    1 -> PullList(model)
                    2 -> IssueList(model)
                    else -> RepoList(model)
                }
            }
        }
        Tabs(model)
    }
}

@Composable
private fun Head(model: Model) {
    val names = listOf(t("Inbox", "Inbox"), "Pull Requests", "Issues", "Repositories")
    Across(
        Modifier.fillMaxWidth().height(60.dp).padding(start = 20.dp, end = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(names[model.tab], Modifier.weight(1f), style = MaterialTheme.typography.titleLarge)
        val box = model.inbox.value
        if (model.tab == 0 && box != null && (box.waiting.any { it.id > 0 } || box.notifications.any { it.unread })) {
            IconAction("check", t("Alle als gelesen markieren", "Mark all as read")) { model.readAll() }
        }
        IconAction("search", t("Suchen", "Search")) { model.open(Screen.Search) }
        Box(
            Modifier.size(48.dp).clip(CircleShape)
                .clickable(role = Role.Button, onClickLabel = t("Einstellungen", "Settings")) { model.open(Screen.Settings) },
            Alignment.Center,
        ) {
            model.account?.let { Avatar(Person(it.login, it.avatar), 30.dp) }
        }
    }
}

@Composable
private fun Tabs(model: Model) {
    val unread = model.inbox.value?.let { box -> box.waiting.size + box.notifications.count { it.unread } } ?: 0
    Across(Modifier.fillMaxWidth().background(p.surface).navigationBarsPadding().height(60.dp)) {
        val tabs = listOf("inbox" to "Inbox", "git-pull-request" to "Pulls", "issue-opened" to "Issues", "repo" to "Repos")
        tabs.forEachIndexed { index, (icon, name) ->
            val on = index == model.tab
            val color = if (on) p.accentText else p.muted
            Column(
                Modifier.weight(1f).fillMaxSize()
                    .clickable(role = Role.Tab) {
                        model.tab = index
                        model.list().load()
                    }
                    .semantics { selected = on },
                Arrangement.Center,
                Alignment.CenterHorizontally,
            ) {
                Box {
                    Glyph(icon, color, 21.dp)
                    if (index == 0 && unread > 0) {
                        Box(
                            Modifier.offset(13.dp, (-6).dp).clip(CircleShape).background(p.accent)
                                .padding(horizontal = 5.dp),
                        ) {
                            Text(
                                if (unread > 99) "99+" else "$unread",
                                color = p.onAccent, fontSize = 10.sp, lineHeight = 15.sp, fontWeight = FontWeight.Bold,
                            )
                        }
                    }
                }
                Spacer(Modifier.height(4.dp))
                Text(name, color = color, style = MaterialTheme.typography.labelMedium)
            }
        }
    }
}

/** A list that loads when it is first seen and when it is pulled. */
@Composable
fun <T : Any> Listing(
    loaded: Loaded<T>,
    isEmpty: (T) -> Boolean,
    empty: @Composable () -> Unit,
    content: LazyListScope.(T) -> Unit,
) {
    var pulled by remember { mutableStateOf(false) }
    LaunchedEffect(loaded) { loaded.load() }
    LaunchedEffect(loaded.busy) { if (!loaded.busy) pulled = false }
    PullToRefreshBox(
        pulled && loaded.busy,
        {
            pulled = true
            loaded.load()
        },
        Modifier.fillMaxSize(),
    ) {
        val value = loaded.value
        val error = loaded.error
        Column(Modifier.fillMaxSize()) {
            // Not in the list: that keeps its place, and the note would be above the edge.
            if (value != null) Stale(error)
            LazyColumn(Modifier.weight(1f).fillMaxWidth(), rememberLazyListState(), PaddingValues(bottom = 24.dp)) {
                when {
                    value == null && error != null -> item {
                        Empty("x-circle", t("Das hat nicht geklappt", "That did not work"), error, t("Nochmal", "Try again")) {
                            loaded.load()
                        }
                    }
                    value == null -> items(9) { Ghost() }
                    isEmpty(value) -> item { empty() }
                    else -> content(value)
                }
            }
        }
    }
}

/** Says that what is on the page may be old, and why. */
@Composable
fun Stale(error: String?) {
    if (error == null) return
    Text(
        "$error. ${t("Du siehst den letzten Stand.", "You see the last known state.")}",
        Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp),
        color = p.amber,
        style = MaterialTheme.typography.bodySmall,
    )
}

@Composable
private fun Ghost() {
    Across(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 14.dp)) {
        val shape = RoundedCornerShape(6.dp)
        Box(Modifier.size(18.dp).clip(CircleShape).background(p.raised))
        Spacer(Modifier.width(14.dp))
        Column(verticalArrangement = Arrangement.spacedBy(9.dp)) {
            Box(Modifier.width(110.dp).height(11.dp).clip(shape).background(p.surface))
            Box(Modifier.fillMaxWidth(0.9f).height(15.dp).clip(shape).background(p.raised))
            Box(Modifier.fillMaxWidth(0.6f).height(11.dp).clip(shape).background(p.surface))
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
private fun LazyListScope.section(
    name: String,
    rows: List<Row>,
    folded: MutableMap<String, Boolean>,
    model: Model,
    onRead: ((Row) -> Unit)? = null,
) {
    if (rows.isEmpty()) return
    val shut = folded[name] == true
    stickyHeader("head $name", "head") {
        Across(
            Modifier.fillMaxWidth().background(p.background).clickable { folded[name] = !shut }
                .padding(horizontal = 20.dp, vertical = 11.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Glyph(if (shut) "chevron-right" else "chevron-down", p.muted, 14.dp)
            Spacer(Modifier.width(8.dp))
            Text(name, Modifier.weight(1f), color = p.muted, style = MaterialTheme.typography.labelLarge)
            Text("${rows.size}", color = p.faint, style = MaterialTheme.typography.labelMedium)
        }
    }
    if (!shut) items(rows, { "$name ${it.key}" }, { "row" }) { row ->
        val swipe = onRead?.takeIf { row.id > 0 && row.unread }
        Box(Modifier.animateItem()) { RowItem(row, model, swipe) }
    }
}

@Composable
private fun rememberFolded() = rememberSaveable(
    saver = androidx.compose.runtime.saveable.listSaver<androidx.compose.runtime.snapshots.SnapshotStateMap<String, Boolean>, String>(
        { map -> map.filterValues { it }.keys.toList() },
        { names -> androidx.compose.runtime.mutableStateMapOf<String, Boolean>().apply { names.forEach { put(it, true) } } },
    ),
) { androidx.compose.runtime.mutableStateMapOf<String, Boolean>() }

@Composable
private fun InboxList(model: Model) {
    val folded = rememberFolded()
    Listing(
        model.inbox,
        { it.waiting.isEmpty() && it.notifications.isEmpty() },
        { Empty("check-circle", t("Alles erledigt", "All done"), t("Niemand wartet auf dich.", "Nobody is waiting for you.")) },
    ) { box ->
        section(t("Wartet auf deine Antwort", "Waiting for your answer"), box.waiting, folded, model, model::read)
        section(t("Neu", "New"), box.notifications.filter { it.unread }, folded, model, model::read)
        section(t("Gelesen", "Read"), box.notifications.filter { !it.unread }, folded, model)
    }
}

@Composable
private fun PullList(model: Model) {
    val folded = rememberFolded()
    Listing(
        model.pulls,
        { it.requested.isEmpty() && it.created.isEmpty() && it.assigned.isEmpty() && it.involved.isEmpty() },
        { Empty("git-pull-request", t("Keine offenen Pull Requests", "No open pull requests")) },
    ) { lists ->
        section(t("Dein Review ist gefragt", "Your review is requested"), lists.requested, folded, model)
        section(t("Von dir", "Created by you"), lists.created, folded, model)
        section(t("Dir zugewiesen", "Assigned to you"), lists.assigned, folded, model)
        section(t("Beteiligt", "Took part"), lists.involved, folded, model)
    }
}

@Composable
private fun IssueList(model: Model) {
    val folded = rememberFolded()
    Listing(
        model.issues,
        { it.assigned.isEmpty() && it.created.isEmpty() && it.mentioned.isEmpty() },
        { Empty("issue-opened", t("Keine offenen Issues", "No open issues")) },
    ) { lists ->
        section(t("Dir zugewiesen", "Assigned to you"), lists.assigned, folded, model)
        section(t("Von dir", "Created by you"), lists.created, folded, model)
        section(t("Erwähnt dich", "Mentions you"), lists.mentioned, folded, model)
    }
}

@Composable
private fun RepoList(model: Model) {
    Listing(model.repos, { it.isEmpty() }, { Empty("repo", t("Keine Repositories", "No repositories")) }) { repos ->
        items(repos, { it.name }, { "repo" }) { repo ->
            Column(
                Modifier.fillMaxWidth().clickable { model.open(Screen.RepoPage(repo.name)) }
                    .padding(horizontal = 20.dp, vertical = 13.dp),
            ) {
                Across(verticalAlignment = Alignment.CenterVertically) {
                    Glyph(if (repo.hidden) "lock" else "repo", p.muted)
                    Spacer(Modifier.width(12.dp))
                    Text(
                        repo.name, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis,
                        style = MaterialTheme.typography.bodyLarge, fontWeight = FontWeight.SemiBold,
                    )
                    Count("git-pull-request", repo.pulls)
                    Count("issue-opened", repo.issues)
                }
                if (repo.about.isNotEmpty()) {
                    Text(
                        repo.about, Modifier.padding(start = 28.dp, top = 2.dp), maxLines = 1,
                        overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall,
                    )
                }
            }
        }
    }
}

@Composable
private fun Count(icon: String, count: Long) {
    if (count == 0L) return
    Spacer(Modifier.width(12.dp))
    Glyph(icon, p.faint, 13.dp)
    Spacer(Modifier.width(4.dp))
    Text("$count", color = p.muted, style = MaterialTheme.typography.labelMedium)
}

@Composable
fun RowItem(row: Row, model: Model, onRead: ((Row) -> Unit)? = null) {
    val context = LocalContext.current
    val open = {
        model.open(row)
        if (row.number == 0L && row.url.isNotEmpty()) browse(context, row.url)
    }
    if (onRead == null) return RowBody(row, open)
    val haptic = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()
    val shift = remember(row.key) { Animatable(0f) }
    var width by remember { mutableIntStateOf(1) }
    val far = shift.value > width * 0.28f
    LaunchedEffect(far) { if (far) haptic.performHapticFeedback(HapticFeedbackType.GestureThresholdActivate) }
    Box(Modifier.fillMaxWidth().onSizeChanged { width = it.width }) {
        if (shift.value > 0f) {
            Across(
                Modifier.matchParentSize().background(if (far) p.accent else p.raised).padding(start = 22.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                val ink = if (far) p.onAccent else p.muted
                Glyph("check", ink, 20.dp)
                Spacer(Modifier.width(10.dp))
                Text(t("Gelesen", "Read"), color = ink, style = MaterialTheme.typography.labelLarge)
            }
        }
        Box(
            Modifier.offset { IntOffset(shift.value.roundToInt(), 0) }.background(p.background).draggable(
                rememberDraggableState { by -> scope.launch { shift.snapTo((shift.value + by).coerceAtLeast(0f)) } },
                Orientation.Horizontal,
                onDragStopped = { speed ->
                    if (shift.value > width * 0.28f || (speed > 2200f && shift.value > width * 0.1f)) {
                        shift.animateTo(width.toFloat(), initialVelocity = speed)
                        onRead(row)
                        // A row that stays in the list, because it still waits for an answer.
                        shift.animateTo(0f)
                    } else {
                        shift.animateTo(0f, initialVelocity = speed)
                    }
                },
            ),
        ) { RowBody(row, open) }
    }
}

@Composable
private fun RowBody(row: Row, onClick: () -> Unit) {
    val look = stateLook(row.kind, row.state)
    val type = MaterialTheme.typography
    Across(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 20.dp, vertical = 12.dp)) {
        Glyph(look.icon, look.color, 18.dp, Modifier.padding(top = 1.dp), look.label)
        Spacer(Modifier.width(14.dp))
        Column(Modifier.weight(1f)) {
            Across(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    row.repo + if (row.number > 0) " #${row.number}" else "", Modifier.weight(1f),
                    maxLines = 1, overflow = TextOverflow.Ellipsis, style = type.bodySmall,
                )
                Spacer(Modifier.width(8.dp))
                Text(ago(row.time), color = p.faint, style = type.labelMedium)
            }
            Spacer(Modifier.height(2.dp))
            Text(
                row.title, maxLines = 2, overflow = TextOverflow.Ellipsis, style = type.bodyLarge,
                color = if (row.unread) p.text else p.soft,
                fontWeight = if (row.unread) FontWeight.SemiBold else FontWeight.Normal,
            )
            if (row.text.isNotEmpty() || row.review) Spacer(Modifier.height(5.dp))
            if (row.text.isNotEmpty()) Across(verticalAlignment = Alignment.CenterVertically) {
                Avatar(Person(row.who, row.avatar), 18.dp)
                Spacer(Modifier.width(8.dp))
                Text(
                    "${row.who}: ${row.text}", color = p.muted, maxLines = 1,
                    overflow = TextOverflow.Ellipsis, style = type.bodyMedium,
                )
            }
            if (row.review) Note("eye", t("Dein Review ist gefragt", "Your review is requested"))
            if (row.mention) Note("mention", t("erwähnt dich", "mentions you"))
        }
    }
}

@Composable
private fun Note(icon: String, text: String) {
    Across(Modifier.padding(top = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Glyph(icon, p.accentText, 13.dp)
        Spacer(Modifier.width(6.dp))
        Text(text, color = p.accentText, style = MaterialTheme.typography.labelMedium)
    }
}

@Composable
fun RepoPage(model: Model, name: String) {
    var kind by rememberSaveable { mutableIntStateOf(0) }
    var open by rememberSaveable { mutableIntStateOf(0) }
    val lists = remember { HashMap<Int, Loaded<List<Row>>>() }
    val loaded = lists.getOrPut(kind * 2 + open) { model.repoItems(name, if (kind == 0) "pull" else "issue", open == 0) }
    Column(Modifier.fillMaxSize().statusBarsPadding()) {
        TopBar(name.substringAfter('/'), name.substringBefore('/'), model::back)
        Across(Modifier.padding(horizontal = 16.dp), Arrangement.spacedBy(10.dp)) {
            Choice(listOf("Pulls", "Issues"), kind, Modifier.weight(1f)) { kind = it }
            Choice(listOf(t("Offen", "Open"), t("Zu", "Closed")), open, Modifier.weight(1f)) { open = it }
        }
        Spacer(Modifier.height(8.dp))
        androidx.compose.runtime.key(kind, open) {
            Listing(loaded, { it.isEmpty() }, { Empty("inbox", t("Hier ist nichts", "Nothing here")) }) { rows ->
                items(rows, { it.key }, { "row" }) { RowItem(it, model) }
            }
        }
    }
}

@Composable
fun SearchPage(model: Model) {
    var text by rememberSaveable { mutableStateOf("") }
    var found by remember { mutableStateOf<List<Row>?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { if (text.isEmpty()) focus.requestFocus() }
    LaunchedEffect(text) {
        error = null
        if (text.isBlank()) {
            found = null
            return@LaunchedEffect
        }
        delay(220)
        try {
            found = Core.ask<List<Row>>("search", "text" to text.trim())
        } catch (problem: CoreError) {
            error = problem.message
        }
    }
    Column(Modifier.fillMaxSize().statusBarsPadding().imePadding()) {
        Across(Modifier.fillMaxWidth().padding(4.dp), verticalAlignment = Alignment.CenterVertically) {
            IconAction("arrow-left", t("Zurück", "Back"), onClick = model::back)
            val label = t("Pull Requests und Issues suchen", "Search pull requests and issues")
            BasicTextField(
                text, { text = it },
                Modifier.weight(1f).focusRequester(focus).semantics { contentDescription = label },
                singleLine = true,
                textStyle = MaterialTheme.typography.bodyLarge.copy(fontSize = 17.sp),
                cursorBrush = SolidColor(p.accent),
                decorationBox = { field ->
                    Box(Modifier.padding(vertical = 14.dp)) {
                        if (text.isEmpty()) Text(label, color = p.faint, fontSize = 17.sp, maxLines = 1)
                        field()
                    }
                },
            )
            if (text.isNotEmpty()) IconAction("x", t("Leeren", "Clear")) { text = "" }
        }
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 24.dp)) {
            val rows = found
            when {
                error != null -> item { Empty("x-circle", t("Das hat nicht geklappt", "That did not work"), error.orEmpty()) }
                rows != null && rows.isEmpty() -> item { Empty("search", t("Nichts gefunden", "Nothing found")) }
                rows != null -> items(rows, { it.key }, { "row" }) { RowItem(it, model) }
            }
        }
    }
}
