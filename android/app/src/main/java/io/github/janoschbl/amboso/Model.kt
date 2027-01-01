package io.github.janoschbl.amboso

import android.app.Application
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

sealed interface Screen {
    /** `anchor` is the entry to land on, 0 for the newest one. */
    data class Talk(val repo: String, val number: Long, val anchor: Long = 0, val title: String = "") : Screen
    data class RepoPage(val name: String) : Screen
    data object Search : Screen
    data object Settings : Screen
    data object Login : Screen
    data class Picture(val url: String) : Screen
}

/** One list or page: what is there, whether more is coming, and what went wrong. */
class Loaded<T : Any>(
    private val scope: CoroutineScope,
    private val kept: suspend () -> T?,
    private val ask: suspend () -> T?,
    private val failed: (Throwable) -> Unit,
) {
    var value by mutableStateOf<T?>(null)
    var busy by mutableStateOf(false)
        private set
    var error by mutableStateOf<String?>(null)
        private set
    private var job: Job? = null

    /** A look outside of [load] worked, or it did not. */
    fun tried(problem: Throwable?) {
        error = problem?.message
    }

    suspend fun warm() {
        if (value == null) kept()?.let { if (value == null) value = it }
    }

    fun load(): Job {
        job?.takeIf { it.isActive }?.let { return it }
        return scope.launch {
            busy = true
            try {
                warm()
                ask()?.let { value = it }
                error = null
            } catch (stopped: CancellationException) {
                throw stopped
            } catch (problem: Throwable) {
                error = problem.message
                failed(problem)
            } finally {
                busy = false
            }
        }.also { job = it }
    }
}

/** Everything about one pull request or issue. Kept while the app runs, so going back is instant. */
class TalkState(model: Model, val repo: String, val number: Long) {
    private val at = arrayOf<Pair<String, Any>>("repo" to repo, "number" to number)
    val talk = Loaded(
        model.viewModelScope,
        { Core.kept<Conversation>("conversation", *at) },
        { Core.ask<Conversation>("conversation", *at) },
        model::failed,
    )
    val files = Loaded(
        model.viewModelScope,
        { Core.kept<List<FileView>>("files", *at) },
        { Core.ask<List<FileView>>("files", *at) },
        model::failed,
    )
    val commits = Loaded(
        model.viewModelScope,
        { null },
        { Core.ask<List<Commit>>("commits", *at) },
        model::failed,
    )
    var draft by mutableStateOf("")
    /** The comment that is being changed. */
    var editing by mutableStateOf<Entry?>(null)
    /** Counts how often the app put text into the draft for you to go on with. */
    var handed by mutableIntStateOf(0)
    var sending by mutableStateOf(false)
    /** The server is changing something, a merge for example. */
    var working by mutableStateOf(false)
        private set
    val folded = mutableStateMapOf<String, Boolean>()
    /** Counts what you have sent, so that the view can follow along. */
    var sent by mutableIntStateOf(0)

    /** Changes something on the server, then shows what came of it. `say` when it adds words of yours. */
    fun change(model: Model, say: Boolean = false, work: suspend () -> Unit) = model.act {
        working = true
        try {
            work()
            if (say) sent++
            talk.load().join()
        } finally {
            working = false
        }
    }

    suspend fun refresh() {
        val old = talk.value
        val fresh = try {
            Core.ask<Conversation?>("fresh", *at)
        } catch (problem: CoreError) {
            return talk.tried(problem)
        }
        talk.tried(null)
        if (fresh == null) return
        talk.value = fresh
        if (old != null && old.sha != fresh.sha) {
            if (files.value != null) files.load()
            if (commits.value != null) commits.load()
        }
    }
}

class Model(private val app: Application) : AndroidViewModel(app) {
    /** False until it is known whether somebody is signed in and the kept inbox is there. */
    var ready by mutableStateOf(false)
        private set
    var account by mutableStateOf<Account?>(null)
        private set
    val stack = mutableStateListOf<Screen>()
    var tab by mutableIntStateOf(0)
    var message by mutableStateOf<String?>(null)
    private val talks = LinkedHashMap<String, TalkState>()

    val inbox = Loaded(
        viewModelScope,
        { Core.kept<Inbox>("inbox") },
        { Core.ask<Inbox>("inbox").also { readAhead(it) } },
        ::failed,
    )
    val pulls = Loaded(viewModelScope, { Core.kept<Pulls>("pulls") }, { Core.ask<Pulls>("pulls") }, ::failed)
    val issues = Loaded(viewModelScope, { Core.kept<Issues>("issues") }, { Core.ask<Issues>("issues") }, ::failed)
    val repos = Loaded(viewModelScope, { Core.kept<List<Repo>>("repos") }, { Core.ask<List<Repo>>("repos") }, ::failed)
    private val lists = listOf(inbox, pulls, issues, repos)

    init {
        viewModelScope.launch {
            account = AmbosoApp.signedIn.await()
            if (account != null) inbox.warm()
            ready = true
            // The other tabs should be there on the first tap, too.
            if (account != null) lists.drop(1).forEach { it.warm() }
        }
        viewModelScope.launch {
            SignIn.done.collect { account ->
                if (account != null) {
                    SignIn.done.value = null
                    signedIn(account)
                }
            }
        }
    }

    /** What was read ahead, and how new it was. */
    private val ahead = HashMap<String, Long>()
    private var reading: Job? = null

    /** Loads what the inbox names, one after the other, so that the first tap finds it there. */
    private fun readAhead(box: Inbox) {
        if (reading?.isActive == true) return
        reading = viewModelScope.launch {
            val rows = (box.waiting + box.notifications.filter { it.unread }).filter { it.number > 0 }
            for (row in rows.take(15)) {
                val name = "${row.repo}#${row.number}"
                if (ahead[name] == row.time) continue
                try {
                    Core.tell("conversation", "repo" to row.repo, "number" to row.number)
                    ahead[name] = row.time
                } catch (_: CoreError) {
                    // Opening it says what is wrong.
                    return@launch
                }
            }
        }
    }

    fun failed(problem: Throwable) {
        if (problem is CoreError && problem.signedOut && account != null) {
            message = problem.message
            if (stack.lastOrNull() != Screen.Login) stack.add(Screen.Login)
        }
    }

    fun list() = lists[tab]

    fun repoItems(repo: String, kind: String, open: Boolean): Loaded<List<Row>> {
        val at = arrayOf<Pair<String, Any>>("repo" to repo, "kind" to kind, "open" to open)
        return Loaded(
            viewModelScope,
            { Core.kept<List<Row>>("repo_items", *at) },
            { Core.ask<List<Row>>("repo_items", *at) },
            ::failed,
        )
    }

    fun talk(repo: String, number: Long): TalkState {
        val state = talks.getOrPut("$repo#$number") { TalkState(this, repo, number) }
        // Conversations with many pictures and long diffs add up.
        if (talks.size > 30) {
            val open = stack.filterIsInstance<Screen.Talk>().map { "${it.repo}#${it.number}" }
            talks.keys.filter { it !in open && it != "$repo#$number" }.take(10).forEach(talks::remove)
        }
        return state
    }

    fun open(screen: Screen) {
        if (stack.lastOrNull() != screen) stack.add(screen)
    }

    fun open(row: Row) {
        if (row.number > 0) open(Screen.Talk(row.repo, row.number, row.anchor, row.title))
        if (row.id > 0 && row.unread) read(row)
    }

    fun back() {
        stack.removeLastOrNull()
    }

    /** At once here, then on the server. */
    fun read(row: Row) {
        inbox.value = inbox.value?.let { box ->
            box.copy(
                waiting = box.waiting.map { if (it.id == row.id && row.id > 0) it.copy(id = 0) else it },
                notifications = box.notifications.map { if (it.id == row.id) it.copy(unread = false) else it },
            )
        }
        Watch.drop(app, row.id)
        act { Core.tell("read", "id" to row.id) }
    }

    fun readAll() {
        val box = inbox.value ?: return
        val until = (box.notifications + box.waiting.filter { it.id > 0 }).maxOfOrNull { it.time } ?: return
        inbox.value = box.copy(
            waiting = box.waiting.map { it.copy(id = 0) },
            notifications = box.notifications.map { it.copy(unread = false) },
        )
        // A second more, because the server rounds.
        act { Core.tell("read_all", "until" to until + 1000) }
    }

    fun act(done: () -> Unit = {}, work: suspend () -> Unit) = viewModelScope.launch {
        try {
            work()
            done()
        } catch (stopped: CancellationException) {
            throw stopped
        } catch (problem: Throwable) {
            message = problem.message
            failed(problem)
        }
    }

    /** Runs while the app is in front. */
    suspend fun follow() {
        while (true) {
            if (account != null) {
                val talk = stack.lastOrNull() as? Screen.Talk
                if (talk == null) list().load()
            }
            delay(20_000)
        }
    }

    fun signedIn(next: Account) {
        viewModelScope.launch {
            withContext(Dispatchers.IO) {
                Vault.use(next)
                resume(next)
            }
            AmbosoApp.signedIn.complete(next)
            forgetLists()
            account = next
            stack.clear()
            tab = 0
            lists.forEach { it.load() }
            Watch.begin(app)
            // Takes note of what is there already, so that the next thing counts as new.
            runCatching { Watch.look(app) }
        }
    }

    /** Reads the login again: Rust may have renewed it since the list of accounts was shown. */
    fun switchTo(key: String) {
        viewModelScope.launch {
            withContext(Dispatchers.IO) {
                Vault.accounts().firstOrNull { it.key == key }
            }?.let(::signedIn)
        }
    }

    fun signOut() {
        val old = account ?: return
        viewModelScope.launch {
            runCatching { Core.tell("sign_out") }
            Watch.end(app)
            val next = withContext(Dispatchers.IO) {
                Vault.forget(old.key)
                Pictures.forget()
                Vault.accounts().firstOrNull()
            }
            forgetLists()
            stack.clear()
            account = null
            if (next != null) signedIn(next)
        }
    }

    private fun forgetLists() {
        lists.forEach { it.value = null }
        reading?.cancel()
        ahead.clear()
        talks.clear()
    }
}
