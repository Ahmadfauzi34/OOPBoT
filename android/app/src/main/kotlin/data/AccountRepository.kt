package app.oopbot.data

import app.oopbot.core.platform.AgentPoolControl
import app.oopbot.core.platform.KeepAliveHandle
import app.oopbot.host.AuthStatus
import app.oopbot.host.ExternalEngineInfo
import app.oopbot.host.HostClient
import app.oopbot.host.HostRejected
import app.oopbot.host.LoginUi
import app.oopbot.host.ModelConfig
import app.oopbot.host.ProviderConfig
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.withContext

/** Cancellation mid-refresh, carrying the failures collected before it. */
internal class RefreshCancelledException(val collected: String) : CancellationException(collected)

/**
 * Sign-in state, custom providers, and external ACP CLI engines. Every successful change re-reads [status]
 * and reloads idle agents so they pick up the new credentials. Changes throw
 * [HostFailure][app.oopbot.host.HostFailure] or [HostRejected].
 */
internal class AccountRepository(
  private val hostClient: HostClient,
  private val registry: AgentPoolControl,
  private val keepAlive: KeepAliveHandle,
) {
  private val statusState = MutableStateFlow<AuthStatus?>(null)
  private val enginesState = MutableStateFlow<List<ExternalEngineInfo>>(emptyList())
  private val refreshErrorState = MutableStateFlow<String?>(null)
  private val refreshErrorSlot = OwnedRefreshError(refreshErrorState)
  private val refreshLock = Mutex()
  private val localModelsReload = PendingReload()

  /** Null until the first successful refresh. */
  val status: StateFlow<AuthStatus?> = statusState.asStateFlow()

  /** Built-in external CLI agent engines (ACP) with install, glibc, and auth status. */
  val engines: StateFlow<List<ExternalEngineInfo>> = enginesState.asStateFlow()

  /** Why the last refresh failed; null after a successful one. */
  val refreshError: StateFlow<String?> = refreshErrorState.asStateFlow()

  // Returns this refresh's failure; a later refreshError read can race. Every producer counts.
  suspend fun refresh(): String? = withRefreshLock(refreshLock, refreshErrorSlot::genericSet) {
    collectAccountRefreshFailures(
      auth = { statusState.value = hostClient.authStatus() },
      engines = { enginesState.value = hostClient.engineList() },
      setError = refreshErrorSlot::fullSet,
    )
  }

  /** Re-reads `engine_list` only; failure keeps the stale list and names it in [refreshError]. */
  suspend fun refreshEngines() = withRefreshLock(refreshLock, refreshErrorSlot::enginesFailed) {
    refreshEnginesNamed(
      engines = { enginesState.value = hostClient.engineList() },
      onFailure = refreshErrorSlot::enginesFailed,
      onSuccess = refreshErrorSlot::enginesSucceeded,
    )
  }

  /** Installs or updates an external ACP engine in Termux, streaming progress to [onProgress]. */
  suspend fun installEngine(engineId: String, onProgress: (step: String, line: String) -> Unit) {
    keepAlive.acquire("engine install").use { hostClient.installEngine(engineId, onProgress) }
    changed()
  }

  /** Runs interactive OAuth/CLI login for an installed external ACP engine. */
  suspend fun loginEngine(engineId: String, ui: LoginUi) {
    keepAlive.acquire("engine sign-in").use { hostClient.loginEngine(engineId, ui) }
    changed()
  }

  /** Removes an installed external ACP engine from Termux. */
  suspend fun uninstallEngine(engineId: String) {
    hostClient.uninstallEngine(engineId)
    changed()
  }

  /** Sign-in to a provider the engine ships, by OAuth or API key; cancelling the caller aborts it. */
  suspend fun login(providerId: String, ui: LoginUi) {
    keepAlive.acquire("sign-in").use { hostClient.login(providerId, ui) }
    changed()
  }

  suspend fun logout(providerId: String) {
    hostClient.logout(providerId)
    changed()
  }

  /** The endpoint's models with detected settings; nothing is saved. Succeeding also proves the key works. */
  suspend fun providerModels(baseUrl: String, apiKey: String, api: String): List<ModelConfig> =
    hostClient.providerModels(baseUrl, apiKey, api)

  suspend fun modelDefaults(ids: List<String>, api: String): List<ModelConfig> = hostClient.modelDefaults(ids, api)

  /** What the provider says its stored key may use, or null when it has no such list; nothing is saved. */
  suspend fun subscriptionModels(providerId: String): List<ModelConfig>? = hostClient.subscriptionModels(providerId)

  suspend fun saveProvider(provider: ProviderConfig) {
    hostClient.providerSave(provider)
    changed()
  }

  suspend fun saveSubscription(providerId: String, enabled: List<String>, models: List<ModelConfig>) {
    hostClient.subscriptionSave(providerId, enabled, models)
    changed()
  }

  suspend fun removeProvider(id: String) {
    hostClient.providerRemove(id)
    changed()
  }

  /**
   * Makes the engine's `oopbot-local` provider list exactly [models], served at [baseUrl]; idle chats restart to see them only
   * when that changed the engine's configuration, since this runs on every start, while the chat shown first is starting, or
   * when an earlier sync failed, which may have changed it before its answer was lost.
   */
  suspend fun syncLocalModels(baseUrl: String, apiKey: String, models: List<ModelConfig>) {
    if (localModelsReload.after { hostClient.localModelsSync(baseUrl, apiKey, models) }) changed()
  }

  /** Installs an extension package; idle chats restart to load it. Cancelling the caller aborts it. */
  suspend fun installPackage(source: String, onProgress: (String) -> Unit) {
    keepAlive.acquire("OOPBoT install").use { hostClient.installPackage(source, onProgress) }
    changed()
  }

  private suspend fun changed() {
    changedAfterRefresh(
      refresh = { refresh() },
      // The registry is main-thread confined.
      reload = { withContext(Dispatchers.Main.immediate) { registry.reloadIdle() } },
    )
  }
}

/**
 * After a change: a returned refresh failure is ignored (the error state carries it) and
 * idle reload still runs; a refresh cancellation propagates and reload is skipped.
 */
internal suspend fun changedAfterRefresh(refresh: suspend () -> String?, reload: suspend () -> Unit) {
  refresh()
  reload()
}

/** Refresh error by producer part: engines success clears only the engines part. */
internal class OwnedRefreshError(private val state: MutableStateFlow<String?>) {
  private var parts = RefreshErrorParts(null, null, null)

  fun fullSet(newParts: RefreshErrorParts) {
    parts = newParts
    publish()
  }

  fun genericSet(error: String) {
    parts = RefreshErrorParts(null, null, error)
    publish()
  }

  fun enginesFailed(error: String) {
    parts = parts.copy(engines = error)
    publish()
  }

  fun enginesSucceeded() {
    if (parts.engines != null) {
      parts = parts.copy(engines = null)
      publish()
    }
  }

  private fun publish() {
    state.value = parts.joined
  }
}

/** Engine re-read: failure keeps the stale list and names it; cancellation rethrows. */
@Suppress("TooGenericExceptionCaught") // Stale list kept and named; cancellation rethrows.
internal suspend fun refreshEnginesNamed(
  engines: suspend () -> Unit,
  onFailure: (String) -> Unit,
  onSuccess: () -> Unit,
) {
  try {
    engines()
  } catch (failure: Throwable) {
    if (failure is CancellationException) throw failure
    onFailure(refreshFailureText(failure))
    return
  }
  onSuccess()
}
