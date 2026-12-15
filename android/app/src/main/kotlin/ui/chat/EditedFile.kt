package app.oopbot.ui.chat

import androidx.compose.runtime.Immutable
import app.oopbot.agent.StepFigure
import app.oopbot.agent.TimelineItem
import app.oopbot.agent.ToolStatus

/**
 * One file the agent changed, as its latest finished edit or write call in this chat shows it. [diff] is that call's
 * `(oldText, newText)` pairs — a write's whole content as one added side, the absent side null — for the sheet's
 * expandable diff; empty when the call's arguments carried none.
 */
@Immutable
internal data class EditedFile(
  val key: String,
  val path: String,
  val figure: StepFigure?,
  val diff: List<Pair<String?, String?>> = emptyList(),
)

/** The tools that change a file, by the UI name the engine's RPC layer sends the app. */
private val EDIT_TOOLS = setOf("edit", "write")

/**
 * The files the agent changed in this chat, newest edit first, one row per path: a finished edit or write call whose
 * terminal result arrived (`hadResult`, set only when the call finished through `withResult`). A call the run settled
 * without a result — the engine died mid-call — leaves no row, as does one that only got a partial update while it
 * waited, for permission say, before the engine died: a partial update writes `output` but never sets `hadResult`.
 * Other tools leave no row either: of the built-in tools, only `edit` and `write` write a file; `bash` can write one
 * too, but it is deliberately out of scope for this list, as are plugin tools. A path edited twice keeps only its
 * latest call.
 *
 * Two limits, both by design for this version. Dedup compares the path string as the agent typed it: the engine's
 * `expand_path` only expands `~` at execution time, so the same file spelled two ways lists twice. And a compaction
 * clears the list: reseeding replaces the history, and the list follows the reseeded history, so a file edited before
 * the compaction does not come back.
 */
internal fun editedFiles(items: List<TimelineItem>): List<EditedFile> = items.asReversed()
  .filterIsInstance<TimelineItem.ToolCall>()
  .filter { it.toolName in EDIT_TOOLS }
  .filter { it.status == ToolStatus.Done && !it.isError && it.hadResult }
  .mapNotNull { call ->
    call.args?.stringOrNull("path")?.takeIf { it.isNotBlank() }?.let { path ->
      EditedFile(call.key, path, call.figure, callDiff(call))
    }
  }
  .distinctBy { it.path }

/**
 * [call]'s diff pairs: an edit's replacements, or a write's content as the added side of one pair. An empty
 * side becomes absent (null), so a side that remains — even one blank line, `"\n"` — is a side that shows.
 */
private fun callDiff(call: TimelineItem.ToolCall): List<Pair<String?, String?>> = when (call.toolName) {
  "edit" -> editPairs(call.args)
  "write" -> call.args?.stringOrNull("content")?.let { listOf(null to it.ifEmpty { null }) }.orEmpty()
  else -> emptyList()
}
