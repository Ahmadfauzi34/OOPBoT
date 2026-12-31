package app.oopbot.data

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
    } catch (failure: Exception) {
      if (failure is CancellationException) throw failure
      failures += refreshFailureText(failure)
    }
    try {
      engines()
    } catch (failure: Exception) {
      if (failure is CancellationException) throw failure
      failures += refreshFailureText(failure)
    }
  } catch (cancelled: CancellationException) {
    val error = (failures + "refresh failed").distinct().joinToString("; ")
    if (failures.isNotEmpty()) setError(error)
    throw RefreshCancelledException(error).apply { initCause(cancelled) }
  }
  val error = failures.distinct().joinToString("; ").ifEmpty { null }
  setError(error)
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
    swallowedRefreshFailure(accounts())?.let { failures += it }
    try {
      sessions()
    } catch (failure: Exception) {
      if (failure is CancellationException) throw failure
      failures += refreshFailureText(failure)
    }
  } catch (cancelled: CancellationException) {
    failures += (cancelled as? RefreshCancelledException)?.collected ?: "refresh failed"
    onCancelled(failures.distinct().joinToString("; "))
    throw cancelled
  }
  return failures.distinct().joinToString("; ").ifEmpty { null }
}

/**
 * One backup operation under its receipt: running marker first, terminal always recorded.
 * A refused marker runs no work and records ERROR; cancellation, rejection, any [Exception],
 * and any other [Throwable] record a terminal before the outcome or rethrow. [pendingTerminal]
 * consumes a terminal built before a refresh cancellation, when one is waiting.
 */
@Suppress("TooGenericExceptionCaught") // Terminal receipt must land on any failure.
internal suspend fun runBackupReceiptOperation(
  recorder: BackupReceiptRecorder,
  kind: BackupReceiptKind,
  backupName: String?,
  pendingTerminal: () -> BackupReceiptTerminal?,
  work: suspend () -> Pair<BackupOutcome, BackupReceiptTerminal>,
): BackupOutcome = try {
  if (!withContext(Dispatchers.IO) { recorder.markRunning(kind, backupName) }) {
    recordFailure(recorder, kind, backupName, null, pendingTerminal)
    BackupOutcome.Failed(null)
  } else {
    val (outcome, terminal) = work()
    withContext(Dispatchers.IO) { recorder.writeTerminal(kind, terminal) }
    outcome
  }
} catch (failure: CancellationException) {
  recordFailure(recorder, kind, backupName, null, pendingTerminal)
  throw failure
} catch (rejected: HostRejected) {
  recordFailure(recorder, kind, backupName, rejected, pendingTerminal)
  BackupOutcome.Failed(rejected.error)
} catch (failure: Exception) {
  recordFailure(recorder, kind, backupName, null, pendingTerminal)
  BackupOutcome.Failed(failure.message)
} catch (failure: Throwable) {
  recordFailure(recorder, kind, backupName, null, pendingTerminal)
  throw failure
}

private suspend fun recordFailure(
  recorder: BackupReceiptRecorder,
  kind: BackupReceiptKind,
  backupName: String?,
  rejected: HostRejected?,
  pendingTerminal: () -> BackupReceiptTerminal?,
) {
  val pending = pendingTerminal()
  // Terminal must land even when the caller was cancelled.
  withContext(NonCancellable + Dispatchers.IO) {
    recorder.writeTerminal(
      kind,
      pending ?: failureTerminal(backupName, System.currentTimeMillis(), rejected),
    )
  }
}
