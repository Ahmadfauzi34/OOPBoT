package app.oopbot.data

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Batch D grid: refresh producers x state (Matriks 4). */
class BackupReceiptBatchDTest {
  @Test
  fun refreshEnginesFailureNamedSuccessClearsOnlyOwn() = runBlocking {
    val state = MutableStateFlow<String?>(null)
    val slot = OwnedRefreshError(state)
    // Failure keeps stale list (caller state) and names the error.
    refreshEnginesNamed(
      engines = { throw AssertionError("engines dead") },
      onFailure = slot::enginesFailed,
      onSuccess = slot::enginesSucceeded,
    )
    assertEquals("engines dead", state.value)
    // Success clears its own error.
    refreshEnginesNamed(engines = {}, onFailure = slot::enginesFailed, onSuccess = slot::enginesSucceeded)
    assertEquals(null, state.value)
    // Another producer's error survives an engines success.
    slot.otherSet("auth dead")
    refreshEnginesNamed(engines = {}, onFailure = slot::enginesFailed, onSuccess = slot::enginesSucceeded)
    assertEquals("auth dead", state.value)
    // Blank failure names the generic; cancellation rethrows unnamed.
    refreshEnginesNamed(
      engines = { throw IllegalStateException(" ") },
      onFailure = slot::enginesFailed,
      onSuccess = slot::enginesSucceeded,
    )
    assertEquals("refresh failed", state.value)
    var rethrown = false
    try {
      refreshEnginesNamed(
        engines = { throw CancellationException("cancelled") },
        onFailure = slot::enginesFailed,
        onSuccess = slot::enginesSucceeded,
      )
    } catch (_: CancellationException) {
      rethrown = true
    }
    assertTrue(rethrown)
    assertEquals("refresh failed", state.value)
  }

  @Test
  fun emptyCancelNamesGenericAndSetErrorRetries() = runBlocking {
    val setErrors = mutableListOf<String?>()
    try {
      collectAccountRefreshFailures(
        auth = {},
        engines = { throw CancellationException("cancelled") },
        setError = { setErrors += it },
      )
    } catch (_: RefreshCancelledException) {
      // Expected.
    }
    assertEquals(listOf("refresh failed"), setErrors)
    // Throwing setter retried once; second throw keeps return and cancellation.
    var attempts = 0
    val flaky = collectAccountRefreshFailures(
      auth = { throw IllegalStateException("auth dead") },
      engines = {},
      setError = {
        attempts++
        if (attempts == 1) throw AssertionError("state dead")
      },
    )
    assertEquals("auth dead", flaky)
    assertEquals(2, attempts)
    attempts = 0
    val dead = collectAccountRefreshFailures(
      auth = { throw IllegalStateException("auth dead") },
      engines = {},
      setError = {
        attempts++
        throw AssertionError("state dead")
      },
    )
    assertEquals("auth dead", dead)
    assertEquals(2, attempts)
  }

  @Test
  fun changedIgnoresReturnedFailureReloadsCancelSkips() = runBlocking {
    var reloaded = false
    changedAfterRefresh(refresh = { "auth dead" }, reload = { reloaded = true })
    assertTrue(reloaded)
    reloaded = false
    var rethrown = false
    try {
      changedAfterRefresh(
        refresh = { throw RefreshCancelledException("refresh failed") },
        reload = { reloaded = true },
      )
    } catch (_: CancellationException) {
      rethrown = true
    }
    assertTrue(rethrown)
    assertEquals(false, reloaded)
  }
}
