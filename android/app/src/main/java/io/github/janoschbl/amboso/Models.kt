package io.github.janoschbl.amboso

import androidx.compose.runtime.Immutable
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement

// What crates/mobile/src/view.rs sends.

@Serializable
data class Account(
    val server: String,
    val issuer: String,
    val login: String,
    val avatar: String = "",
    val tokens: JsonElement,
) {
    val key get() = "$login@$server"
    val host get() = server.substringAfter("://")
}

@Immutable @Serializable
data class Person(val login: String, val avatar: String)

@Immutable @Serializable
data class Row(
    val key: String,
    val id: Long,
    val repo: String,
    val number: Long,
    val kind: String,
    val state: String,
    val title: String,
    val time: Long,
    val who: String,
    val avatar: String,
    val text: String,
    val mention: Boolean,
    val review: Boolean,
    val unread: Boolean,
    val anchor: Long,
    val comments: Long,
    val url: String,
)

@Immutable @Serializable
data class Inbox(val waiting: List<Row>, val notifications: List<Row>)

@Serializable
data class News(val rows: List<Row>, val unread: List<Long>)

@Immutable @Serializable
data class Pulls(
    val requested: List<Row>,
    val created: List<Row>,
    val assigned: List<Row>,
    val involved: List<Row>,
)

@Immutable @Serializable
data class Issues(val assigned: List<Row>, val created: List<Row>, val mentioned: List<Row>)

@Immutable @Serializable
data class Repo(
    val name: String,
    val about: String,
    val pulls: Long,
    val issues: Long,
    @SerialName("private") val hidden: Boolean,
)

@Immutable @Serializable
data class Run(val t: String, val s: Int = 0, val u: String = "")

@Immutable @Serializable
data class Item(val done: Boolean? = null, val blocks: List<Block>)

@Immutable @Serializable
data class CodeLine(val t: String, val s: List<Int>)

@Immutable @Serializable
sealed interface Block {
    @Serializable @SerialName("text") data class Text(val runs: List<Run>) : Block
    @Serializable @SerialName("head") data class Head(val level: Int, val runs: List<Run>) : Block
    @Serializable @SerialName("code") data class Code(val lang: String, val lines: List<CodeLine>) : Block
    @Serializable @SerialName("quote") data class Quote(val blocks: List<Block>) : Block
    @Serializable @SerialName("list") data class Bullets(val start: Long, val items: List<Item>) : Block
    @Serializable @SerialName("table") data class Table(val rows: List<List<List<Run>>>) : Block
    @Serializable @SerialName("image") data class Image(val url: String) : Block
    @Serializable @SerialName("video") data class Video(val url: String) : Block
    @Serializable @SerialName("rule") data object Rule : Block
}

@Immutable @Serializable
data class Link(val label: String, val url: String)

/** A line of code. `c` is `+`, `-`, a space, or `@` at the start of a section. */
@Immutable @Serializable
data class Line(val c: String, val o: Int, val n: Int, val t: String, val s: List<Int>)

@Immutable @Serializable
data class Remark(
    val id: Long,
    val path: String,
    val code: List<Line>,
    val person: Person,
    val time: Long,
    val blocks: List<Block>,
    val mention: Boolean,
    val resolved: Boolean,
)

@Immutable @Serializable
data class Entry(
    val id: Long,
    val speech: Boolean,
    val icon: String,
    val tone: String,
    val person: Person,
    val action: String,
    val time: Long,
    val blocks: List<Block>,
    val links: List<Link>,
    val remarks: List<Remark>,
    val mention: Boolean,
    val own: Boolean,
    val source: String,
)

@Immutable @Serializable
data class Verdict(val person: Person, val state: String)

@Immutable @Serializable
data class Check(val name: String, val status: String, val text: String, val url: String)

@Immutable @Serializable
data class Label(val name: String, val color: String)

@Immutable @Serializable
data class Style(val id: String, val label: String)

@Immutable @Serializable
data class Conversation(
    val repo: String,
    val number: Long,
    val kind: String,
    val state: String,
    val title: String,
    val url: String,
    val base: String,
    val head: String,
    val sha: String,
    val added: Long,
    val removed: Long,
    val files: Long,
    val mergeable: Boolean,
    @SerialName("can_push") val canPush: Boolean,
    val own: Boolean,
    val styles: List<Style>,
    val style: String,
    val entries: List<Entry>,
    val verdicts: List<Verdict>,
    val checks: List<Check>,
    val labels: List<Label>,
    val assignees: List<Person>,
    val participants: List<Person>,
) {
    val pull get() = kind == "pull"
    /** Title and state, as the server allows it. */
    val mayEdit get() = own || canPush
}

@Immutable @Serializable
data class FileView(
    val head: String = "",
    val path: String,
    @SerialName("old_path") val oldPath: String,
    val change: String,
    val binary: Boolean,
    val added: Int,
    val removed: Int,
    val more: Int,
    val lines: List<Line>,
)

@Immutable @Serializable
data class Commit(
    val sha: String,
    val title: String,
    val body: String,
    val person: Person,
    val time: Long,
    val url: String,
)

@Serializable
data class Target(val repo: String, val number: Long, val anchor: Long)
