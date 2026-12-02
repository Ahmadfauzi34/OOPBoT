package io.jeph.oopbot.core.model

/** A chat a notification or inbox item opens: its project folder and session file. */
internal data class ChatLocation(val cwd: String, val sessionPath: String)

/** Why a chat is in the chat inbox. */
internal enum class InboxReason { Finished, Failed, Exited, Waiting }

/**
 * A chat the user hasn't seen since [reason] happened in it at [at] (epoch millis): its [title] and [detail] (the
 * reply, error or question) as they were then, either null when there was none. [asker] names the subagent whose
 * question the chat waits on, set only when no one else could have asked it.
 */
internal data class InboxEntry(
  val location: ChatLocation,
  val reason: InboxReason,
  val title: String?,
  val detail: String?,
  val at: Long,
  val asker: String? = null,
)
