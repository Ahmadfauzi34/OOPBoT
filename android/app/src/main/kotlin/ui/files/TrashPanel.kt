package app.oopbot.ui.files

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import app.oopbot.R
import app.oopbot.host.TrashEntry
import app.oopbot.ui.components.DialogConfirm
import app.oopbot.ui.components.OopbotDialog
import app.oopbot.ui.theme.OopbotTokens
import app.oopbot.ui.theme.oopbotColors
import java.text.DateFormat
import java.util.Date
import kotlinx.coroutines.launch

/**
 * [state]'s root trash: each entry with its origin, restore and permanent
 * delete (confirmed), and empty-trash (confirmed). Failures go to [report].
 */
@Composable
internal fun TrashPanel(state: FileExplorerState, report: (String?) -> Unit, onDismiss: () -> Unit) {
  val scope = rememberCoroutineScope()
  var entries by remember { mutableStateOf<List<TrashEntry>?>(null) }
  var confirmingPurge by remember { mutableStateOf<TrashEntry?>(null) }
  var confirmingEmpty by remember { mutableStateOf(false) }
  fun reload() {
    scope.launch {
      val (loaded, error) = state.trashEntries()
      entries = loaded
      report(error)
    }
  }
  LaunchedEffect(state) { reload() }
  OopbotDialog(
    title = stringResource(R.string.files_trash),
    confirm = DialogConfirm(
      label = stringResource(R.string.files_trash_empty),
      onClick = { confirmingEmpty = true },
      enabled = entries?.isNotEmpty() == true,
    ),
    dismissLabel = stringResource(R.string.files_close),
    onDismiss = onDismiss,
    icon = R.drawable.ic_lucide_trash_2,
  ) {
    TrashList(
      entries = entries,
      onRestore = { entry ->
        scope.launch {
          report(state.restoreTrash(listOf(entry.id)))
          reload()
        }
      },
      onPurge = { confirmingPurge = it },
    )
  }
  TrashConfirmations(
    confirmingPurge = confirmingPurge,
    confirmingEmpty = confirmingEmpty,
    onDismissPurge = { confirmingPurge = null },
    onDismissEmpty = { confirmingEmpty = false },
    onPurge = { entry ->
      confirmingPurge = null
      scope.launch {
        report(state.purgeTrash(listOf(entry.id), all = false))
        reload()
      }
    },
    onEmpty = {
      confirmingEmpty = false
      scope.launch {
        report(state.purgeTrash(emptyList(), all = true))
        reload()
      }
    },
  )
}

/** The trash entries list, or its loading/empty note. */
@Composable
private fun TrashList(entries: List<TrashEntry>?, onRestore: (TrashEntry) -> Unit, onPurge: (TrashEntry) -> Unit) {
  val loaded = entries
  when {
    loaded == null -> Text(
      text = stringResource(R.string.files_loading),
      color = oopbotColors.foregroundMuted,
      fontSize = OopbotTokens.FontSize.base,
    )

    loaded.isEmpty() -> Text(
      text = stringResource(R.string.files_trash_empty_note),
      color = oopbotColors.foregroundMuted,
      fontSize = OopbotTokens.FontSize.base,
    )

    else -> LazyColumn(modifier = Modifier.fillMaxWidth()) {
      items(loaded, key = { it.id }) { entry ->
        TrashRow(
          entry = entry,
          onRestore = { onRestore(entry) },
          onPurge = { onPurge(entry) },
        )
      }
    }
  }
}

/** The permanent-delete confirmations of the trash panel: one entry, or emptying it all. */
@Composable
private fun TrashConfirmations(
  confirmingPurge: TrashEntry?,
  confirmingEmpty: Boolean,
  onDismissPurge: () -> Unit,
  onDismissEmpty: () -> Unit,
  onPurge: (TrashEntry) -> Unit,
  onEmpty: () -> Unit,
) {
  confirmingPurge?.let { entry ->
    ConfirmDialog(
      title = stringResource(R.string.files_delete_permanently),
      body = stringResource(R.string.files_delete_permanently_note, entry.name),
      confirmLabel = stringResource(R.string.files_delete_permanently),
      onDismiss = onDismissPurge,
      onConfirm = { onPurge(entry) },
    )
  }
  if (confirmingEmpty) {
    ConfirmDialog(
      title = stringResource(R.string.files_trash_empty),
      body = stringResource(R.string.files_trash_empty_confirm),
      confirmLabel = stringResource(R.string.files_trash_empty),
      onDismiss = onDismissEmpty,
      onConfirm = onEmpty,
    )
  }
}

@Composable
private fun TrashRow(entry: TrashEntry, onRestore: () -> Unit, onPurge: () -> Unit) {
  Row(
    modifier = Modifier.fillMaxWidth().padding(vertical = OopbotTokens.Spacing.s6),
    verticalAlignment = Alignment.CenterVertically,
  ) {
    Column(modifier = Modifier.weight(1f)) {
      Text(
        text = entry.name,
        color = oopbotColors.foreground,
        fontSize = OopbotTokens.FontSize.base,
        fontWeight = FontWeight.SemiBold,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
      )
      Text(
        text = entry.originalPath + " · " + formatDeleted(entry.deletedAt),
        color = oopbotColors.foregroundMuted,
        fontSize = OopbotTokens.FontSize.meta,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
      )
    }
    TrashAction(stringResource(R.string.files_restore), onRestore)
    TrashAction(stringResource(R.string.files_delete_permanently), onPurge)
  }
}

@Composable
private fun TrashAction(label: String, onClick: () -> Unit) {
  Text(
    text = label,
    modifier = Modifier
      .clickable(onClick = onClick)
      .padding(horizontal = OopbotTokens.Spacing.s8, vertical = OopbotTokens.Spacing.s6),
    color = oopbotColors.accent,
    fontSize = OopbotTokens.FontSize.base,
    fontWeight = FontWeight.SemiBold,
  )
}

/** A destructive confirmation: [body] says what is lost, [confirmLabel] does it. */
@Composable
internal fun ConfirmDialog(
  title: String,
  body: String,
  confirmLabel: String,
  onDismiss: () -> Unit,
  onConfirm: () -> Unit,
) {
  OopbotDialog(
    title = title,
    confirm = DialogConfirm(label = confirmLabel, onClick = onConfirm),
    dismissLabel = stringResource(R.string.files_cancel),
    onDismiss = onDismiss,
    icon = R.drawable.ic_lucide_trash_2,
  ) {
    Text(
      text = body,
      color = oopbotColors.foreground,
      fontSize = OopbotTokens.FontSize.base,
    )
  }
}

private fun formatDeleted(millis: Long): String = if (millis > 0) {
  DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT).format(Date(millis))
} else {
  ""
}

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

/** The clipboard bar: paste the cut/copied entries at the root, or drop the clipboard. */
@Composable
internal fun ClipboardBar(state: FileExplorerState, report: (String?) -> Unit) {
  val scope = rememberCoroutineScope()
  val clip = state.clipboard ?: return
  BarRow {
    BarText(
      stringResource(
        if (clip.copy) R.string.files_copied_count else R.string.files_cut_count,
        clip.paths.size,
      ),
    )
    BarAction(stringResource(R.string.files_paste)) {
      scope.launch { report(state.paste(ROOT_FOLDER)) }
    }
    BarAction(stringResource(R.string.files_cancel)) { state.clipboard = null }
  }
}

@Composable
private fun BarRow(content: @Composable () -> Unit) {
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
private fun BarText(text: String) {
  Text(
    text = text,
    modifier = Modifier.padding(end = OopbotTokens.Spacing.s8),
    color = oopbotColors.foregroundMuted,
    fontSize = OopbotTokens.FontSize.base,
    fontWeight = FontWeight.SemiBold,
  )
}

@Composable
private fun BarAction(label: String, onClick: () -> Unit) {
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
