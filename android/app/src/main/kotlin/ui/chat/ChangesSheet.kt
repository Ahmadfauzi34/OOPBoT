package app.oopbot.ui.chat

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import app.oopbot.R
import app.oopbot.agent.StepFigure
import app.oopbot.ui.components.LucideIcon
import app.oopbot.ui.components.OopbotSheet
import app.oopbot.ui.theme.OopbotFonts
import app.oopbot.ui.theme.OopbotTokens
import app.oopbot.ui.theme.oopbotColors
import java.text.NumberFormat

private const val SHEET_MAX_HEIGHT = 0.9f

/** The files the agent edited in this chat, newest first — not the git status the Explorer's Changes tab shows;
 * tapping one opens its tool call. */
@Composable
internal fun ChangesSheet(files: List<EditedFile>, onOpenTool: (key: String) -> Unit, onDismiss: () -> Unit) {
  OopbotSheet(onDismissRequest = onDismiss, maxHeightFraction = SHEET_MAX_HEIGHT) { dismiss ->
    LaunchedEffect(files.isEmpty()) { if (files.isEmpty()) dismiss {} }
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

/** One edited file: its path, and the lines its edit added and removed when the tool reported them. */
@Composable
private fun EditedFileRow(file: EditedFile, onClick: () -> Unit) {
  Row(
    modifier = Modifier
      .fillMaxWidth()
      .clickable(role = Role.Button, onClick = onClick)
      .padding(
        start = OopbotTokens.Spacing.s16,
        end = OopbotTokens.Spacing.s16,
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
    EditFigureText(file.figure)
  }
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
