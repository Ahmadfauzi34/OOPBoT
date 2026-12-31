package app.oopbot.host

import android.content.Context
import android.util.Log
import app.oopbot.core.model.BundledExtension
import app.oopbot.termux.TermuxSetup
import java.io.IOException
import java.util.Base64
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.firstOrNull
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONArray
import org.json.JSONObject

/**
 * Suspend API over `host.mjs` modes. The one-off operations go to one shared `utility` host ([utilityCall]), which
 * stays up until none has come for [UTILITY_IDLE_MILLIS]. Every other call launches a host process of its own,
 * sends one `oopbot_request` and, except for [openRpc], reads lines until `oopbot_result`.
 * Throws [HostFailure] when the host could not run and [HostRejected] when it refused.
 *
 * A launch normally waits until OOPBoT is in the [foreground]: in the background Android may refuse to start Termux,
 * and in Doze it blocks the host's connection back to OOPBoT once OOPBoT's foreground service stops. Callers that
 * explicitly pass `allowBackground = true` (e.g. scheduled agent runs) may bypass the foreground wait ONLY while
 * [canLaunchInBackground] reports an active `KeepAliveMode.Active` foreground service; otherwise they fail fast with
 * [HostFailure.Background] rather than stalling a background wake lock indefinitely.
 */
@Suppress("TooManyFunctions") // One typed wrapper per host mode, beside the launch code they share.
internal class HostClient(
  context: Context,
  private val foreground: Flow<Boolean>,
  scope: CoroutineScope,
  private val canLaunchInBackground: suspend () -> Boolean = { false },
  private val launcher: suspend (Context, String) -> HostChannel = HostLauncher::launch,
) : SessionHost {
  private val context = context.applicationContext
  private val helloState = MutableStateFlow<HostHello?>(null)
  private val failureState = MutableStateFlow<HostFailure?>(null)
  private val installingState = MutableStateFlow(false)
  private val installLock = Mutex()
  private val utility = SharedHost(scope, UTILITY_IDLE_MILLIS, ::openUtility)

  init {
    // Android freezes OOPBoT in the background, and its idle close with it, which would leave the utility host up in
    // Termux until OOPBoT returns. A request made in the background waits for the foreground anyway.
    scope.launch { foreground.collect { visible -> if (!visible) utility.retire() } }
  }

  /** Whether OOPBoT's UI is currently in the foreground. */
  internal suspend fun isForeground(): Boolean = foreground.first()

  /** The pinned OOPBoT engine version. */
  val expectedOopbotVersion: String = TermuxSetup.DEFAULT_OOPBOT_VERSION

  /** Hello of the most recent host that connected; agent version is updated after [ensure]. */
  val lastHello: StateFlow<HostHello?> = helloState.asStateFlow()

  /** Launch failure of the most recent operation; cleared by the next host that connects. */
  val lastFailure: StateFlow<HostFailure?> = failureState.asStateFlow()

  /** True while [ensure] runs. */
  val installing: StateFlow<Boolean> = installingState.asStateFlow()

  /** Records a Termux-side failure discovered after the initial socket handshake succeeded. */
  internal fun reportFailure(failure: HostFailure) {
    failureState.value = failure
  }

  /**
   * Ensures the pinned native OOPBoT binary is installed (or reinstalls it when [reinstall] is true) and returns the
   * installed version. One ensure runs at a time.
   */
  suspend fun ensure(reinstall: Boolean = false, onProgress: (String) -> Unit): String = installLock.withLock {
    installingState.value = true
    try {
      val params = JSONObject()
        .put("expectedVersion", expectedOopbotVersion)
        .put("reinstall", reinstall)
      val data = call("ensure", params, ENSURE_TIMEOUT_MILLIS, progress(onProgress))
      // The utility host keeps the engine it imported first, which may be the one this install replaced.
      withContext(Dispatchers.Main.immediate) { utility.retire() }
      val version = try {
        verifiedEnsureVersion(data, expectedOopbotVersion)
      } catch (failure: HostFailure.NodeTooOld) {
        val reported = extractEnsureVersion(data)
        helloState.update { it?.copy(oopbotVersion = reported) }
        failureState.value = failure
        throw failure
      }
      helloState.update { it?.copy(oopbotVersion = version) }
      version
    } finally {
      installingState.value = false
    }
  }

  /** Newest first. */
  override suspend fun sessions(): List<SessionInfo> =
    utilityCall("sessions", JSONObject()).optJSONArray("sessions").objects().map(SessionInfo::from)

  /** Deletes the session files at [paths]; one that is already gone counts as deleted. */
  override suspend fun deleteSessions(paths: List<String>) {
    utilityCall("delete_sessions", JSONObject().put("paths", JSONArray(paths)))
  }

  /** A session's messages as the engine's RPC `get_messages` reports them, read without starting the engine. */
  override suspend fun sessionMessages(path: String): JSONArray =
    utilityCall("session_messages", JSONObject().put("path", path)).optJSONArray("messages") ?: JSONArray()

  suspend fun authStatus(): AuthStatus = AuthStatus.from(utilityCall("auth_status", JSONObject()))

  /** Starts a host only for its hello, so [lastHello] reports Termux as it is now, such as its storage access. */
  suspend fun hello() {
    call("hello", JSONObject())
  }

  /** The transcripts of the subagents the chat saved at [path] ran, oldest first, read from their files' headers. */
  suspend fun subagentSessions(path: String): List<SubagentSession> =
    utilityCall("subagent_sessions", JSONObject().put("path", path)).optJSONArray("sessions").objects()
      .map(SubagentSession::from)

  /** Sign-in to a provider the engine ships: OAuth, or the engine prompting for an API key. Cancelling the caller aborts the login. */
  suspend fun login(providerId: String, ui: LoginUi) {
    call("login", JSONObject().put("providerId", providerId), LOGIN_TIMEOUT_MILLIS) { channel, line ->
      val type = line.optString("type")
      when {
        HostProtocol.isAuthEvent(type) -> line.optJSONObject("event")?.let(ui::onEvent)

        HostProtocol.isAuthPrompt(type) -> ui.onPrompt(
          line.optJSONObject("prompt") ?: JSONObject(),
          AuthReply(channel, line.optLong("id")),
        )

        HostProtocol.isAuthDismiss(type) -> ui.onPromptDismiss(line.optLong("id"))
      }
    }
  }

  suspend fun logout(providerId: String) {
    utilityCall("logout", JSONObject().put("providerId", providerId))
  }

  /** The endpoint's models, each prefilled from its own metadata and then the engine's catalogue. */
  suspend fun providerModels(baseUrl: String, apiKey: String, api: String): List<ModelConfig> =
    utilityCall("provider_models", JSONObject().put("baseUrl", baseUrl).put("apiKey", apiKey).put("api", api))
      .optJSONArray("models").objects().map(ModelConfig::from)

  /** The engine's catalogue settings for [ids], in order; an unknown id comes back with only its id. */
  suspend fun modelDefaults(ids: List<String>, api: String): List<ModelConfig> =
    utilityCall("model_defaults", JSONObject().put("ids", JSONArray(ids)).put("api", api))
      .optJSONArray("models").objects().map(ModelConfig::from)

  /** The models the stored API key of the engine provider [providerId] may use as it lists them; null when it has no list. */
  suspend fun subscriptionModels(providerId: String): List<ModelConfig>? =
    utilityCall("subscription_models", JSONObject().put("providerId", providerId))
      .optJSONArray("models")?.objects()?.map(ModelConfig::from)

  suspend fun providerSave(provider: ProviderConfig) {
    utilityCall("provider_save", provider.toJson())
  }

  /** Writes a subscription's model settings (`modelOverrides`, extra models) and which of its models show. */
  suspend fun subscriptionSave(providerId: String, enabled: List<String>, models: List<ModelConfig>) {
    utilityCall(
      "subscription_save",
      JSONObject()
        .put("providerId", providerId)
        .put("enabled", JSONArray(enabled))
        .put("models", JSONArray(models.map(ModelConfig::toJson))),
    )
  }

  suspend fun providerRemove(id: String) {
    utilityCall("provider_remove", JSONObject().put("id", id))
  }

  /**
   * Makes the engine's `oopbot-local` provider serve exactly [models] from OOPBoT's local endpoint at [baseUrl] with [apiKey],
   * compaction sized to each model's context; an empty list removes the provider. True when the engine's configuration
   * changed, false when it already said all of that.
   */
  suspend fun localModelsSync(baseUrl: String, apiKey: String, models: List<ModelConfig>): Boolean = utilityCall(
    "local_models_sync",
    JSONObject()
      .put("baseUrl", baseUrl)
      .put("apiKey", apiKey)
      .put("models", JSONArray(models.map(ModelConfig::toJson))),
  ).optBoolean("changed")

  /** Installs an extension package that chats load when OOPBoT next starts. */
  suspend fun installPackage(source: String, onProgress: (String) -> Unit) {
    call("package_install", JSONObject().put("source", source), PACKAGE_INSTALL_TIMEOUT_MILLIS, progress(onProgress))
  }

  /** Lists built-in external CLI agent engines (ACP) with install, Termux glibc, and auth status. */
  suspend fun engineList(): List<ExternalEngineInfo> =
    utilityCall("engine_list", JSONObject()).optJSONArray("engines").objects().map(ExternalEngineInfo::from)

  /** Installs or updates an external ACP engine in Termux, streaming progress steps and lines. */
  suspend fun installEngine(engineId: String, onProgress: (step: String, line: String) -> Unit): JSONObject =
    call("engine_install", JSONObject().put("engineId", engineId), PACKAGE_INSTALL_TIMEOUT_MILLIS) { _, line ->
      if (HostProtocol.isProgress(line.optString("type"))) {
        val text = HostText.of(line.optString("line"), line.optJSONObject("lineI18n")).resolve()
        onProgress(line.optString("step"), text)
      }
    }

  /** Runs interactive OAuth/CLI sign-in for an installed external ACP engine (`agy acp --login`). */
  suspend fun loginEngine(engineId: String, ui: LoginUi) {
    call("engine_login", JSONObject().put("engineId", engineId), LOGIN_TIMEOUT_MILLIS) { channel, line ->
      val type = line.optString("type")
      when {
        HostProtocol.isAuthEvent(type) -> line.optJSONObject("event")?.let(ui::onEvent)

        HostProtocol.isAuthUrl(type) -> {
          val url = line.optString("url")
          if (url.isNotEmpty()) {
            ui.onEvent(JSONObject().put("type", "auth_url").put("url", url))
          }
        }

        HostProtocol.isProgress(type) -> {
          val text = HostText.of(line.optString("line"), line.optJSONObject("lineI18n")).resolve()
          if (text.isNotEmpty()) {
            ui.onEvent(JSONObject().put("type", "progress").put("message", text))
          }
        }

        HostProtocol.isAuthPrompt(type) -> ui.onPrompt(
          line.optJSONObject("prompt") ?: JSONObject(),
          AuthReply(channel, line.optLong("id")),
        )

        HostProtocol.isAuthDismiss(type) -> ui.onPromptDismiss(line.optLong("id"))
      }
    }
  }

  /** Removes an installed external ACP engine directory from Termux. */
  suspend fun uninstallEngine(engineId: String) {
    utilityCall("engine_uninstall", JSONObject().put("engineId", engineId))
  }

  /** Makes new OOPBoT sessions start with this model while it stays available and in scope. */
  suspend fun setDefaultModel(provider: String, modelId: String) {
    utilityCall("default_model", JSONObject().put("provider", provider).put("modelId", modelId))
  }

  /** Makes new OOPBoT sessions start with this thinking level, clamped to their model. */
  suspend fun setDefaultThinkingLevel(level: String) {
    utilityCall("default_model", JSONObject().put("thinkingLevel", level))
  }

  /**
   * Writes [files] (name to bytes) into a new folder where the agent of the chat in [cwd] can read them, and returns
   * their absolute paths in order: in Termux, or on the SSH host when [cwd] is a remote workspace's stand-in.
   */
  suspend fun saveAttachments(cwd: String, files: List<Pair<String, ByteArray>>): List<String> {
    val encoder = Base64.getEncoder()
    val array = JSONArray()
    files.forEach { (name, bytes) ->
      array.put(JSONObject().put("name", name).put("data", encoder.encodeToString(bytes)))
    }
    val params = JSONObject().put("cwd", cwd).put("files", array)
    return utilityCall("save_attachments", params).optJSONArray("paths").strings()
  }

  /** The backups folder in Termux and its backups, newest first. */
  suspend fun backups(): Backups {
    val (data, report) = utilityCallWithVersion("backups", JSONObject())
    return Backups(
      data.optString("dir"),
      data.optJSONArray("backups").objects().map(BackupInfo::from),
      data.optJSONArray("stagingHold").strings(),
      report,
    )
  }

  /** Backs up the configuration (OOPBoT's config folder without sessions, caches and logs); returns the new backup. */
  suspend fun createBackup(onProgress: (String) -> Unit): Pair<BackupCreateOutcome, EngineVersionReport> {
    val (data, report) = callWithVersion("backup_create", JSONObject(), BACKUP_TIMEOUT_MILLIS, progress(onProgress))
    return BackupRestoreOutcome.createFrom(data) to report
  }

  /** Replaces the configuration with backup [name]'s; sessions stay. Every chat's OOPBoT must be stopping already. */
  suspend fun restoreBackup(
    name: String,
    onProgress: (String) -> Unit,
  ): Pair<BackupRestoreOutcome, EngineVersionReport> {
    val (data, report) = callWithVersion(
      "backup_restore",
      JSONObject().put("name", name),
      BACKUP_TIMEOUT_MILLIS,
      progress(onProgress),
    )
    return BackupRestoreOutcome.from(data) to report
  }

  suspend fun deleteBackup(name: String): EngineVersionReport =
    utilityCallWithVersion("backup_delete", JSONObject().put("name", name)).second

  /** Updates every extension package in OOPBoT's settings that isn't pinned to a version. */
  suspend fun updateExtensions(onProgress: (String) -> Unit) {
    call("update_extensions", JSONObject(), EXTENSIONS_UPDATE_TIMEOUT_MILLIS, progress(onProgress))
  }

  /** The remote hosts, OOPBoT's public key, every stand-in folder, and whether Termux has OpenSSH. */
  suspend fun remoteHosts(): RemoteHostsState = RemoteHostsState.from(utilityCall("remote_hosts", JSONObject()))

  /**
   * Adds [host] (with no id) or updates it; returns it as saved. A field the host refuses throws [HostRejected] with
   * code `remote_host_invalid`, its text's `field` argument naming the field.
   */
  suspend fun remoteHostSave(host: RemoteHost): RemoteHost =
    RemoteHost.from(utilityCall("remote_host_save", JSONObject().put("host", host.toJson())).getJSONObject("host"))

  /** Disconnects host [id] and forgets it; its stand-in folders stay, so archived chats keep their labels. */
  suspend fun remoteHostRemove(id: String) {
    utilityCall("remote_host_remove", JSONObject().put("id", id))
  }

  /** OOPBoT's public key line, made first if needed. */
  suspend fun remoteKey(): String = utilityCall("remote_key", JSONObject()).optString("publicKey")

  /** The public line of a new key that replaces OOPBoT's key; every host signing in with the key is disconnected. */
  suspend fun remoteNewKey(): String = utilityCall("remote_key_new", JSONObject()).getString("publicKey")

  /** Whether each of [ids] has a live connection. */
  suspend fun remoteStatus(ids: List<String>): Map<String, Boolean> {
    val connected = utilityCall("remote_status", JSONObject().put("ids", JSONArray(ids))).optJSONObject("connected")
      ?: return emptyMap()
    return connected.keys().asSequence().associateWith(connected::optBoolean)
  }

  suspend fun remoteDisconnect(id: String) {
    utilityCall("remote_disconnect", JSONObject().put("id", id))
  }

  /** Forgets the host keys OOPBoT accepted for host [id], so the next connect asks about its key again. */
  suspend fun remoteForgetHostKey(id: String) {
    utilityCall("remote_forget_host_key", JSONObject().put("id", id))
  }

  /** The stand-in folder in Termux for [path] on host [hostId], made if needed. */
  suspend fun remoteWorkspace(hostId: String, path: String): String =
    utilityCall("remote_workspace", JSONObject().put("hostId", hostId).put("path", path)).getString("cwd")

  /**
   * Connects host [hostId], handing what `ssh` asks (its host key, a password, a key's passphrase) to [ui]; the
   * connection stays up afterwards for everything else. Cancelling the caller ends the connect, as a null answer does.
   * An [unattended] connect, for OOPBoT answering with a saved password, is never asked about the host key: `ssh`
   * refuses an unknown or changed one, so the password goes only to a server the user checked.
   */
  suspend fun connectRemote(hostId: String, ui: RemoteConnectUi, unattended: Boolean = false) {
    val params = JSONObject().put("hostId", hostId).put("unattended", unattended)
    call("remote_connect", params, REMOTE_CONNECT_TIMEOUT_MILLIS) { channel, line ->
      if (line.optString("type") != HostProtocol.REMOTE_PROMPT) return@call
      ui.onPrompt(RemotePrompt.from(line), ChannelReply(channel, line.opt("id") ?: JSONObject.NULL))
    }
  }

  /** Installs Termux's OpenSSH (`pkg install openssh`), which remote hosts need. */
  suspend fun installOpenSsh(onProgress: (String) -> Unit) {
    call("remote_install", JSONObject(), PACKAGE_INSTALL_TIMEOUT_MILLIS, progress(onProgress))
  }

  /**
   * Hands each progress line to [onProgress] in the app's language. Lines are shown only until the next arrives, so each
   * is resolved as it comes.
   */
  private fun progress(onProgress: (String) -> Unit): suspend (HostChannel, JSONObject) -> Unit = { _, line ->
    if (line.optString("type") == HostProtocol.PROGRESS) {
      onProgress(HostText.of(line.optString("line"), line.optJSONObject("lineI18n")).resolve())
    }
  }

  /**
   * Opens a folder browser session on the phone, or on the remote host [hostId]; close it to end the host. Cancelling
   * the caller closes it too.
   */
  suspend fun openFolderBrowser(hostId: String?): FolderBrowser {
    val channel = connect("browse")
    var started = false
    try {
      sendRequest(channel, if (hostId == null) JSONObject() else JSONObject().put("hostId", hostId))
      return FolderBrowser.start(channel, remote = hostId != null).also { started = true }
    } finally {
      if (!started) channel.close()
    }
  }

  /**
   * Starts a `files` host for [FileHost] and returns its channel once the host is ready for requests; closing the
   * channel ends the host. Cancelling the caller closes it too.
   */
  suspend fun openFiles(): HostChannel = openRequestHost("files", "oopbot_files_ready")

  /**
   * Starts a `git` host for [GitHost] and returns its channel once the host is ready for requests; closing the
   * channel ends the host. Cancelling the caller closes it too.
   */
  suspend fun openGit(): HostChannel = openRequestHost("git", "oopbot_git_ready")

  /**
   * Starts `oopbot --mode rpc` and returns its channel: OOPBoT's RPC JSONL both ways, ended by an
   * `oopbot_exit` line. A refusal (`oopbot_version`, `cwd_missing`) arrives instead as an
   * `oopbot_result` line; see [HostRejected.from], which is `oopbot_version` when an extension [ensure] installed
   * is out of date too. OOPBoT loads the bundled extensions not in [disabledExtensions], which are
   * [BundledExtension.id]s, and always the ones Settings has no switch for.
   */
  suspend fun openRpc(
    cwd: String,
    sessionPath: String?,
    disabledExtensions: Set<String>,
    engine: String? = null,
    allowBackground: Boolean = false,
  ): HostChannel {
    val extensions = BundledExtension.entries
      .filter { it.switch == null || it.id !in disabledExtensions }
      .map { extension -> JSONObject().put("name", extension.id) }
    val params = JSONObject()
      .put("cwd", cwd)
      .put("sessionPath", sessionPath ?: JSONObject.NULL)
      .put("expectedVersion", expectedOopbotVersion)
      .put("oopbotExtensions", JSONArray(extensions))
    if (!engine.isNullOrBlank()) params.put("engine", engine)
    val channel = connect("rpc", allowBackground = allowBackground)
    var sent = false
    try {
      sendRequest(channel, params)
      sent = true
    } finally {
      // Cancellation skips sendRequest's IOException path; without this close the host and the engine outlive the caller.
      if (!sent) channel.close()
    }
    return channel
  }

  /**
   * Starts a login shell on a pseudo-terminal in [cwd], [rows] by [cols], and returns its channel: `output` lines
   * carry base64 bytes until a `oopbot_exit` line; send `input` and `resize` lines. A refusal (`cwd_missing`) arrives
   * instead as a `oopbot_result` line. Closing the channel ends the shell.
   */
  suspend fun openTerminal(cwd: String, rows: Int, cols: Int): HostChannel {
    val channel = connect("terminal")
    var sent = false
    try {
      sendRequest(channel, JSONObject().put("cwd", cwd).put("rows", rows).put("cols", cols))
      sent = true
    } finally {
      if (!sent) channel.close()
    }
    return channel
  }

  /**
   * Starts [mode], a host that serves id-matched requests until it is closed, and returns its channel once it sends
   * [readyType]; a `oopbot_result` in its place refuses the request.
   */
  private suspend fun openRequestHost(mode: String, readyType: String): HostChannel {
    val channel = connect(mode)
    var started = false
    try {
      sendRequest(channel, JSONObject())
      val line = withTimeoutOrNull(REQUEST_HOST_START_TIMEOUT_MILLIS) {
        channel.lines.firstOrNull {
          val type = it.optString("type")
          type == readyType || HostProtocol.isResult(type)
        } ?: throw HostFailure.Disconnected()
      } ?: throw HostFailure.Timeout()
      if (HostProtocol.isResult(line.optString("type"))) throw HostRejected.from(line) ?: HostFailure.Disconnected()
      started = true
      return channel
    } finally {
      if (!started) channel.close()
    }
  }

  /** Starts the `utility` host that answers [utilityCall]s, and returns its channel once it is ready for requests. */
  private suspend fun openUtility(): HostChannel = openRequestHost("utility", "oopbot_utility_ready")

  private suspend fun connect(mode: String, allowBackground: Boolean = false): HostChannel {
    if (!foreground.first()) {
      if (!allowBackground) {
        Log.i(TAG, "Host $mode waits until OOPBoT is in the foreground")
        foreground.first { it }
      } else if (!canLaunchInBackground()) {
        Log.w(TAG, "Host $mode background launch refused: no active KeepAlive foreground service")
        val failure = HostFailure.Background()
        failureState.value = failure
        throw failure
      } else {
        Log.i(TAG, "Host $mode launching from background under active KeepAlive")
      }
    }
    val channel = try {
      launcher(context, mode)
    } catch (failure: HostFailure) {
      failureState.value = failure
      throw failure
    }
    failureState.value = null
    helloState.value = HostHello.from(channel.hello)
    TermuxIdentity.remember(context)
    return channel
  }

  /**
   * Asks the shared `utility` host for one-off operation [op], starting the host when none is running, and returns
   * the operation's data as [call] does for a host of its own.
   */
  private suspend fun utilityCall(op: String, params: JSONObject): JSONObject = utilityCallWithVersion(op, params).first

  /** As [utilityCall], with the serving channel's version state captured on that operation (D3). */
  private suspend fun utilityCallWithVersion(op: String, params: JSONObject): Pair<JSONObject, EngineVersionReport> {
    val message = JSONObject().put("type", UTILITY_REQUEST).put("op", op).put("params", params)
    val (result, hello) = withContext(Dispatchers.Main.immediate) {
      utility.requestWithHello(message, DEFAULT_TIMEOUT_MILLIS)
    }
    HostRejected.from(result)?.let { throw it }
    val data = result.optJSONObject("data") ?: JSONObject()
    return data to EngineVersionReport.fromHello(hello, expectedOopbotVersion)
  }

  private suspend fun call(
    mode: String,
    params: JSONObject,
    timeoutMillis: Long = DEFAULT_TIMEOUT_MILLIS,
    onLine: suspend (HostChannel, JSONObject) -> Unit = { _, _ -> },
  ): JSONObject = callWithVersion(mode, params, timeoutMillis, onLine).first

  /** As [call], with the serving channel's version state captured on that operation (D3). */
  private suspend fun callWithVersion(
    mode: String,
    params: JSONObject,
    timeoutMillis: Long = DEFAULT_TIMEOUT_MILLIS,
    onLine: suspend (HostChannel, JSONObject) -> Unit = { _, _ -> },
  ): Pair<JSONObject, EngineVersionReport> {
    val channel = connect(mode)
    try {
      val result = withTimeoutOrNull(timeoutMillis) {
        sendRequest(channel, params)
        channel.lines.firstOrNull { line ->
          val isResult = HostProtocol.isResult(line.optString("type"))
          if (!isResult) onLine(channel, line)
          isResult
        } ?: throw HostFailure.Disconnected()
      } ?: throw HostFailure.Timeout()
      HostRejected.from(result)?.let { throw it }
      val data = result.optJSONObject("data") ?: JSONObject()
      return data to EngineVersionReport.fromHello(channel.hello, expectedOopbotVersion)
    } finally {
      channel.close()
    }
  }

  private suspend fun sendRequest(channel: HostChannel, params: JSONObject) {
    try {
      channel.send(JSONObject().put("type", HostProtocol.REQUEST).put("params", params))
    } catch (error: IOException) {
      channel.close()
      throw HostFailure.Disconnected(error)
    }
  }

  private companion object {
    const val TAG = "OopbotHost"
    const val DEFAULT_TIMEOUT_MILLIS = 60_000L
    const val ENSURE_TIMEOUT_MILLIS = 15 * 60_000L
    const val BACKUP_TIMEOUT_MILLIS = 15 * 60_000L
    const val PACKAGE_INSTALL_TIMEOUT_MILLIS = 15 * 60_000L
    const val EXTENSIONS_UPDATE_TIMEOUT_MILLIS = 15 * 60_000L
    const val LOGIN_TIMEOUT_MILLIS = 10 * 60_000L
    const val REMOTE_CONNECT_TIMEOUT_MILLIS = 10 * 60_000L
    const val REQUEST_HOST_START_TIMEOUT_MILLIS = 15_000L
    const val UTILITY_REQUEST = "oopbot_utility_request"

    /** Long enough that a visit to the chat list or Settings reuses one host, as the file browser's does. */
    const val UTILITY_IDLE_MILLIS = 120_000L
  }
}

internal fun extractEnsureVersion(data: JSONObject): String? =
  (data.opt("oopbotVersion") as? String)?.trim()?.takeIf { it.isNotEmpty() }

internal fun verifiedEnsureVersion(data: JSONObject, expectedVersion: String): String {
  val reported = extractEnsureVersion(data)
  if (reported != expectedVersion) throw HostFailure.NodeTooOld(expectedVersion)
  return reported
}
