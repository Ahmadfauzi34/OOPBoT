package app.oopbot.ui.settings

import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import app.oopbot.R
import app.oopbot.host.BackupInfo
import app.oopbot.host.EngineVersionReport
import app.oopbot.ui.chat.ConfirmDialog

/** Names a file that isn't a readable backup, since its time is only when the file last changed. */
@Composable
internal fun BackupDeleteDialog(
  backup: BackupInfo,
  report: EngineVersionReport?,
  onConfirm: () -> Unit,
  onDismiss: () -> Unit,
) {
  val context = LocalContext.current
  ConfirmDialog(
    title = stringResource(R.string.backups_delete_title),
    text = (
      if (backup.error != null) {
        stringResource(R.string.backups_delete_file_text, backup.name)
      } else {
        stringResource(R.string.backups_delete_text, backupTime(context, backup))
      }
      ) + (
      report?.takeIf { !it.isMatch }?.let {
        "\n\n" + stringResource(R.string.backups_delete_skew, it.expected)
      }.orEmpty()
      ),
    confirmLabel = stringResource(
      if (report?.isMatch == false) R.string.backups_delete_anyway else R.string.backups_delete,
    ),
    destructive = true,
    icon = R.drawable.ic_lucide_trash_2,
    onConfirm = onConfirm,
    onDismiss = onDismiss,
  )
}

/** Restore confirmation; under known skew/unknown it names the direction and pair explicitly (D3). */
@Composable
internal fun BackupRestoreDialog(
  backup: BackupInfo,
  report: EngineVersionReport?,
  onConfirm: () -> Unit,
  onDismiss: () -> Unit,
) {
  val context = LocalContext.current
  val skewText = report?.takeIf { !it.isMatch }?.let { restoreSkewText(it) }
  ConfirmDialog(
    title = stringResource(R.string.backups_restore_title),
    text = stringResource(R.string.backups_restore_text, backupTime(context, backup)) +
      skewText?.let { "\n\n$it" }.orEmpty(),
    confirmLabel = stringResource(
      if (skewText != null) R.string.backups_restore_anyway else R.string.backups_restore,
    ),
    destructive = true,
    icon = R.drawable.ic_lucide_archive_restore,
    onConfirm = onConfirm,
    onDismiss = onDismiss,
  )
}

/** Restore/delete confirmations for the screen; skew text lives in the dialogs themselves (D3). */
@Composable
internal fun BackupDialogs(
  restoring: BackupInfo?,
  deleting: BackupInfo?,
  report: EngineVersionReport?,
  onRestore: () -> Unit,
  onDismissRestore: () -> Unit,
  onDelete: () -> Unit,
  onDismissDelete: () -> Unit,
) {
  restoring?.let {
    BackupRestoreDialog(it, report, onRestore, onDismissRestore)
  }
  deleting?.let {
    BackupDeleteDialog(it, report, onDelete, onDismissDelete)
  }
}
