package app.oopbot.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.HorizontalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.dp
import app.oopbot.ui.components.CodeText
import app.oopbot.ui.components.rememberHighlightedCode
import app.oopbot.ui.components.splitLines
import app.oopbot.ui.theme.OopbotTokens
import app.oopbot.ui.theme.oopbotColors
import org.json.JSONArray
import org.json.JSONObject

/**
 * Removed lines on a destructive tint, added lines on a success tint, one block per replacement. Each side
 * is coloured for [language] as a whole, so strings and comments spanning lines keep their colour. A null
 * side is absent — a write has no removed side — while an empty side is one blank line and still shows.
 */
@Composable
internal fun EditDiff(edits: List<Pair<String?, String?>>, language: String?) {
  if (edits.isEmpty()) return
  val colors = oopbotColors
  SheetCode(padding = 0.dp) {
    Column(modifier = Modifier.width(IntrinsicSize.Max).padding(vertical = OopbotTokens.Spacing.s8)) {
      edits.forEachIndexed { index, (oldText, newText) ->
        if (index > 0) {
          HorizontalDivider(
            modifier = Modifier.padding(vertical = OopbotTokens.Spacing.s8),
            thickness = 1.dp,
            color = colors.border,
          )
        }
        if (oldText != null) {
          val removed = rememberHighlightedCode(oldText, language)
          removed.splitLines().forEach { DiffLine("- ", it, colors.destructive.copy(alpha = 0.16f)) }
        }
        if (newText != null) {
          val added = rememberHighlightedCode(newText, language)
          added.splitLines().forEach { DiffLine("+ ", it, colors.dotSuccess.copy(alpha = 0.16f)) }
        }
      }
    }
  }
}

@Composable
private fun DiffLine(marker: String, line: AnnotatedString, tint: Color) {
  Row(modifier = Modifier.fillMaxWidth().background(tint).padding(horizontal = OopbotTokens.Spacing.s12)) {
    CodeText(AnnotatedString(marker) + line)
  }
}

/**
 * `(oldText, newText)` pairs of the engine 1.5.0's edit tool arguments: `edits[]`, which some models send as a
 * JSON string or a single object, plus the legacy top-level `oldText`/`newText`. An empty side becomes absent
 * (null): a pure insertion has no removed side, a pure deletion no added side.
 */
internal fun editPairs(args: JSONObject?): List<Pair<String?, String?>> {
  if (args == null) return emptyList()
  val raw = args.opt("edits")
  // A string that is not a JSON array shows no diff; the tool result says what the engine made of it.
  val edits = raw as? JSONArray
    ?: (raw as? JSONObject)?.let { JSONArray().put(it) }
    ?: (raw as? String)?.let { runCatching { JSONArray(it) }.getOrNull() }
  val pairs = (0 until (edits?.length() ?: 0)).mapNotNull { index ->
    val edit = edits?.optJSONObject(index)
    edit?.stringOrNull("oldText")?.let { oldText ->
      oldText.ifEmpty { null } to edit.stringOrNull("newText").orEmpty().ifEmpty { null }
    }
  }
  val legacyOld = args.stringOrNull("oldText") ?: return pairs
  return pairs + (legacyOld.ifEmpty { null } to args.stringOrNull("newText").orEmpty().ifEmpty { null })
}
