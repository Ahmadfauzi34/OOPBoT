package app.oopbot.app

import app.oopbot.agent.AgentRegistry
import app.oopbot.agent.ManagedProcess
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ScheduledSessionUsabilityTest {
  @Test
  fun evaluatesArchivedUnsyncedFreshlyUpdatedParkedAndDeletedSessionsCorrectly() {
    // Archived sessions are always unusable even before any host sync or after a fresh edit.
    assertFalse(
      evaluateScheduledSessionUsable(
        isArchived = true,
        lastSyncedAt = null,
        jobUpdatedAt = 5_000L,
        inSessionIndex = true,
        inRegistry = true,
      ),
    )

    // Before a live host sync succeeds (or after an initial refresh fails), do not false-negative valid bindings.
    assertTrue(
      evaluateScheduledSessionUsable(
        isArchived = false,
        lastSyncedAt = null,
        jobUpdatedAt = 1_000L,
        inSessionIndex = false,
        inRegistry = false,
      ),
    )

    // Job created/updated after the latest successful sync started stays usable until the next sync includes it.
    assertTrue(
      evaluateScheduledSessionUsable(
        isArchived = false,
        lastSyncedAt = 2_000L,
        jobUpdatedAt = 2_500L,
        inSessionIndex = false,
        inRegistry = false,
      ),
    )

    // Tracked in registry (open or parked) remains usable even if absent from an older session listing.
    assertTrue(
      evaluateScheduledSessionUsable(
        isArchived = false,
        lastSyncedAt = 3_000L,
        jobUpdatedAt = 1_000L,
        inSessionIndex = false,
        inRegistry = true,
      ),
    )

    // Present in synced session index remains usable.
    assertTrue(
      evaluateScheduledSessionUsable(
        isArchived = false,
        lastSyncedAt = 3_000L,
        jobUpdatedAt = 1_000L,
        inSessionIndex = true,
        inRegistry = false,
      ),
    )

    // Synced after jobUpdatedAt, not in index and not in registry -> confirmed missing/deleted on host.
    assertFalse(
      evaluateScheduledSessionUsable(
        isArchived = false,
        lastSyncedAt = 3_000L,
        jobUpdatedAt = 1_000L,
        inSessionIndex = false,
        inRegistry = false,
      ),
    )
  }

  @Test
  fun registryHasSessionRecognizesOpenParkedAndDiscardedProcesses() {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
    try {
      val registry = AgentRegistry(scope) { cwd, sessionPath, _ -> StubProcess(cwd, sessionPath) }
      val open = registry.open("/w/app", "/s/parked-check.jsonl")
      assertTrue(registry.hasSession("/s/parked-check.jsonl"))

      registry.parkIfHidden(open)
      assertTrue(registry.processes.value.isEmpty())
      assertTrue(registry.hasSession("/s/parked-check.jsonl"))

      registry.discardParked(listOf("/s/parked-check.jsonl"))
      assertFalse(registry.hasSession("/s/parked-check.jsonl"))
    } finally {
      scope.cancel()
    }
  }

  private class StubProcess(override val cwd: String, sessionPath: String?) : ManagedProcess {
    override val sessionFile = MutableStateFlow(sessionPath)
    override val busy = MutableStateFlow(false)
    override val holdsEngine = MutableStateFlow(false)
    override val waitingOnBackground = MutableStateFlow(false)
    override val queuedWork = MutableStateFlow(false)

    override suspend fun abort() = Unit

    override suspend fun stopBackgroundTasks() = Unit

    override fun park() = Unit

    override fun restart(allowBackground: Boolean) = Unit

    override fun promoteToBackground() = Unit

    override fun close() = Unit
  }
}
