package app.oopbot.ui.chat

import org.json.JSONObject

/** The sheet or dialog the chat screen shows over the stream; at most one at a time. */
internal sealed interface ChatSheet {
  /** The model picker, its search starting at [query], with the thinking levels under it. */
  data class Model(val query: String = "") : ChatSheet

  data object Rename : ChatSheet

  data object ConfirmReload : ChatSheet

  /** Archiving would stop the run the engine is working on. */
  data object ConfirmArchive : ChatSheet

  /** The detail sheet of the thinking block or tool call with this timeline key. */
  data class Tool(val key: String) : ChatSheet

  /** `/session`: the engine's `get_session_stats` data. */
  data class SessionInfo(val stats: JSONObject) : ChatSheet

  /** The whole of the extension widget with this key. */
  data class Widget(val key: String) : ChatSheet

  /** The chat's subagents, from the Subagents tab. */
  data object Subagents : ChatSheet

  /** The files the agent edited in this chat, from the Changes tab. */
  data object Changes : ChatSheet

  /** `/fork`: the user messages (`entryId`, `text`) a fork can start from. */
  data class Fork(val messages: List<JSONObject>) : ChatSheet
}

/**
 * Whether [sheet]'s target is gone, so the sheet should dismiss itself instead of rendering blank.
 * Only Tool, Widget and Changes point at something that can vanish under them — a timeline row reseeded
 * away, a widget cleared by its extension (or by an engine restart, which dismisses for good: the sheet
 * does not reopen when the widget returns), an edited-files list emptied. Every other variant carries its
 * own data or accepts emptiness, so it never dismisses for a missing target. [targetPresent] is the
 * caller's presence check for the variant it holds; it is ignored for variants without a target.
 */
internal fun sheetTargetGone(sheet: ChatSheet?, targetPresent: Boolean): Boolean = when (sheet) {
  is ChatSheet.Tool, is ChatSheet.Widget, ChatSheet.Changes -> !targetPresent
  else -> false
}
