package app.oopbot.agent

import androidx.compose.runtime.Immutable
import org.json.JSONObject

/** What a tool call's row notes about its result, beside its arguments. */
@Immutable
sealed interface StepFigure {
  /** An edit or write changed the file by [added] and [removed] lines. */
  @Immutable
  data class Lines(val added: Int, val removed: Int) : StepFigure

  /** A shell command exited with [code], other than 0. */
  @Immutable
  data class Exit(val code: Int) : StepFigure

  /** A shell command ran past its timeout. */
  data object TimedOut : StepFigure

  /** A shell command was stopped. */
  data object Stopped : StepFigure
}

/**
 * This call finished with [output], failed or not, and the `details` [result] carries, which set its figure. It
 * also records that a result arrived ([TimelineItem.ToolCall.hadResult]).
 */
internal fun TimelineItem.ToolCall.withResult(output: String?, failed: Boolean, result: JSONObject?) = copy(
  output = output,
  isError = failed,
  status = ToolStatus.Done,
  figure = stepFigure(toolName, args, output, failed, result?.optJSONObject("details")),
  hadResult = true,
)

/**
 * The figure for a [toolName] call with [args] whose result came: [output], whether it [failed], and the result's
 * [details]. Edits count the `+` and `-` lines of the diff the engine's edit tool returns, so an edit from before the engine returned
 * one, or one that failed, has none. A write counts the lines it wrote. A shell command that failed reads its
 * status from the last line the engine appends to the output; one that didn't fail has no status to read, and
 * the same words in its own output are just output.
 */
internal fun stepFigure(
  toolName: String,
  args: JSONObject?,
  output: String?,
  failed: Boolean,
  details: JSONObject?,
): StepFigure? = when (toolName) {
  "edit" -> editFigure(failed, details)
  "write" -> args?.optString("content")?.takeUnless { failed }?.let { StepFigure.Lines(lineCount(it), 0) }
  "bash" -> if (failed) output?.let(::shellStatus) else null
  else -> null
}

private fun editFigure(failed: Boolean, details: JSONObject?): StepFigure.Lines? {
  if (failed || details == null) return null
  val added = details.optInt("linesAdded", -1)
  val removed = details.optInt("linesRemoved", -1)
  if (added >= 0 && removed >= 0) return StepFigure.Lines(added, removed)
  return details.optString("diff").takeIf { it.isNotEmpty() }?.let(::diffLines)
}

/** The `+` and `-` lines of the engine's diff (`+12 text`, `-12 text`); context lines start with a space. */
private fun diffLines(diff: String): StepFigure.Lines {
  var added = 0
  var removed = 0
  for ((index, line) in diff.lineSequence().withIndex()) {
    when {
      // A plain unified diff's file headers, its first two lines, are not changed lines.
      index < 2 && (line.startsWith("+++") || line.startsWith("---")) -> Unit

      line.firstOrNull() == '+' -> added++

      line.firstOrNull() == '-' -> removed++
    }
  }
  return StepFigure.Lines(added, removed)
}

/** How many lines [text] holds; a final line break ends the last line rather than starting another. */
private fun lineCount(text: String): Int {
  if (text.isEmpty()) return 0
  val breaks = text.count { it == '\n' }
  return if (text.endsWith('\n')) breaks else breaks + 1
}

/**
 * The status the engine's shell tool appends as a failed command's last output line, or null when it says none.
 * The timeout and abort wordings are the engine's older forms, kept for results that still carry them.
 */
private fun shellStatus(output: String): StepFigure? {
  val last = output.trimEnd().substringAfterLast('\n')
  if (last == "Command aborted") return StepFigure.Stopped
  if (TIMED_OUT.matches(last)) return StepFigure.TimedOut
  return EXITED.matchEntire(last)?.groupValues?.get(1)?.toIntOrNull()?.let(StepFigure::Exit)
}

private val EXITED = Regex("""Command exited with code (-?\d+)""")
private val TIMED_OUT = Regex("""Command timed out after \d+(\.\d+)? seconds""")
