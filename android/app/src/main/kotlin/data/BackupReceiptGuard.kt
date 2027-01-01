package app.oopbot.data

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
internal fun setErrorTotal(setError: (String?) -> Unit, error: String?) {
  try {
    setError(error)
  } catch (_: Throwable) {
    runCatching { setError(error) }
  }
}
