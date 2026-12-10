package app.oopbot.ui.chat

import app.oopbot.agent.StepFigure
import app.oopbot.agent.TimelineItem
import app.oopbot.agent.ToolStatus

/** One file the agent changed, as its latest finished edit or write call in this chat shows it. */
internal data class EditedFile(
  val key: String,
  val path: String,
  val toolName: String,
  val figure: StepFigure?,
)

/** The tools that change a file, by the UI name the engine's RPC layer sends the app. */
private val EDIT_TOOLS = setOf("edit", "write")

/**
 * The files the agent changed in this chat, newest edit first, one row per path: a finished edit or write call whose
 * result says it succeeded. Failed calls changed nothing, unfinished ones nothing yet, and other tools never touch a
 * file, so they leave no row. A path edited twice keeps only its latest call.
 */
internal fun editedFiles(items: List<TimelineItem>): List<EditedFile> {
  val seen = HashSet<String>()
  val edited = ArrayList<EditedFile>()
  for (item in items.asReversed()) {
    if (item !is TimelineItem.ToolCall) continue
    if (item.toolName !in EDIT_TOOLS || item.status != ToolStatus.Done || item.isError) continue
    val path = item.args?.stringOrNull("path")?.takeIf { it.isNotBlank() } ?: continue
    if (!seen.add(path)) continue
    edited += EditedFile(item.key, path, item.toolName, item.figure)
  }
  return edited
}
