package app.oopbot.ui.chat

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import app.oopbot.R
import app.oopbot.agent.StepFigure
import app.oopbot.ui.components.LucideIcon
import app.oopbot.ui.components.OopbotSheet
import app.oopbot.ui.components.fileLanguage
import app.oopbot.ui.theme.OopbotFonts
import app.oopbot.ui.theme.OopbotTokens
import app.oopbot.ui.theme.oopbotColors
import java.text.NumberFormat

private const val SHEET_MAX_HEIGHT = 0.9f

/** The most diff lines one expanded file shows; the rest is counted in a note under the diff. */
internal const val MAX_DIFF_LINES = 300

/**
 * The files the agent edited in this chat, newest first — not the git status the Explorer's Changes tab shows.
 * Tapping a file opens its tool call; its chevron expands the call's diff in place, and collapses it again.
 */
@Composable
internal fun ChangesSheet(files: List<EditedFile>, onOpenTool: (key: String) -> Unit, onDismiss: () -> Unit) {
  OopbotSheet(onDismissRequest = onDismiss, maxHeightFraction = SHEET_MAX_HEIGHT) { dismiss ->
    LaunchedEffect(files.isEmpty()) { if (sheetTargetGone(ChatSheet.Changes, files.isNotEmpty())) dismiss {} }
    SheetHeader(files.size)
    LazyColumn(modifier = Modifier.weight(1f, fill = false)) {
      items(files, key = { it.key }, contentType = { "editedFile" }) { file ->
        EditedFileRow(file, onClick = { dismiss { onOpenTool(file.key) } })
      }
    }
  }
}

/**
 * The git-commit icon beside "Changes", over how many files the agent edited — and what this list is: the files the
 * agent edited in this chat, not the git status the Explorer's Changes tab shows.
 */
@Composable
private fun SheetHeader(count: Int) {
  val colors = oopbotColors
  val numbers = remember { NumberFormat.getIntegerInstance() }
  Row(
    modifier = Modifier.padding(
      start = OopbotTokens.Spacing.s16,
      end = OopbotTokens.Spacing.s16,
      bottom = OopbotTokens.Spacing.s12,
    ),
    verticalAlignment = Alignment.CenterVertically,
    horizontalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s8),
  ) {
    LucideIcon(
      icon = R.drawable.ic_lucide_git_commit_horizontal,
      contentDescription = null,
      size = OopbotTokens.IconSize.md,
      tint = colors.accent,
    )
    Column(modifier = Modifier.weight(1f)) {
      Text(
        text = stringResource(R.string.git_explorer_changes),
        color = colors.foreground,
        fontSize = OopbotTokens.FontSize.lg,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
      )
      Text(
        text = stringResource(R.string.changes_sheet_subtitle),
        color = colors.foregroundMuted,
        fontSize = OopbotTokens.FontSize.sm,
        maxLines = 2,
        overflow = TextOverflow.Ellipsis,
      )
    }
    Text(
      text = numbers.format(count),
      color = colors.foregroundMuted,
      fontSize = OopbotTokens.FontSize.lg,
    )
  }
}

/**
 * One edited file: tapping its name (or the chevron) expands the diff under the row and collapses it again;
 * tapping the +added/-removed figure, or long-pressing the row, opens the tool call. A file without a diff
 * opens the tool call on tap, having nothing to expand.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun EditedFileRow(file: EditedFile, onClick: () -> Unit) {
  var expanded by rememberSaveable(file.key) { mutableStateOf(false) }
  val hasDiff = file.diff.any { (oldText, newText) -> oldText != null || newText != null }
  Column {
    Row(
      modifier = Modifier
        .fillMaxWidth()
        .combinedClickable(
          role = Role.Button,
          onClick = { if (hasDiff) expanded = !expanded else onClick() },
          onLongClick = onClick,
          onLongClickLabel = stringResource(R.string.changes_open_tool),
        )
        .padding(
          start = OopbotTokens.Spacing.s16,
          end = OopbotTokens.Spacing.s8,
          top = OopbotTokens.Spacing.s12,
          bottom = OopbotTokens.Spacing.s12,
        ),
      verticalAlignment = Alignment.CenterVertically,
      horizontalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s8),
    ) {
      Text(
        text = file.path,
        modifier = Modifier.weight(1f),
        color = oopbotColors.foreground,
        fontFamily = OopbotFonts.mono,
        fontSize = OopbotTokens.FontSize.base,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
      )
      val figure = file.figure as? StepFigure.Lines
      if (figure != null && (figure.added != 0 || figure.removed != 0)) {
        Box(Modifier.clickable(role = Role.Button, onClick = onClick)) {
          EditFigureText(file.figure)
        }
      }
      if (hasDiff) {
        DiffChevron(expanded) { expanded = !expanded }
      }
    }
    AnimatedVisibility(
      visible = expanded,
      enter = expandVertically(),
      exit = shrinkVertically(),
    ) {
      ExpandedDiff(file)
    }
  }
}

/** The row's expand/collapse chevron: right while the diff is hidden, up while it shows. */
@Composable
private fun DiffChevron(expanded: Boolean, onToggle: () -> Unit) {
  val state = stringResource(
    if (expanded) R.string.changes_diff_expanded else R.string.changes_diff_collapsed,
  )
  Box(
    modifier = Modifier
      .size(48.dp)
      .semantics { stateDescription = state }
      .clickable(role = Role.Button, onClick = onToggle),
    contentAlignment = Alignment.Center,
  ) {
    LucideIcon(
      icon = if (expanded) R.drawable.ic_lucide_chevron_up else R.drawable.ic_lucide_chevron_right,
      contentDescription = stringResource(
        if (expanded) R.string.changes_collapse_diff else R.string.changes_expand_diff,
      ),
      size = OopbotTokens.IconSize.md,
      tint = oopbotColors.foregroundMuted,
    )
  }
}

/** [file]'s diff under its row, capped at [MAX_DIFF_LINES] lines with the rest counted in a note. */
@Composable
private fun ExpandedDiff(file: EditedFile) {
  Column(
    modifier = Modifier.padding(
      start = OopbotTokens.Spacing.s16,
      end = OopbotTokens.Spacing.s16,
      bottom = OopbotTokens.Spacing.s12,
    ),
  ) {
    val (shown, hidden) = remember(file.diff) { capDiff(file.diff, MAX_DIFF_LINES) }
    EditDiff(shown, fileLanguage(file.path))
    if (hidden > 0) {
      Text(
        text = pluralStringResource(R.plurals.changes_diff_more_lines, hidden, hidden),
        modifier = Modifier.padding(top = OopbotTokens.Spacing.s8),
        color = oopbotColors.foregroundMuted,
        fontSize = OopbotTokens.FontSize.sm,
      )
    }
  }
}

/**
 * [diff] cut to at most [maxLines] lines across its pairs, removed side first within a pair, and how many lines
 * were left out. A side cut to nothing drops out of its pair; a pair cut to nothing drops out of the list.
 */
internal fun capDiff(diff: List<Pair<String?, String?>>, maxLines: Int): Pair<List<Pair<String?, String?>>, Int> {
  var budget = maxLines
  var hidden = 0
  val shown = diff.mapNotNull { (oldText, newText) ->
    val oldLines = diffLines(oldText)
    val newLines = diffLines(newText)
    val keptOld = oldLines.take(budget.coerceAtLeast(0))
    budget -= keptOld.size
    val keptNew = newLines.take(budget.coerceAtLeast(0))
    budget -= keptNew.size
    hidden += (oldLines.size - keptOld.size) + (newLines.size - keptNew.size)
    // A side cut to nothing — or absent to begin with — stays absent; a kept blank line joins to "" and shows.
    val shownOld = keptOld.takeIf { it.isNotEmpty() }?.joinToString("\n")
    val shownNew = keptNew.takeIf { it.isNotEmpty() }?.joinToString("\n")
    if (shownOld == null && shownNew == null) null else shownOld to shownNew
  }
  return shown to hidden
}

/**
 * [text]'s lines for the cap: exactly one trailing line terminator is dropped — it ends the last line rather
 * than starting a new one — while further trailing newlines are blank lines of their own and stay counted.
 */
private fun diffLines(text: String?): List<String> = when {
  text == null -> emptyList()
  text.endsWith("\r\n") -> text.dropLast(2).lines()
  text.endsWith('\n') || text.endsWith('\r') -> text.dropLast(1).lines()
  else -> text.lines()
}

/** An edit's lines added and removed, green and red like the chat row's figure; nothing when it reported none. */
@Composable
private fun EditFigureText(figure: StepFigure?) {
  val colors = oopbotColors
  val numbers = remember { NumberFormat.getIntegerInstance() }
  if (figure !is StepFigure.Lines) return
  if (figure.added == 0 && figure.removed == 0) return
  Text(
    text = buildAnnotatedString {
      if (figure.added > 0) {
        withStyle(SpanStyle(color = colors.dotSuccess)) {
          append(stringResource(R.string.chat_figure_added, numbers.format(figure.added)))
        }
      }
      if (figure.added > 0 && figure.removed > 0) append(' ')
      if (figure.removed > 0) {
        withStyle(SpanStyle(color = colors.destructive)) {
          append(stringResource(R.string.chat_figure_removed, numbers.format(figure.removed)))
        }
      }
    },
    fontSize = OopbotTokens.FontSize.base,
    maxLines = 1,
  )
}
