package app.oopbot.ui.files

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import app.oopbot.R
import app.oopbot.ui.theme.OopbotTokens
import app.oopbot.ui.theme.oopbotColors
import kotlinx.coroutines.launch

/** The multi-select bar: how many are checked, and trash/cut/copy/cancel for them. */
@Composable
internal fun SelectionBar(state: FileExplorerState, report: (String?) -> Unit) {
  val scope = rememberCoroutineScope()
  var confirmingTrash by remember { mutableStateOf(false) }
  BarRow {
    BarText(stringResource(R.string.files_selected_count, state.checked.size))
    BarAction(stringResource(R.string.files_move_to_trash)) { confirmingTrash = true }
    BarAction(stringResource(R.string.files_cut)) {
      state.clipboard = Clipboard(state.checked.toList(), copy = false)
      state.clearChecked()
    }
    BarAction(stringResource(R.string.files_copy)) {
      state.clipboard = Clipboard(state.checked.toList(), copy = true)
      state.clearChecked()
    }
    BarAction(stringResource(R.string.files_cancel)) { state.clearChecked() }
  }
  if (confirmingTrash) {
    ConfirmDialog(
      title = stringResource(R.string.files_move_to_trash),
      body = stringResource(R.string.files_trash_selected_note, state.checked.size),
      confirmLabel = stringResource(R.string.files_move_to_trash),
      onDismiss = { confirmingTrash = false },
      onConfirm = {
        confirmingTrash = false
        scope.launch { report(state.trash(state.checked.toList())) }
      },
    )
  }
}

/**
 * The clipboard bar: paste the cut/copied entries at the top of the root, or drop the clipboard. Pasting into a
 * folder is that folder's long-press "Paste here", which the hint under the bar names — the bar's own paste never
 * silently means the folder the user happens to be looking at.
 */
@Composable
internal fun ClipboardBar(state: FileExplorerState, report: (String?) -> Unit) {
  val scope = rememberCoroutineScope()
  val clip = state.clipboard ?: return
  Column {
    BarRow {
      BarText(
        stringResource(
          if (clip.copy) R.string.files_copied_count else R.string.files_cut_count,
          clip.paths.size,
        ),
      )
      BarAction(stringResource(R.string.files_paste_top)) {
        scope.launch { report(state.paste(ROOT_FOLDER)) }
      }
      BarAction(stringResource(R.string.files_cancel)) { state.clipboard = null }
    }
    Text(
      text = stringResource(R.string.files_paste_hint),
      modifier = Modifier.padding(
        start = OopbotTokens.Spacing.s12,
        end = OopbotTokens.Spacing.s12,
        bottom = OopbotTokens.Spacing.s4,
      ),
      color = oopbotColors.foregroundMuted,
      fontSize = OopbotTokens.FontSize.meta,
    )
  }
}

@Composable
internal fun BarRow(content: @Composable () -> Unit) {
  Row(
    modifier = Modifier
      .fillMaxWidth()
      .padding(horizontal = OopbotTokens.Spacing.s12, vertical = OopbotTokens.Spacing.s4),
    verticalAlignment = Alignment.CenterVertically,
  ) {
    content()
  }
}

@Composable
internal fun BarText(text: String) {
  Text(
    text = text,
    modifier = Modifier.padding(end = OopbotTokens.Spacing.s8),
    color = oopbotColors.foregroundMuted,
    fontSize = OopbotTokens.FontSize.base,
    fontWeight = FontWeight.SemiBold,
  )
}

@Composable
internal fun BarAction(label: String, onClick: () -> Unit) {
  Text(
    text = label,
    modifier = Modifier
      .clickable(onClick = onClick)
      .padding(horizontal = OopbotTokens.Spacing.s8, vertical = OopbotTokens.Spacing.s6),
    color = oopbotColors.accent,
    fontSize = OopbotTokens.FontSize.base,
    fontWeight = FontWeight.SemiBold,
    maxLines = 1,
  )
}
