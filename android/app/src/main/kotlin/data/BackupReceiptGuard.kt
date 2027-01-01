package app.oopbot.data

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.sync.Mutex

/** Pending cancelled terminals, one per kind; a stale one never crosses operations. */
internal class PendingTerminals {
  private val byKind = mutableMapOf<BackupReceiptKind, BackupReceiptTerminal>()

  fun set(kind: BackupReceiptKind, terminal: BackupReceiptTerminal) {
    byKind[kind] = terminal
  }

  fun consume(kind: BackupReceiptKind): BackupReceiptTerminal? = byKind.remove(kind)

  fun clear(kind: BackupReceiptKind) {
    byKind.remove(kind)
  }
}

/** A landed value plus a secondary failure that must be named, not overwrite it. */
internal data class GuardedResult<T>(val value: T, val failure: Throwable?)

/** Close throw after success keeps the value; close throw after failure is suppressed. */
@Suppress("TooGenericExceptionCaught") // Secondary throw must not replace the landing.
internal suspend fun <T> closeKeepingResult(
  closeable: AutoCloseable,
  block: suspend () -> T,
): GuardedResult<T> {
  val value = try {
    block()
  } catch (failure: Throwable) {
    try {
      closeable.close()
    } catch (closeFailure: Throwable) {
      failure.addSuppressed(closeFailure)
    }
    throw failure
  }
  return try {
    closeable.close()
    GuardedResult(value, null)
  } catch (failure: Throwable) {
    GuardedResult(value, failure)
  }
}

/**
 * Stop, restore, restart shown chats. Restart is attempted even when stop/restore throws;
 * its throw never replaces the primary outcome or landing, it rides back to be coded.
 */
@Suppress("TooGenericExceptionCaught") // Restart throw must not replace the landing.
internal suspend fun <T> restoreWithRestart(
  stopAll: suspend () -> Unit,
  restore: suspend () -> T,
  restart: () -> Unit,
): GuardedResult<T> {
  val value = try {
    stopAll()
    restore()
  } catch (failure: Throwable) {
    try {
      restart()
    } catch (restartFailure: Throwable) {
      failure.addSuppressed(restartFailure)
    }
    throw failure
  }
  return try {
    restart()
    GuardedResult(value, null)
  } catch (failure: Throwable) {
    GuardedResult(value, failure)
  }
}

/** Progress is cosmetic; its throw must never overwrite the landing. */
internal fun swallowProgressThrow(update: () -> Unit) {
  runCatching(update)
}

/** Naming the refresh error is total: a throwing setter is retried, never replaces the outcome. */
@Suppress("TooGenericExceptionCaught") // Naming must not lose the failure it names.
internal fun <T> setErrorTotal(setError: (T) -> Unit, error: T) {
  try {
    setError(error)
  } catch (_: Throwable) {
    runCatching { setError(error) }
  }
}

/** Lock-wait cancellation names the generic failure; no stale error survives it (D-R3). */
internal suspend fun <T> withRefreshLock(lock: Mutex, nameCancelled: (String) -> Unit, block: suspend () -> T): T {
  try {
    lock.lock()
  } catch (cancelled: CancellationException) {
    setErrorTotal(nameCancelled, "refresh failed")
    throw RefreshCancelledException("refresh failed").apply { initCause(cancelled) }
  }
  try {
    return block()
  } finally {
    lock.unlock()
  }
}

/** Refresh error by producer part, so one producer's success clears only its own part. */
internal data class RefreshErrorParts(val auth: String?, val engines: String?, val generic: String?) {
  val joined: String?
    get() = listOfNotNull(auth, engines, generic).distinct().joinToString("; ").ifEmpty { null }
}

/** Present-but-invalid text drops named; absent stays clean. */
internal fun invalidTextField(
  value: String?,
  validate: (String?) -> String?,
  field: BackupReceiptField,
): Set<BackupReceiptField> = if (value != null && validate(value) == null) setOf(field) else emptySet()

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
  // A negative stamp reads unknown, never a pre-epoch time.
  finishedAt = receipt.finishedAt.coerceAtLeast(0),
  degradedFields = emptySet(),
  migrationCount = null,
  corruptConfigCount = null,
  nonJsonConfigCount = null,
  skippedLinksCount = null,
)
