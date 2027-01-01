package app.oopbot.data

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.sync.Mutex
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
    slot.fullSet(RefreshErrorParts("auth dead", null, null))
    refreshEnginesNamed(engines = {}, onFailure = slot::enginesFailed, onSuccess = slot::enginesSucceeded)
    assertEquals("auth dead", state.value)
    // Blank failure names the generic as engines part, auth part kept; cancel rethrows.
    refreshEnginesNamed(
      engines = { throw IllegalStateException(" ") },
      onFailure = slot::enginesFailed,
      onSuccess = slot::enginesSucceeded,
    )
    assertEquals("auth dead; refresh failed", state.value)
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
    assertEquals("auth dead; refresh failed", state.value)
  }

  @Test
  fun emptyCancelNamesGenericAndSetErrorRetries() = runBlocking {
    val setErrors = mutableListOf<String?>()
    try {
      collectAccountRefreshFailures(
        auth = {},
        engines = { throw CancellationException("cancelled") },
        setError = { setErrors += it.joined },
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
  fun lockWaitCancelNamesGenericEnginesPartOwned() = runBlocking {
    // Audit #245 L1 D-07: lock-wait cancellation names generic, stale error replaced.
    val state = MutableStateFlow<String?>("auth dead")
    val slot = OwnedRefreshError(state)
    slot.fullSet(RefreshErrorParts("auth dead", null, null))
    val lock = Mutex()
    lock.lock()
    val waiter = async(start = CoroutineStart.UNDISPATCHED) {
      withRefreshLock(lock, slot::genericSet) { "ran" }
    }
    waiter.cancel()
    var rethrown = false
    try {
      waiter.await()
    } catch (_: CancellationException) {
      rethrown = true
    }
    assertTrue(rethrown)
    assertEquals("refresh failed", state.value)
    // Engines lock-wait names generic as the engines part; auth part kept.
    slot.fullSet(RefreshErrorParts("auth dead", null, null))
    val enginesWaiter = async(start = CoroutineStart.UNDISPATCHED) {
      withRefreshLock(lock, slot::enginesFailed) { "ran" }
    }
    enginesWaiter.cancel()
    try {
      enginesWaiter.await()
    } catch (_: CancellationException) {
      // Expected.
    }
    assertEquals("auth dead; refresh failed", state.value)
    lock.unlock()
    // Audit #245 L1 D-13: engines failure via full refresh is engines-owned.
    collectAccountRefreshFailures(
      auth = {},
      engines = { throw IllegalStateException("engines dead") },
      setError = slot::fullSet,
    )
    assertEquals("engines dead", state.value)
    slot.enginesSucceeded()
    assertEquals(null, state.value)
    // Both producers failing: engines success leaves only the auth part.
    collectAccountRefreshFailures(
      auth = { throw IllegalStateException("auth dead") },
      engines = { throw IllegalStateException("engines dead") },
      setError = slot::fullSet,
    )
    assertEquals("auth dead; engines dead", state.value)
    slot.enginesSucceeded()
    assertEquals("auth dead", state.value)
    // Same text from both: engines success still leaves the auth part.
    collectAccountRefreshFailures(
      auth = { throw IllegalStateException("dead") },
      engines = { throw IllegalStateException("dead") },
      setError = slot::fullSet,
    )
    assertEquals("dead", state.value)
    slot.enginesSucceeded()
    assertEquals("dead", state.value)
  }

  @Test
  fun cancelSetterThrowRetriedCancellationKept() = runBlocking {
    // Audit #245 L1 D-08: throwing setter on the cancellation path, retried once.
    var attempts = 0
    val named = mutableListOf<String?>()
    var cancelCollected: String? = null
    try {
      collectAccountRefreshFailures(
        auth = { throw IllegalStateException("auth dead") },
        engines = { throw CancellationException("cancelled") },
        setError = {
          attempts++
          if (attempts == 1) throw AssertionError("state dead")
          named += it.joined
        },
      )
    } catch (cancelled: RefreshCancelledException) {
      cancelCollected = cancelled.collected
    }
    assertEquals("auth dead; refresh failed", cancelCollected)
    assertEquals(2, attempts)
    assertEquals(listOf("auth dead; refresh failed"), named)
    attempts = 0
    try {
      collectAccountRefreshFailures(
        auth = {},
        engines = { throw CancellationException("cancelled") },
        setError = {
          attempts++
          throw AssertionError("state dead")
        },
      )
    } catch (cancelled: RefreshCancelledException) {
      cancelCollected = cancelled.collected
    }
    assertEquals("refresh failed", cancelCollected)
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
