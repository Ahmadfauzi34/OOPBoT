package app.oopbot.data

import app.oopbot.core.platform.AgentPoolControl
import app.oopbot.core.platform.KeepAliveHandle
import app.oopbot.host.HostClient
import app.oopbot.host.HostRejected
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

/** How the last update of OOPBoT's extensions ended; [Failed.message] is null when the host gave no reason. */
internal sealed interface EngineExtensionUpdateOutcome {
  data object Updated : EngineExtensionUpdateOutcome

  data class Failed(val message: String?) : EngineExtensionUpdateOutcome
}

/**
 * Updates the extension packages the user installed. The update runs in [scope], so leaving the screen that started it
 * neither cancels it nor loses its outcome; one runs at a time. Afterwards idle chats reload so they load the new
 * versions, and working chats load them when their agent next starts. They reload after a failed update too, since the
 * host may have updated some packages before it stopped, and chats that couldn't start during the update start then.
 * Main thread only.
 */
internal class EngineExtensionUpdate(
  private val hostClient: HostClient,
  private val registry: AgentPoolControl,
  private val keepAlive: KeepAliveHandle,
  private val sessions: SessionRepository,
  private val scope: CoroutineScope,
) {
  private val runningState = MutableStateFlow(false)
  private val progressState = MutableStateFlow<String?>(null)
  private val outcomeState = MutableStateFlow<EngineExtensionUpdateOutcome?>(null)

  val running: StateFlow<Boolean> = runningState.asStateFlow()

  /** The latest line of OOPBoT's output while [running]. */
  val progress: StateFlow<String?> = progressState.asStateFlow()

  /** How the last update ended, until [acknowledge]. */
  val outcome: StateFlow<EngineExtensionUpdateOutcome?> = outcomeState.asStateFlow()

  fun start() {
    if (runningState.value) return
    runningState.value = true
    progressState.value = null
    outcomeState.value = null
    scope.launch {
      var updateRan = true
      val outcome = try {
        keepAlive.acquire("updating extensions").use {
          hostClient.updateExtensions { progress -> progressState.value = progress }
        }
        EngineExtensionUpdateOutcome.Updated
      } catch (failure: IOException) {
        EngineExtensionUpdateOutcome.Failed(failure.message)
      } catch (rejected: HostRejected) {
        // Busy: a backup or restore holds the configuration, so nothing changed and chats can't start until it's done.
        updateRan = rejected.code != CONFIG_BUSY
        EngineExtensionUpdateOutcome.Failed(rejected.error)
      } finally {
        runningState.value = false
        progressState.value = null
      }
      if (updateRan) {
        // An updated extension may no longer set the titles, statuses and widgets its old version left behind.
        sessions.forgetExtensionUi()
        registry.reloadIdle()
      }
      outcomeState.value = outcome
    }
  }

  /** Forgets [outcome] once it has been shown. */
  fun acknowledge() {
    outcomeState.value = null
  }

  private companion object {
    /** The host's refusal while another backup, restore or update holds the config lock. */
    const val CONFIG_BUSY = "busy"
  }
}
