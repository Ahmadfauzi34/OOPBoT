package app.oopbot.ui.settings

import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource
import app.oopbot.R
import app.oopbot.data.BackupReceiptCode
import app.oopbot.data.BackupReceiptSlot
import app.oopbot.data.BackupReceipts
import app.oopbot.host.EngineVersionReport
import app.oopbot.host.EngineVersionState
import app.oopbot.ui.theme.oopbotColors

/** Skew caption prominence (D3): match never; a pair acked in-session or by an acked receipt stays muted. */
internal fun skewProminent(
  report: EngineVersionReport,
  receipts: BackupReceipts,
  ackedSkew: EngineVersionReport?,
): Boolean {
  if (report.isMatch || ackedSkew == report) return false
  val ackedReceipt = listOf(receipts.create, receipts.restore).any { slot ->
    slot is BackupReceiptSlot.Terminal && slot.acked && slot.engineVersion == report.reported &&
      slot.codes.any {
        it == BackupReceiptCode.ENGINE_VERSION_SKEW || it == BackupReceiptCode.ENGINE_VERSION_UNKNOWN
      }
  }
  return !ackedReceipt
}

@Composable
internal fun skewCaption(report: EngineVersionReport): String = when (report.state) {
  EngineVersionState.SKEW_OLDER ->
    stringResource(R.string.backups_skew_older, report.reported.orEmpty(), report.expected)

  EngineVersionState.SKEW_NEWER ->
    stringResource(R.string.backups_skew_newer, report.reported.orEmpty(), report.expected)

  else -> stringResource(R.string.backups_skew_unknown, report.expected)
}

@Composable
internal fun restoreSkewText(report: EngineVersionReport): String = when (report.state) {
  EngineVersionState.SKEW_OLDER ->
    stringResource(R.string.backups_restore_skew_older, report.reported.orEmpty(), report.expected)

  EngineVersionState.SKEW_NEWER ->
    stringResource(R.string.backups_restore_skew_newer, report.reported.orEmpty(), report.expected)

  else -> stringResource(R.string.backups_restore_skew_unknown, report.expected)
}

/** Delete confirmation text resource per skew direction (D3); unknown never names a reported version. */
internal fun deleteSkewStringRes(state: EngineVersionState): Int = when (state) {
  EngineVersionState.SKEW_OLDER -> R.string.backups_delete_skew_older
  EngineVersionState.SKEW_NEWER -> R.string.backups_delete_skew_newer
  else -> R.string.backups_delete_skew_unknown
}

@Composable
internal fun deleteSkewText(report: EngineVersionReport): String = if (report.state == EngineVersionState.UNKNOWN) {
  stringResource(deleteSkewStringRes(report.state), report.expected)
} else {
  stringResource(deleteSkewStringRes(report.state), report.reported.orEmpty(), report.expected)
}

/** Prominent skew caption with per-pair ack (D3); match or an acked pair renders nothing. */
@Composable
internal fun BackupSkewSection(
  report: EngineVersionReport,
  receipts: BackupReceipts,
  ackedSkew: EngineVersionReport?,
  onAck: () -> Unit,
) {
  if (!skewProminent(report, receipts, ackedSkew)) return
  SettingsCaption(text = skewCaption(report), color = oopbotColors.destructive)
  SettingsSection(title = null) {
    SettingsRow(title = stringResource(R.string.backups_skew_ack), onClick = onAck)
  }
}
