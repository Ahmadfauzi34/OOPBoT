package app.oopbot.data

import app.oopbot.host.EngineVersionReport
import app.oopbot.host.EngineVersionState

/**
 * The recorder boundary (formal #77): every terminal receipt is cleaned here, whatever builder or
 * future wiring produced it, so the session snapshot never claims more than the durable store
 * writes and reads back — codes deduped and capped, skip count non-negative, retained paths
 * control-stripped/trimmed/capped/deduped, a negative stamp unknown (0), foreign name/version
 * not recorded. The store applies the same bounds on write and read.
 */
internal fun cleanBackupReceiptTerminal(receipt: BackupReceiptTerminal): BackupReceiptTerminal = receipt.copy(
  codes = receipt.codes.distinct().take(BackupReceiptStore.MAX_CODES),
  skipCount = receipt.skipCount?.coerceAtLeast(0),
  retainedPaths = receipt.retainedPaths.mapNotNull { BackupReceiptStore.bounded(it) }
    .distinct()
    .take(BackupReceiptStore.MAX_RETAINED_PATHS),
  backupName = validBackupName(receipt.backupName),
  engineVersion = validVersion(receipt.engineVersion),
  apkVersion = validVersion(receipt.apkVersion),
  finishedAt = receipt.finishedAt.coerceAtLeast(0),
)

/** Skew/unknown of the serving engine as receipt codes (D3); match carries none. */
internal fun skewCodes(report: EngineVersionReport): List<BackupReceiptCode> = when (report.state) {
  EngineVersionState.MATCH -> emptyList()
  EngineVersionState.UNKNOWN -> listOf(BackupReceiptCode.ENGINE_VERSION_UNKNOWN)
  EngineVersionState.SKEW_OLDER, EngineVersionState.SKEW_NEWER -> listOf(BackupReceiptCode.ENGINE_VERSION_SKEW)
}

/**
 * Coded terminal receipt for a restore or a failure; machine messages never enter the store. A
 * successful restore's best-effort codes (wire strings from the host, foreign ones degrading to
 * UNKNOWN_CODE) and retained paths ride along, and any code makes an OK restore a WARNING.
 */
internal fun receiptTerminal(
  status: BackupReceiptStatus,
  backupName: String?,
  finishedAt: Long,
  report: EngineVersionReport? = null,
  wireCodes: List<String> = emptyList(),
  skipCount: Int? = null,
  retainedPaths: List<String> = emptyList(),
): BackupReceiptTerminal {
  val codes = wireCodes.map { BackupReceiptCode.fromWire(it) } + report?.let { skewCodes(it) }.orEmpty()
  return BackupReceiptTerminal(
    status = if (status == BackupReceiptStatus.OK && codes.isNotEmpty()) BackupReceiptStatus.WARNING else status,
    codes = codes,
    boundState = null,
    skipCount = skipCount,
    retainedPaths = retainedPaths,
    backupName = validBackupName(backupName),
    engineVersion = validVersion(report?.reported),
    apkVersion = null,
    finishedAt = finishedAt,
  )
}
