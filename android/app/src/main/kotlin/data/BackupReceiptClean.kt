package app.oopbot.data

import app.oopbot.host.EngineVersionReport
import app.oopbot.host.EngineVersionState
import org.json.JSONArray
import org.json.JSONObject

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
  retainedPaths = receipt.retainedPaths.mapNotNull { boundedReceiptPath(it) }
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

/** Retained path: over-long foreign text drops whole, never a collapsing prefix. */
internal fun boundedReceiptPath(value: String?): String? =
  cleanedReceiptText(value)?.takeIf { it.length <= BackupReceiptStore.MAX_TEXT_LENGTH }

/** Single cleaned-text definition; store bounded() truncates this, retained path drops over-long. */
internal fun cleanedReceiptText(value: String?): String? =
  value?.filterNot { it.isISOControl() }?.trim()?.ifEmpty { null }

internal fun receiptPathsField(json: JSONObject, degraded: MutableSet<BackupReceiptField>): List<String> {
  val array = json.opt("retainedPaths") as? JSONArray
  if (array == null && json.has("retainedPaths") && !json.isNull("retainedPaths")) {
    degraded += BackupReceiptField.RETAINED_PATHS
  }
  val paths = array?.let { entries ->
    (0 until entries.length()).map { index ->
      val entry = entries.opt(index)
      if (entry !is String) degraded += BackupReceiptField.RETAINED_PATHS
      val path = boundedReceiptPath(entry as? String)
      if (entry is String && path == null) degraded += BackupReceiptField.RETAINED_PATHS
      path
    }
  }.orEmpty()
  return paths.filterNotNull().take(BackupReceiptStore.MAX_RETAINED_PATHS)
}
