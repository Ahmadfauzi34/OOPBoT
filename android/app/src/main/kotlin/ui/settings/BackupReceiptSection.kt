package app.oopbot.ui.settings

import android.content.Context
import android.text.format.DateUtils
import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import app.oopbot.R
import app.oopbot.data.BackupBoundState
import app.oopbot.data.BackupReceiptCode
import app.oopbot.data.BackupReceiptField
import app.oopbot.data.BackupReceiptKind
import app.oopbot.data.BackupReceiptSlot
import app.oopbot.data.BackupReceiptStatus
import app.oopbot.data.BackupReceipts
import app.oopbot.ui.theme.oopbotColors

/** Render state of one receipt row (D2): absent hides, running/unreadable name themselves, terminal shows its status. */
internal enum class BackupReceiptRowState { HIDDEN, RUNNING, UNREADABLE, ABSENT_NOT_SAVED, OK, WARNING, ERROR, UNKNOWN }

/**
 * How one receipt slot renders: a stamped historical record, never a claim about now. Warning/error/unknown or
 * degraded receipts stay [prominent] with ack offered until acked or replaced; a name missing from the live list
 * is [nameGone] only when that list actually loaded, so an unloaded list never claims a backup is gone.
 */
internal data class BackupReceiptRow(
  val state: BackupReceiptRowState,
  val prominent: Boolean,
  val ackOffered: Boolean,
  val nameGone: Boolean,
  val writeFailed: Boolean,
) {
  companion object {
    fun of(slot: BackupReceiptSlot, writeFailed: Boolean, listedNames: Set<String>?): BackupReceiptRow {
      val name = when (slot) {
        is BackupReceiptSlot.Running -> slot.backupName
        is BackupReceiptSlot.Terminal -> slot.backupName
        else -> null
      }
      val nameGone = name != null && listedNames != null && name !in listedNames
      return when (slot) {
        BackupReceiptSlot.Absent -> BackupReceiptRow(
          state = if (writeFailed) BackupReceiptRowState.ABSENT_NOT_SAVED else BackupReceiptRowState.HIDDEN,
          prominent = writeFailed,
          ackOffered = false,
          nameGone = false,
          writeFailed = writeFailed,
        )

        BackupReceiptSlot.Unreadable -> BackupReceiptRow(
          state = BackupReceiptRowState.UNREADABLE,
          prominent = true,
          ackOffered = false,
          nameGone = false,
          writeFailed = writeFailed,
        )

        is BackupReceiptSlot.Running -> BackupReceiptRow(
          state = BackupReceiptRowState.RUNNING,
          prominent = true,
          ackOffered = false,
          nameGone = nameGone,
          writeFailed = writeFailed,
        )

        is BackupReceiptSlot.Terminal -> BackupReceiptRow(
          state = when (slot.status) {
            BackupReceiptStatus.OK -> BackupReceiptRowState.OK
            BackupReceiptStatus.WARNING -> BackupReceiptRowState.WARNING
            BackupReceiptStatus.ERROR -> BackupReceiptRowState.ERROR
            BackupReceiptStatus.UNKNOWN -> BackupReceiptRowState.UNKNOWN
          },
          prominent = slot.prominent || writeFailed,
          // Acked + write-failed stays ackable: ack retries the durable mark and clears it.
          ackOffered = slot.prominent || (writeFailed && slot.acked),
          nameGone = nameGone,
          writeFailed = writeFailed,
        )
      }
    }
  }
}

/** Note-code copy (D1/D2): fixed UI text from the code, a foreign code renders as unrecognized, never verbatim. */
internal enum class BackupReceiptCodeCaption(@StringRes val textRes: Int) {
  CREDENTIALS_SKIPPED(R.string.backups_receipt_code_credentials_skipped),
  BEST_EFFORT_FAILED(R.string.backups_receipt_code_best_effort_failed),
  STAGING_RETAINED(R.string.backups_receipt_code_staging_retained),
  ROLLBACK_INCOMPLETE(R.string.backups_receipt_code_rollback_incomplete),
  ENGINE_VERSION_SKEW(R.string.backups_receipt_code_engine_version_skew),
  ENGINE_VERSION_UNKNOWN(R.string.backups_receipt_code_engine_version_unknown),
  REFRESH_FAILED(R.string.backups_receipt_code_refresh_failed),
  BOUND_UNREADABLE(R.string.backups_receipt_code_bound_unreadable),
  RETAINED_TRUNCATED(R.string.backups_receipt_code_retained_truncated),
  CODES_TRUNCATED(R.string.backups_receipt_code_codes_truncated),
  MIGRATION_INCOMPLETE(R.string.backups_receipt_code_migration_incomplete),
  PRE_STAGING_FAILED(R.string.backups_receipt_code_pre_staging_failed),
  RESTART_FAILED(R.string.backups_receipt_code_restart_failed),
  CORRUPT_CONFIG_SKIPPED(R.string.backups_receipt_code_corrupt_config_skipped),
  UNKNOWN_CODE(R.string.backups_receipt_code_unknown),
  ;

  companion object {
    fun of(code: BackupReceiptCode): BackupReceiptCodeCaption = when (code) {
      BackupReceiptCode.CREDENTIALS_SKIPPED -> CREDENTIALS_SKIPPED
      BackupReceiptCode.BEST_EFFORT_FAILED -> BEST_EFFORT_FAILED
      BackupReceiptCode.STAGING_RETAINED -> STAGING_RETAINED
      BackupReceiptCode.ROLLBACK_INCOMPLETE -> ROLLBACK_INCOMPLETE
      BackupReceiptCode.ENGINE_VERSION_SKEW -> ENGINE_VERSION_SKEW
      BackupReceiptCode.ENGINE_VERSION_UNKNOWN -> ENGINE_VERSION_UNKNOWN
      BackupReceiptCode.REFRESH_FAILED -> REFRESH_FAILED
      BackupReceiptCode.BOUND_UNREADABLE -> BOUND_UNREADABLE
      BackupReceiptCode.RETAINED_TRUNCATED -> RETAINED_TRUNCATED
      BackupReceiptCode.CODES_TRUNCATED -> CODES_TRUNCATED
      BackupReceiptCode.MIGRATION_INCOMPLETE -> MIGRATION_INCOMPLETE
      BackupReceiptCode.PRE_STAGING_FAILED -> PRE_STAGING_FAILED
      BackupReceiptCode.RESTART_FAILED -> RESTART_FAILED
      BackupReceiptCode.CORRUPT_CONFIG_SKIPPED -> CORRUPT_CONFIG_SKIPPED
      BackupReceiptCode.UNKNOWN_CODE -> UNKNOWN_CODE
    }
  }
}

/**
 * The last create/restore receipts (D2), stamped history under the outcome area. [listedNames] is the live backup
 * list's names, or null while it has not loaded; the live list wins for what exists now.
 */
@Composable
internal fun BackupReceiptSection(
  receipts: BackupReceipts,
  listedNames: Set<String>?,
  onAck: (BackupReceiptKind) -> Unit,
) {
  val rows = BackupReceiptKind.entries.map { kind ->
    kind to BackupReceiptRow.of(receipts.slot(kind), kind in receipts.writeFailed, listedNames)
  }.filter { (_, row) -> row.state != BackupReceiptRowState.HIDDEN }
  if (rows.isEmpty()) return
  SettingsSection(title = stringResource(R.string.backups_receipts)) {
    rows.forEachIndexed { index, (kind, row) ->
      if (index > 0) SettingsDivider()
      ReceiptRow(kind, receipts.slot(kind), row, onAck = { onAck(kind) })
    }
  }
}

@Composable
private fun ReceiptRow(kind: BackupReceiptKind, slot: BackupReceiptSlot, row: BackupReceiptRow, onAck: () -> Unit) {
  val colors = oopbotColors
  val titleColor: Color = when {
    !row.prominent -> colors.foreground
    row.state == BackupReceiptRowState.ERROR || row.state == BackupReceiptRowState.UNREADABLE -> colors.destructive
    else -> colors.dotWarning
  }
  SettingsRow(
    title = stringResource(
      if (kind == BackupReceiptKind.CREATE) R.string.backups_receipt_create else R.string.backups_receipt_restore,
    ),
    subtitle = receiptSubtitle(slot, row),
    titleColor = titleColor,
    onClick = if (row.ackOffered) onAck else null,
  ) {
    if (row.ackOffered) SettingsValue(stringResource(R.string.backups_receipt_ack))
  }
}

@Composable
private fun receiptSubtitle(slot: BackupReceiptSlot, row: BackupReceiptRow): String {
  val context = LocalContext.current
  val lines = mutableListOf<String>()
  when (slot) {
    BackupReceiptSlot.Absent -> Unit

    BackupReceiptSlot.Unreadable -> lines += stringResource(R.string.backups_receipt_unreadable)

    is BackupReceiptSlot.Running -> {
      lines += if (receiptStampKnown(slot.startedAt)) {
        stringResource(R.string.backups_receipt_running, receiptTime(context, slot.startedAt))
      } else {
        stringResource(R.string.backups_receipt_running_unknown_time)
      }
      slot.backupName?.let { lines += receiptName(it, row.nameGone) }
      if (slot.degradedFields.isNotEmpty()) lines += stringResource(R.string.backups_receipt_degraded)
    }

    is BackupReceiptSlot.Terminal -> {
      val stampKnown = receiptStampKnown(slot.finishedAt) &&
        BackupReceiptField.FINISHED_AT !in slot.degradedFields
      lines += if (stampKnown) {
        stringResource(terminalTextRes(slot.status), receiptTime(context, slot.finishedAt))
      } else {
        stringResource(terminalUnknownTimeTextRes(slot.status))
      }
      slot.backupName?.let { lines += receiptName(it, row.nameGone) }
      slot.boundState?.let { lines += stringResource(boundTextRes(it)) }
      slot.codes.forEach { lines += stringResource(BackupReceiptCodeCaption.of(it).textRes) }
      slot.retainedPaths.forEach { lines += stringResource(R.string.backups_receipt_retained, it) }
      slot.skipCount?.let { lines += stringResource(R.string.backups_receipt_skipped, it) }
      slot.migrationCount?.let { lines += stringResource(R.string.backups_receipt_migration, it) }
      lines += countLines(slot)
      slot.engineVersion?.let { lines += stringResource(R.string.settings_oopbot_version, it) }
      if (slot.degradedFields.isNotEmpty()) lines += stringResource(R.string.backups_receipt_degraded)
    }
  }
  if (row.writeFailed) lines += stringResource(R.string.backups_receipt_not_saved)
  return lines.joinToString("\n")
}

@Composable
private fun countLines(slot: BackupReceiptSlot.Terminal): List<String> = listOfNotNull(
  slot.corruptConfigCount?.let { stringResource(R.string.backups_receipt_corrupt_config, it) },
  slot.nonJsonConfigCount?.let { stringResource(R.string.backups_receipt_non_json_config, it) },
  slot.skippedLinksCount?.let { stringResource(R.string.backups_receipt_skipped_links, it) },
)

@Composable
private fun receiptName(name: String, gone: Boolean): String =
  if (gone) stringResource(R.string.backups_receipt_name_gone, name) else name

@StringRes
private fun boundTextRes(bound: BackupBoundState): Int = when (bound) {
  BackupBoundState.KNOWN -> R.string.backups_bound_known
  BackupBoundState.UNKNOWN_LEGACY -> R.string.backups_bound_unknown_legacy
  BackupBoundState.UNREADABLE -> R.string.backups_bound_unreadable
}

private fun receiptTime(context: Context, millis: Long): String = DateUtils.formatDateTime(
  context,
  millis,
  DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_SHOW_TIME or DateUtils.FORMAT_SHOW_YEAR or
    DateUtils.FORMAT_ABBREV_MONTH,
)

/** A missing/degraded stamp is unknown time, never the epoch date (audit #218 L1). */
internal fun receiptStampKnown(millis: Long): Boolean = millis > 0

@StringRes
private fun terminalTextRes(status: BackupReceiptStatus): Int = when (status) {
  BackupReceiptStatus.OK -> R.string.backups_receipt_ok
  BackupReceiptStatus.WARNING -> R.string.backups_receipt_warning
  BackupReceiptStatus.ERROR -> R.string.backups_receipt_error
  BackupReceiptStatus.UNKNOWN -> R.string.backups_receipt_unknown
}

@StringRes
private fun terminalUnknownTimeTextRes(status: BackupReceiptStatus): Int = when (status) {
  BackupReceiptStatus.OK -> R.string.backups_receipt_ok_unknown_time
  BackupReceiptStatus.WARNING -> R.string.backups_receipt_warning_unknown_time
  BackupReceiptStatus.ERROR -> R.string.backups_receipt_error_unknown_time
  BackupReceiptStatus.UNKNOWN -> R.string.backups_receipt_unknown_unknown_time
}
