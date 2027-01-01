package app.oopbot.data

import app.oopbot.host.BackupCredentialsBoundState
import app.oopbot.host.BackupInfo
import app.oopbot.host.BackupRestoreOutcome
import app.oopbot.host.EngineVersionReport
import app.oopbot.host.EngineVersionState
import app.oopbot.host.HostRejected
import org.json.JSONArray
import org.json.JSONObject

/**
 * The recorder boundary (formal #77): every terminal receipt is cleaned here, whatever builder or
 * future wiring produced it, so the session snapshot never claims more than the durable store
 * writes and reads back — codes deduped and capped, skip count non-negative, retained paths
 * control-stripped/trimmed/capped/deduped, a negative stamp unknown (0), foreign name/version
 * not recorded. The store applies the same bounds on write and read.
 */
internal fun cleanBackupReceiptTerminal(receipt: BackupReceiptTerminal): BackupReceiptTerminal {
  val bounded = receipt.retainedPaths.mapNotNull { boundedReceiptPath(it) }
  val retained = bounded.distinct()
  // A retained tail cut here is named, not silent.
  var codes = receipt.codes.distinct() +
    if (retained.size > BackupReceiptStore.MAX_RETAINED_PATHS) {
      listOf(BackupReceiptCode.RETAINED_TRUNCATED)
    } else {
      emptyList()
    }
  codes = codes.distinct()
  // Dropped retained entries degrade by name, not only a cut tail.
  val retainedDropped = bounded.size != receipt.retainedPaths.size || retained.size != bounded.size
  val repaired = cleanRepairs(receipt)
  return receipt.copy(
    // Any code left by cleaning makes an OK receipt a prominent WARNING.
    status = if (receipt.status == BackupReceiptStatus.OK && codes.isNotEmpty()) {
      BackupReceiptStatus.WARNING
    } else {
      receipt.status
    },
    codes = codes.take(BackupReceiptStore.MAX_CODES),
    // Bound marker only on a genuinely unreadable, coded bound; injected markers drop.
    degradedFields = (
      if (
        receipt.boundState == BackupBoundState.UNREADABLE &&
        BackupReceiptCode.BOUND_UNREADABLE in receipt.codes
      ) {
        receipt.degradedFields
      } else {
        // Injected marker drops named as a degraded-fields repair.
        receipt.degradedFields - BackupReceiptField.BOUND_STATE +
          if (BackupReceiptField.BOUND_STATE in receipt.degradedFields) {
            setOf(BackupReceiptField.DEGRADED_FIELDS)
          } else {
            emptySet()
          }
      }
      ) + repaired + if (retainedDropped) setOf(BackupReceiptField.RETAINED_PATHS) else emptySet(),
    skipCount = receipt.skipCount?.coerceAtLeast(0),
    migrationCount = receipt.migrationCount?.coerceAtLeast(0),
    corruptConfigCount = receipt.corruptConfigCount?.coerceAtLeast(0),
    nonJsonConfigCount = receipt.nonJsonConfigCount?.coerceAtLeast(0),
    skippedLinksCount = receipt.skippedLinksCount?.coerceAtLeast(0),
    retainedPaths = retained.take(BackupReceiptStore.MAX_RETAINED_PATHS),
    backupName = validBackupName(receipt.backupName),
    engineVersion = validVersion(receipt.engineVersion),
    apkVersion = validVersion(receipt.apkVersion),
    finishedAt = receipt.finishedAt.coerceAtLeast(0),
  )
}

/**
 * Coded terminal receipt for a created backup; skew/unknown of the serving engine (D3) is a
 * warning code, and an unreadable credentials bound (including a degraded foreign wire value,
 * which the host seam already reads as UNREADABLE) is a WARNING coded bound_unreadable, prominent
 * until acked, instead of an OK receipt (formal #90 candidates); known, unknown-legacy, and
 * absent-legacy bounds keep their current status. The skipped-credential count rides along
 * without a code (exclusion is by design; a warning on every create would train ignoring it),
 * retained/APK-version stay empty/null (stated bound), and an engine that did not report the
 * bound records bound null, never known or a legacy manifest's unknown.
 */
@Suppress("LongParameterList") // Builder seam; callers name each field.
internal fun BackupInfo.receiptTerminal(
  finishedAt: Long,
  report: EngineVersionReport,
  skipCount: Int? = null,
  wireCodes: List<String> = emptyList(),
  migrationCount: Int? = null,
  extraCodes: List<BackupReceiptCode> = emptyList(),
  corruptConfigCount: Int? = null,
  nonJsonConfigCount: Int? = null,
  skippedLinksCount: Int? = null,
  degradedFields: Set<BackupReceiptField> = emptySet(),
): BackupReceiptTerminal {
  val codes = wireCodes.map { BackupReceiptCode.fromWire(it) } + extraCodes + skewCodes(report) +
    if (credentialsBoundState == BackupCredentialsBoundState.UNREADABLE) {
      listOf(BackupReceiptCode.BOUND_UNREADABLE)
    } else {
      emptyList()
    }
  return BackupReceiptTerminal(
    status = if (codes.isEmpty()) BackupReceiptStatus.OK else BackupReceiptStatus.WARNING,
    codes = codes.distinct().take(BackupReceiptStore.MAX_CODES),
    boundState = when (credentialsBoundState) {
      BackupCredentialsBoundState.KNOWN -> BackupBoundState.KNOWN
      BackupCredentialsBoundState.UNKNOWN_LEGACY -> BackupBoundState.UNKNOWN_LEGACY
      BackupCredentialsBoundState.UNREADABLE -> BackupBoundState.UNREADABLE
      BackupCredentialsBoundState.ABSENT_LEGACY -> null
    },
    skipCount = skipCount,
    retainedPaths = emptyList(),
    backupName = validBackupName(name),
    engineVersion = validVersion(report.reported),
    apkVersion = null,
    finishedAt = finishedAt,
    degradedFields = degradedFields +
      invalidTextField(name, ::validBackupName, BackupReceiptField.BACKUP_NAME) +
      invalidTextField(report.reported, ::validVersion, BackupReceiptField.ENGINE_VERSION) +
      if (credentialsBoundDegraded) setOf(BackupReceiptField.BOUND_STATE) else emptySet(),
    migrationCount = migrationCount,
    corruptConfigCount = corruptConfigCount,
    nonJsonConfigCount = nonJsonConfigCount,
    skippedLinksCount = skippedLinksCount,
  )
}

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
@Suppress("LongParameterList") // Builder seam; callers name each field.
internal fun receiptTerminal(
  status: BackupReceiptStatus,
  backupName: String?,
  finishedAt: Long,
  report: EngineVersionReport? = null,
  wireCodes: List<String> = emptyList(),
  extraCodes: List<BackupReceiptCode> = emptyList(),
  skipCount: Int? = null,
  retainedPaths: List<String> = emptyList(),
  migrationCount: Int? = null,
  corruptConfigCount: Int? = null,
  nonJsonConfigCount: Int? = null,
  skippedLinksCount: Int? = null,
  degradedFields: Set<BackupReceiptField> = emptySet(),
): BackupReceiptTerminal {
  val codes = wireCodes.map { BackupReceiptCode.fromWire(it) } + extraCodes +
    report?.let { skewCodes(it) }.orEmpty()
  return BackupReceiptTerminal(
    status = if (status == BackupReceiptStatus.OK && codes.isNotEmpty()) BackupReceiptStatus.WARNING else status,
    // Distinct first: foreign copies must not push extra/skew codes past the cap.
    codes = codes.distinct().take(BackupReceiptStore.MAX_CODES),
    boundState = null,
    skipCount = skipCount,
    retainedPaths = retainedPaths,
    backupName = validBackupName(backupName),
    engineVersion = validVersion(report?.reported),
    apkVersion = null,
    finishedAt = finishedAt,
    degradedFields = degradedFields +
      invalidTextField(backupName, ::validBackupName, BackupReceiptField.BACKUP_NAME) +
      invalidTextField(report?.reported, ::validVersion, BackupReceiptField.ENGINE_VERSION),
    migrationCount = migrationCount,
    corruptConfigCount = corruptConfigCount,
    nonJsonConfigCount = nonJsonConfigCount,
    skippedLinksCount = skippedLinksCount,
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
  val valid = paths.filterNotNull()
  // A stored tail cut or collapsed here degrades by name, not silently.
  if (valid.size != valid.distinct().size || valid.distinct().size > BackupReceiptStore.MAX_RETAINED_PATHS) {
    degraded += BackupReceiptField.RETAINED_PATHS
  }
  return valid.distinct().take(BackupReceiptStore.MAX_RETAINED_PATHS)
}

/**
 * Restore terminal after landing: a landed warning (preserve put-back or cleanup failed after
 * landing) or a refresh failure keeps the restore's own codes/skip/retained as a WARNING receipt
 * (the restore landed; a refresh failure also adds [BackupReceiptCode.REFRESH_FAILED]), outcome
 * Failed with the machine message, which never enters the receipt; both together name both
 * messages. A clean landing and refresh is the plain OK/warning-by-code receipt, outcome Restored.
 */
internal fun restoreOutcomeTerminal(
  name: String,
  finishedAt: Long,
  report: EngineVersionReport,
  outcome: BackupRestoreOutcome,
  refreshFailure: String?,
  extraCodes: List<BackupReceiptCode> = emptyList(),
): Pair<BackupOutcome, BackupReceiptTerminal> {
  // Landed codes alone still mean Failed: the warning text can degrade away at the wire seam.
  val landed = outcome.landedWarning ?: outcome.receiptCodes
    .takeIf { codes ->
      codes.any {
        it == BackupReceiptCode.ROLLBACK_INCOMPLETE.wire ||
          it == BackupReceiptCode.STAGING_RETAINED.wire
      }
    }
    ?.let { "Restore landed but cleanup failed" }
  val failure = listOfNotNull(landed, refreshFailure).joinToString("; ").ifEmpty { null }
  val terminal = receiptTerminal(
    if (failure == null) BackupReceiptStatus.OK else BackupReceiptStatus.WARNING,
    name,
    finishedAt,
    report,
    wireCodes = outcome.receiptCodes,
    extraCodes = extraCodes +
      if (refreshFailure == null) emptyList() else listOf(BackupReceiptCode.REFRESH_FAILED),
    skipCount = outcome.credentialsSkipped,
    retainedPaths = outcome.retainedPaths,
    migrationCount = outcome.migrationCount,
    corruptConfigCount = outcome.corruptConfigSkipped,
    nonJsonConfigCount = outcome.nonJsonConfigSkipped,
    skippedLinksCount = outcome.skippedLinks,
    degradedFields = wireDegradedFields(outcome.degradedFields),
  )
  return if (failure == null) {
    BackupOutcome.Restored to terminal
  } else {
    BackupOutcome.Failed(failure) to terminal
  }
}

/**
 * A refresh failure the accounts repository swallowed into `refreshError` (read after `refresh()`)
 * as the refresh-failure message, coded exactly like a throwing producer; null stays clean and a
 * blank message still names the failure instead of reading as success.
 */
internal fun swallowedRefreshFailure(refreshError: String?): String? = refreshError?.ifBlank { "refresh failed" }

// One fallback for every refresh producer; a blank message still names the failure.
internal fun refreshFailureText(failure: Throwable): String = when (failure) {
  is HostRejected -> failure.error.ifBlank { "refresh failed" }
  else -> failure.message?.ifBlank { "refresh failed" } ?: "refresh failed"
}

/**
 * Failure terminal: a host rejection's coded data (rollback/staging codes, retained paths) rides
 * into the ERROR receipt through the same outcome seam; transport failure has no host data, so
 * no code is claimed. Machine messages never enter the receipt.
 */
internal fun failureTerminal(backupName: String?, finishedAt: Long, rejected: HostRejected?): BackupReceiptTerminal {
  val outcome = rejected?.data?.let { BackupRestoreOutcome.from(it) }
  return receiptTerminal(
    BackupReceiptStatus.ERROR,
    backupName,
    finishedAt,
    wireCodes = outcome?.receiptCodes.orEmpty(),
    skipCount = outcome?.credentialsSkipped,
    retainedPaths = outcome?.retainedPaths.orEmpty(),
    migrationCount = outcome?.migrationCount,
    corruptConfigCount = outcome?.corruptConfigSkipped,
    nonJsonConfigCount = outcome?.nonJsonConfigSkipped,
    skippedLinksCount = outcome?.skippedLinks,
    degradedFields = wireDegradedFields(outcome?.degradedFields.orEmpty()),
  )
}
