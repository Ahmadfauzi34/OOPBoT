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
import kotlinx.coroutines.sync.withLock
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
  private val refreshLock = Mutex()
  private val localModelsReload = PendingReload()

  /** Null until the first successful refresh. */
  val status: StateFlow<AuthStatus?> = statusState.asStateFlow()

  /** Built-in external CLI agent engines (ACP) with install, glibc, and auth status. */
  val engines: StateFlow<List<ExternalEngineInfo>> = enginesState.asStateFlow()

  /** Why the last refresh failed; null after a successful one. */
  val refreshError: StateFlow<String?> = refreshErrorState.asStateFlow()

  // Returns this refresh's failure; a later refreshError read can race. Every producer counts.
  // Cancellation carries the collected failures instead of dropping them.
  @Suppress("TooGenericExceptionCaught") // Any producer failure is coded; cancellation rethrows.
  suspend fun refresh(): String? = refreshLock.withLock {
    val failures = mutableListOf<String>()
    try {
      try {
        statusState.value = hostClient.authStatus()
      } catch (failure: Exception) {
        if (failure is CancellationException) throw failure
        failures += refreshFailureText(failure)
      }
      try {
        enginesState.value = hostClient.engineList()
      } catch (failure: Exception) {
        if (failure is CancellationException) throw failure
        failures += refreshFailureText(failure)
      }
    } catch (cancelled: CancellationException) {
      val error = (failures + "refresh failed").distinct().joinToString("; ")
      refreshErrorState.value = error
      throw RefreshCancelledException(error).apply { initCause(cancelled) }
    }
    val error = failures.distinct().joinToString("; ").ifEmpty { null }
    refreshErrorState.value = error
    error
  }

  /** Re-reads `engine_list` only, preserving the previous list on failure. */
  @Suppress("TooGenericExceptionCaught") // Stale list kept; cancellation rethrows.
  suspend fun refreshEngines() {
    try {
      enginesState.value = hostClient.engineList()
    } catch (failure: Exception) {
      if (failure is CancellationException) throw failure
    }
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
    refresh()
    // The registry is main-thread confined.
    withContext(Dispatchers.Main.immediate) { registry.reloadIdle() }
  }
}
