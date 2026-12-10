package app.oopbot.ui.chat

import app.oopbot.agent.StepFigure
import app.oopbot.agent.TimelineItem
import app.oopbot.agent.ToolStatus

/** One file the agent changed, as its latest finished edit or write call in this chat shows it. */
internal data class EditedFile(val key: String, val path: String, val toolName: String, val figure: StepFigure?)

/** The tools that change a file, by the UI name the engine's RPC layer sends the app. */
private val EDIT_TOOLS = setOf("edit", "write")

/**
 * The files the agent changed in this chat, newest edit first, one row per path: a finished edit or write call whose
 * result arrived (`output` is not null). A call the run settled without a result — the engine died mid-call —
 * leaves no row, as do failed and unfinished calls. Other tools leave no row either: of the built-in tools, only
 * `edit` and `write` write a file; `bash` can write one too, but it is deliberately out of scope for this list, as
 * are plugin tools. A path edited twice keeps only its latest call.
 */
internal fun editedFiles(items: List<TimelineItem>): List<EditedFile> {
  return items.asReversed()
    .filterIsInstance<TimelineItem.ToolCall>()
    .filter { it.toolName in EDIT_TOOLS }
    .filter { it.status == ToolStatus.Done && !it.isError && it.output != null }
    .mapNotNull { call ->
      call.args?.stringOrNull("path")?.takeIf { it.isNotBlank() }?.let { path ->
        EditedFile(call.key, path, call.toolName, call.figure)
      }
    }
    .distinctBy { it.path }
}
