package app.oopbot.data

import app.oopbot.host.BackupRestoreOutcome
import app.oopbot.host.EngineVersionReport
import app.oopbot.host.HostRejected
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext

/**
 * Accounts refresh producers, failures collected in order. Cancellation keeps the collected
 * failures in the thrown [RefreshCancelledException]; the shared error state is set only from
 * failures actually collected, so an empty-collected cancellation leaves it untouched.
 */
@Suppress("TooGenericExceptionCaught") // Any producer failure is coded; cancellation rethrows.
internal suspend fun collectAccountRefreshFailures(
  auth: suspend () -> Unit,
  engines: suspend () -> Unit,
  setError: (String?) -> Unit,
): String? {
  val failures = mutableListOf<String>()
  try {
    try {
      auth()
    } catch (failure: Throwable) {
      if (failure is CancellationException) throw failure
      failures += refreshFailureText(failure)
    }
    try {
      engines()
    } catch (failure: Throwable) {
      if (failure is CancellationException) throw failure
      failures += refreshFailureText(failure)
    }
  } catch (cancelled: CancellationException) {
    val error = (failures + "refresh failed").distinct().joinToString("; ")
    // A throwing callback must not replace the cancellation.
    if (failures.isNotEmpty()) runCatching { setError(error) }
    throw RefreshCancelledException(error).apply { initCause(cancelled) }
  }
  val error = failures.distinct().joinToString("; ").ifEmpty { null }
  runCatching { setError(error) }
  return error
}

/**
 * Restore refresh producers, failures joined. On cancellation [onCancelled] receives the joined
 * failure (collected failures kept, generic when none) before it rethrows, so the caller can
 * build the coded terminal the run records instead of an uncoded ERROR.
 */
@Suppress("TooGenericExceptionCaught") // Any refresh failure is coded; cancellation rethrows.
internal suspend fun collectRestoreRefreshFailures(
  accounts: suspend () -> String?,
  sessions: suspend () -> Unit,
  onCancelled: (String) -> Unit,
): String? {
  val failures = mutableListOf<String>()
  try {
    try {
      swallowedRefreshFailure(accounts())?.let { failures += it }
    } catch (failure: Throwable) {
      if (failure is CancellationException) throw failure
      failures += refreshFailureText(failure)
    }
    try {
      sessions()
    } catch (failure: Throwable) {
      if (failure is CancellationException) throw failure
      failures += refreshFailureText(failure)
    }
  } catch (cancelled: CancellationException) {
    failures += (cancelled as? RefreshCancelledException)?.collected ?: "refresh failed"
    // A throwing callback must not replace the cancellation.
    runCatching { onCancelled(failures.distinct().joinToString("; ")) }
    throw cancelled
  }
  return failures.distinct().joinToString("; ").ifEmpty { null }
}

/**
 * One backup operation under its receipt: running marker first, terminal always recorded.
 * A refused marker runs no work and records ERROR; cancellation, rejection, any [Exception],
 * and any other [Throwable] record a terminal before the outcome or rethrow. [pendingTerminal]
 * consumes a terminal built before a refresh cancellation, when one is waiting. A throw from
 * the success-path terminal write names writeFailed and keeps the work outcome.
 */
@Suppress("TooGenericExceptionCaught") // Terminal receipt must land on any failure.
internal suspend fun runBackupReceiptOperation(
  recorder: BackupReceiptRecorder,
  kind: BackupReceiptKind,
  backupName: String?,
  pendingTerminal: () -> BackupReceiptTerminal?,
  writeTerminal: suspend (BackupReceiptTerminal) -> Unit = { terminal ->
    withContext(Dispatchers.IO) { recorder.writeTerminal(kind, terminal) }
  },
  work: suspend () -> Pair<BackupOutcome, BackupReceiptTerminal>,
): BackupOutcome {
  val pair = try {
    if (!withContext(Dispatchers.IO) { recorder.markRunning(kind, backupName) }) {
      recordFailure(recorder, kind, backupName, null, pendingTerminal)
      return BackupOutcome.Failed(null)
    }
    work()
  } catch (failure: CancellationException) {
    recordFailure(recorder, kind, backupName, null, pendingTerminal)
    throw failure
  } catch (rejected: HostRejected) {
    recordFailure(recorder, kind, backupName, rejected, pendingTerminal)
    return BackupOutcome.Failed(rejected.error)
  } catch (failure: Exception) {
    recordFailure(recorder, kind, backupName, null, pendingTerminal)
    return BackupOutcome.Failed(failure.message)
  } catch (failure: Throwable) {
    recordFailure(recorder, kind, backupName, null, pendingTerminal)
    throw failure
  }
  try {
    writeTerminal(pair.second)
  } catch (failure: CancellationException) {
    nameWriteFailedTotal(recorder, kind)
    throw failure
  } catch (_: Throwable) {
    // The work landed; a recording throw names writeFailed, never flips the outcome.
    nameWriteFailedTotal(recorder, kind)
  }
  return pair.first
}

/** Naming writeFailed is total: a throwing name attempt is retried, never silent. */
@Suppress("TooGenericExceptionCaught") // Naming must not lose the failure it names.
internal fun nameWriteFailedTotal(
  recorder: BackupReceiptRecorder,
  kind: BackupReceiptKind,
  name: (BackupReceiptKind) -> Unit = recorder::nameWriteFailed,
) {
  try {
    name(kind)
  } catch (_: Throwable) {
    runCatching { name(kind) }
  }
}

/**
 * Pending terminal for a cancelled restore, total: the full build runs first, the coded
 * [fallback] only when it throws, and both throwing lands [minimal] with the name, wire
 * codes, skip, and retained paths kept instead of a bare coded WARNING. A build throwing
 * [CancellationException] falls to the other build like any throw.
 */
@Suppress("TooGenericExceptionCaught") // Either build throwing keeps a coded terminal.
internal fun pendingCancelledTerminal(
  fallback: () -> BackupReceiptTerminal,
  full: () -> BackupReceiptTerminal,
  minimal: BackupReceiptTerminal,
): BackupReceiptTerminal = try {
  full()
} catch (_: Throwable) {
  try {
    fallback()
  } catch (_: Throwable) {
    minimal
  }
}

/** Direct minimal cancelled terminal; construction cannot throw, fields kept. */
@Suppress("LongParameterList") // Minimal seam; callers name each field.
internal fun minimalCancelledTerminal(
  backupName: String?,
  wireCodes: List<String>,
  retainedPaths: List<String>,
  skipCount: Int?,
  engineVersion: String?,
  migrationCount: Int? = null,
  corruptConfigCount: Int? = null,
  nonJsonConfigCount: Int? = null,
  skippedLinksCount: Int? = null,
  degradedFields: Set<BackupReceiptField> = emptySet(),
): BackupReceiptTerminal {
  val retained = retainedPaths.mapNotNull { boundedReceiptPath(it) }.distinct()
  // A retained tail or invalid entry dropped here is named, never silent.
  val retainedDropped = retained.size != retainedPaths.size ||
    retained.size > BackupReceiptStore.MAX_RETAINED_PATHS
  val codes = wireCodes.map { BackupReceiptCode.fromWire(it) } +
    BackupReceiptCode.REFRESH_FAILED +
    if (retainedDropped) listOf(BackupReceiptCode.RETAINED_TRUNCATED) else emptyList()
  return minimalTerminal(
    BackupReceiptStatus.WARNING,
    codes.distinct().take(BackupReceiptStore.MAX_CODES),
    backupName = validBackupName(backupName),
    retainedPaths = retained.take(BackupReceiptStore.MAX_RETAINED_PATHS),
    skipCount = skipCount?.coerceAtLeast(0),
    engineVersion = validVersion(engineVersion),
    degradedFields = degradedFields +
      if (retainedDropped) setOf(BackupReceiptField.RETAINED_PATHS) else emptySet(),
    migrationCount = migrationCount?.coerceAtLeast(0),
    corruptConfigCount = corruptConfigCount?.coerceAtLeast(0),
    nonJsonConfigCount = nonJsonConfigCount?.coerceAtLeast(0),
    skippedLinksCount = skippedLinksCount?.coerceAtLeast(0),
  )
}

// Last-resort terminal when every build threw; direct construction cannot throw.
@Suppress("LongParameterList") // Minimal seam; callers name each field.
internal fun minimalTerminal(
  status: BackupReceiptStatus,
  codes: List<BackupReceiptCode> = emptyList(),
  backupName: String? = null,
  retainedPaths: List<String> = emptyList(),
  skipCount: Int? = null,
  engineVersion: String? = null,
  degradedFields: Set<BackupReceiptField> = emptySet(),
  migrationCount: Int? = null,
  corruptConfigCount: Int? = null,
  nonJsonConfigCount: Int? = null,
  skippedLinksCount: Int? = null,
): BackupReceiptTerminal = BackupReceiptTerminal(
  status = status,
  codes = codes,
  boundState = null,
  skipCount = skipCount,
  retainedPaths = retainedPaths,
  backupName = backupName,
  engineVersion = engineVersion,
  apkVersion = null,
  finishedAt = System.currentTimeMillis(),
  degradedFields = degradedFields,
  migrationCount = migrationCount,
  corruptConfigCount = corruptConfigCount,
  nonJsonConfigCount = nonJsonConfigCount,
  skippedLinksCount = skippedLinksCount,
)

@Suppress("TooGenericExceptionCaught") // Recording itself must still land a terminal.
internal suspend fun recordFailure(
  recorder: BackupReceiptRecorder,
  kind: BackupReceiptKind,
  backupName: String?,
  rejected: HostRejected?,
  pendingTerminal: () -> BackupReceiptTerminal?,
  buildFailure: (String?, Long, HostRejected?) -> BackupReceiptTerminal = ::failureTerminal,
  writeTerminal: suspend (BackupReceiptTerminal) -> Unit = { terminal ->
    // Terminal must land even when the caller was cancelled.
    withContext(NonCancellable + Dispatchers.IO) { recorder.writeTerminal(kind, terminal) }
  },
  nameWriteFailed: (BackupReceiptKind) -> Unit = recorder::nameWriteFailed,
) {
  val terminal = try {
    pendingTerminal() ?: buildFailure(backupName, System.currentTimeMillis(), rejected)
  } catch (_: Throwable) {
    // Retry keeps the rejected data; both throwing lands it degraded by name.
    try {
      buildFailure(backupName, System.currentTimeMillis(), rejected)
    } catch (_: Throwable) {
      val outcome = rejected?.data?.let { data ->
        runCatching { BackupRestoreOutcome.from(data) }.getOrNull()
      }
      minimalTerminal(
        BackupReceiptStatus.ERROR,
        outcome?.receiptCodes.orEmpty().map { BackupReceiptCode.fromWire(it) }
          .distinct().take(BackupReceiptStore.MAX_CODES),
        backupName = validBackupName(backupName),
        retainedPaths = outcome?.retainedPaths.orEmpty().mapNotNull { boundedReceiptPath(it) }
          .distinct().take(BackupReceiptStore.MAX_RETAINED_PATHS),
        skipCount = outcome?.credentialsSkipped?.coerceAtLeast(0),
        degradedFields = setOf(BackupReceiptField.CODES) +
          wireDegradedFields(outcome?.degradedFields.orEmpty()),
        migrationCount = outcome?.migrationCount?.coerceAtLeast(0),
        corruptConfigCount = outcome?.corruptConfigSkipped?.coerceAtLeast(0),
        nonJsonConfigCount = outcome?.nonJsonConfigSkipped?.coerceAtLeast(0),
        skippedLinksCount = outcome?.skippedLinks?.coerceAtLeast(0),
      )
    }
  }
  try {
    writeTerminal(terminal)
  } catch (_: Throwable) {
    // Running marker stays, named writeFailed; naming itself is total.
    nameWriteFailedTotal(recorder, kind, nameWriteFailed)
  }
}

/** ERROR snapshot when cleaning itself threw: nothing uncleaned rides through. */
internal fun cleaningFailedTerminal(receipt: BackupReceiptTerminal): BackupReceiptTerminal = receipt.copy(
  status = BackupReceiptStatus.ERROR,
  codes = emptyList(),
  boundState = null,
  skipCount = null,
  retainedPaths = emptyList(),
  backupName = null,
  engineVersion = null,
  apkVersion = null,
  degradedFields = emptySet(),
  migrationCount = null,
  corruptConfigCount = null,
  nonJsonConfigCount = null,
  skippedLinksCount = null,
)

/** Pending terminal for a cancelled restore refresh, extra codes kept. */
internal fun cancelledRestoreTerminal(
  name: String,
  report: EngineVersionReport,
  outcome: BackupRestoreOutcome,
  failure: String,
  extra: List<BackupReceiptCode>,
): BackupReceiptTerminal = pendingCancelledTerminal(
  fallback = {
    receiptTerminal(
      BackupReceiptStatus.WARNING,
      name,
      System.currentTimeMillis(),
      report,
      wireCodes = outcome.receiptCodes,
      extraCodes = extra + BackupReceiptCode.REFRESH_FAILED,
      skipCount = outcome.credentialsSkipped,
      retainedPaths = outcome.retainedPaths,
      migrationCount = outcome.migrationCount,
      corruptConfigCount = outcome.corruptConfigSkipped,
      nonJsonConfigCount = outcome.nonJsonConfigSkipped,
      skippedLinksCount = outcome.skippedLinks,
      degradedFields = wireDegradedFields(outcome.degradedFields),
    )
  },
  full = {
    restoreOutcomeTerminal(
      name,
      System.currentTimeMillis(),
      report,
      outcome,
      failure,
      extraCodes = extra,
    ).second
  },
  minimal = minimalCancelledTerminal(
    name,
    outcome.receiptCodes + extra.map { it.wire },
    outcome.retainedPaths,
    outcome.credentialsSkipped,
    report.reported,
    migrationCount = outcome.migrationCount,
    corruptConfigCount = outcome.corruptConfigSkipped,
    nonJsonConfigCount = outcome.nonJsonConfigSkipped,
    skippedLinksCount = outcome.skippedLinks,
    degradedFields = wireDegradedFields(outcome.degradedFields),
  ),
)
