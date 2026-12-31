package app.oopbot.host

import java.io.IOException
import java.time.Instant
import org.json.JSONArray
import org.json.JSONObject

/** What the last connecting `host.mjs` reported about its Termux environment. */
internal data class HostHello(
  val oopbotVersion: String?,
  val nodeVersion: String,
  val configDir: String,
  val home: String,
  /** Termux can write to Android's shared storage: the user gave it All files access or storage permission. */
  val sharedStorage: Boolean = false,
) {
  companion object {
    fun from(hello: JSONObject) = HostHello(
      oopbotVersion = hello.opt("oopbotVersion") as? String,
      nodeVersion = hello.optString("nodeVersion"),
      configDir = hello.optString("configDir"),
      home = hello.optString("home"),
      sharedStorage = hello.optBoolean("sharedStorage"),
    )
  }
}

/**
 * Credential-bound state of one backup (D1): [KNOWN] only when the manifest carries the exact canonical bound,
 * [UNKNOWN_LEGACY] a readable manifest without one, [UNREADABLE] a manifest that could not be read — or a present
 * but foreign/wrong-typed wire value, degraded by name in [BackupInfo.credentialsBoundDegraded] — and
 * [ABSENT_LEGACY] an older engine that does not send the field at all, distinct from a legacy manifest.
 */
internal enum class BackupCredentialsBoundState { KNOWN, UNKNOWN_LEGACY, UNREADABLE, ABSENT_LEGACY }

/**
 * One file in the backups folder. [createdAt] is the backup's own time (epoch milliseconds), or the file's for one that
 * isn't a readable backup, which carries the reason in [error].
 */
internal data class BackupInfo(
  val name: String,
  val size: Long,
  val createdAt: Long,
  val oopbotVersion: String?,
  val error: HostText?,
  val credentialsBoundState: BackupCredentialsBoundState,
  /** The bound field was present but foreign or wrong-typed and degraded to [BackupCredentialsBoundState.UNREADABLE]. */
  val credentialsBoundDegraded: Boolean = false,
  /** Creator version present but wrong-typed/outside pattern: unreadable-field, distinct from absent (D3). */
  val versionDegraded: Boolean = false,
) {
  companion object {
    fun from(json: JSONObject): BackupInfo {
      val bound = boundState(json)
      return BackupInfo(
        name = json.getString("name"),
        size = json.optLong("size"),
        createdAt = runCatching { Instant.parse(json.optString("createdAt")).toEpochMilli() }.getOrDefault(0L),
        oopbotVersion = creatorVersion(json),
        error = HostText.field(json, "error"),
        credentialsBoundState = bound.first,
        credentialsBoundDegraded = bound.second,
        versionDegraded = json.has("oopbotVersion") && creatorVersion(json) == null &&
          json.opt("oopbotVersion") != JSONObject.NULL,
      )
    }

    /** Creator version validated by the same plain pattern; foreign text never forwards verbatim. */
    private fun creatorVersion(json: JSONObject): String? =
      EngineVersionReport.validatedVersion(json.opt("oopbotVersion"))

    private fun boundState(json: JSONObject): Pair<BackupCredentialsBoundState, Boolean> =
      if (!json.has("credentialsBoundState")) {
        BackupCredentialsBoundState.ABSENT_LEGACY to false
      } else {
        when (json.opt("credentialsBoundState")) {
          "known" -> BackupCredentialsBoundState.KNOWN to false
          "unknown_legacy" -> BackupCredentialsBoundState.UNKNOWN_LEGACY to false
          "unreadable" -> BackupCredentialsBoundState.UNREADABLE to false
          else -> BackupCredentialsBoundState.UNREADABLE to true
        }
      }
  }
}

/**
 * The backups folder, the backups in it (newest first), held staging lines needing attention, and the
 * serving engine's version state captured from the list channel's hello (D3).
 */
internal data class Backups(
  val dir: String,
  val backups: List<BackupInfo>,
  val stagingHold: List<String> = emptyList(),
  val engineVersion: EngineVersionReport,
)

/**
 * One engine session file; times are epoch milliseconds. [cwdExists] is false once its workspace folder is gone.
 * [subagents] counts the transcripts of the subagents the chat ran, which are kept, archived and deleted with it.
 */
internal data class SessionInfo(
  val path: String,
  val id: String,
  val cwd: String,
  val cwdExists: Boolean,
  val name: String?,
  val created: Long,
  val modified: Long,
  val messageCount: Int,
  val firstMessage: String,
  val subagents: Int = 0,
  /** The remote folder a stand-in [cwd] names; null for a chat in a folder on the phone. */
  val remote: RemotePath? = null,
) {
  companion object {
    fun from(json: JSONObject) = SessionInfo(
      path = json.getString("path"),
      id = json.optString("id"),
      cwd = json.optString("cwd"),
      cwdExists = json.optBoolean("cwdExists", true),
      name = json.opt("name") as? String,
      created = json.optLong("created"),
      modified = json.optLong("modified"),
      messageCount = json.optInt("messageCount"),
      firstMessage = json.optString("firstMessage"),
      subagents = json.optInt("subagents"),
      remote = RemotePath.from(json.optJSONObject("remote")),
    )
  }
}

/**
 * One subagent transcript of a chat, from the host's `subagent_sessions` mode: the file at [path], started by the
 * chat's `subagent` tool call [toolCallId] for its [agent] and [description]. Times are epoch milliseconds.
 */
internal data class SubagentSession(
  val path: String,
  val toolCallId: String,
  val agent: String,
  val description: String,
  val created: Long,
  val modified: Long,
  val messageCount: Int,
) {
  companion object {
    fun from(json: JSONObject) = SubagentSession(
      path = json.getString("path"),
      toolCallId = json.optString("toolCallId"),
      agent = json.optString("agent"),
      description = json.optString("description"),
      created = json.optLong("created"),
      modified = json.optLong("modified"),
      messageCount = json.optInt("messageCount"),
    )
  }
}

/**
 * A provider the engine ships that OOPBoT connects (`BUILTIN_PROVIDERS` in the host). [type] is the
 * configured credential type, `oauth` or `api_key`, if any. [models] are every model the engine offers for
 * it with `models.json` overrides applied; [extraIds] are the ones `models.json` adds. [enabled]
 * lists the ids settings.json `enabledModels` shows, or is null when that list is empty and every
 * model shows.
 */
internal data class BuiltinProvider(
  val id: String,
  val name: String,
  val configured: Boolean,
  val type: String?,
  val models: List<ModelConfig> = emptyList(),
  val extraIds: List<String> = emptyList(),
  val enabled: List<String>? = null,
)

/** An entry of `models.json` `providers`, with the model fields OOPBoT edits. */
internal data class CustomProvider(
  val id: String,
  val baseUrl: String,
  val api: String,
  val apiKey: String,
  val models: List<ModelConfig>,
)

internal data class AuthStatus(
  val builtin: List<BuiltinProvider>,
  val custom: List<CustomProvider>,
  /** Set when `models.json` exists but could not be loaded. */
  val modelsError: HostText?,
  /** Set when settings.json exists but could not be loaded. */
  val settingsError: HostText? = null,
  /** `provider/id` of every model `enabledModels` shows; null when every model shows. */
  val scope: Set<String>? = null,
  /** Names of the npm packages in OOPBoT's global settings, if any. */
  val npmPackages: Set<String> = emptySet(),
) {
  val anyConfigured: Boolean get() = custom.isNotEmpty() || builtin.any { it.configured }

  companion object {
    fun from(json: JSONObject) = AuthStatus(
      builtin = json.optJSONArray("builtin").objects().map {
        BuiltinProvider(
          id = it.getString("id"),
          name = it.optString("name", it.getString("id")),
          configured = it.optBoolean("configured"),
          type = it.opt("type") as? String,
          models = it.optJSONArray("models").objects().map(ModelConfig::from),
          extraIds = it.optJSONArray("extraIds").strings(),
          enabled = it.optJSONArray("enabled")?.strings(),
        )
      },
      custom = json.optJSONArray("custom").objects().map {
        CustomProvider(
          id = it.getString("id"),
          baseUrl = it.optString("baseUrl"),
          api = it.optString("api"),
          apiKey = it.optString("apiKey"),
          models = it.optJSONArray("models").objects().map(ModelConfig::from),
        )
      },
      modelsError = HostText.field(json, "modelsError"),
      settingsError = HostText.field(json, "settingsError"),
      scope = json.optJSONArray("scope")?.strings()?.toSet(),
      npmPackages = json.optJSONArray("npmPackages").strings().toSet(),
    )
  }
}

/** `provider_save` params. */
internal data class ProviderConfig(
  val id: String,
  val baseUrl: String,
  val api: String,
  val apiKey: String,
  val models: List<ModelConfig>,
) {
  fun toJson(): JSONObject = JSONObject()
    .put("id", id)
    .put("baseUrl", baseUrl)
    .put("api", api)
    .put("apiKey", apiKey)
    .put("models", JSONArray(models.map(ModelConfig::toJson)))

  companion object {
    const val API_COMPLETIONS = "openai-completions"
    const val API_RESPONSES = "openai-responses"
  }
}

/**
 * Receives a `login` flow's events and prompts. Callbacks run on the collecting coroutine and must
 * not block; answer prompts later through [AuthReply].
 */
internal interface LoginUi {
  /** An engine `AuthEvent`: `auth_url`, `device_code`, `info`, `progress`, … */
  fun onEvent(event: JSONObject)

  /** An engine `AuthPrompt` (`type`, `message`, optional `placeholder` and `options`). */
  fun onPrompt(prompt: JSONObject, reply: AuthReply)

  /** The engine no longer needs the prompt [id] (for example the browser redirect won the race). */
  fun onPromptDismiss(id: Long)
}

/** Answers exactly one auth prompt over its login channel. */
internal class AuthReply(private val channel: HostChannel, val id: Long) {
  /** False when the login already ended; the login call reports why. */
  suspend fun answer(value: String): Boolean = send(
    JSONObject().put("type", HostProtocol.AUTH_RESPONSE).put("id", id).put("value", value),
  )

  suspend fun cancel(): Boolean = send(JSONObject().put("type", HostProtocol.AUTH_CANCEL).put("id", id))

  private suspend fun send(message: JSONObject): Boolean = try {
    channel.send(message)
    true
  } catch (_: IOException) {
    false
  }
}

/** Status of an external CLI agent engine (ACP) reported by the host's `engine_list` utility op. */
internal data class ExternalEngineInfo(
  val id: String,
  val selector: String,
  val displayName: String,
  val subtitle: String,
  val protocol: String,
  val githubRepo: String,
  val installed: Boolean,
  val installedVersion: String?,
  val command: String?,
  val requiresTermuxGlibc: Boolean,
  val glibcReady: Boolean,
  val authenticated: Boolean,
) {
  companion object {
    fun from(json: JSONObject) = ExternalEngineInfo(
      id = json.getString("id"),
      selector = json.optString("selector", "acp:${json.getString("id")}"),
      displayName = json.optString("displayName", json.getString("id")),
      subtitle = json.optString("subtitle"),
      protocol = json.optString("protocol", "acp"),
      githubRepo = json.optString("githubRepo"),
      installed = json.optBoolean("installed"),
      installedVersion = (json.opt("installedVersion") as? String)?.takeIf { it.isNotEmpty() },
      command = (json.opt("command") as? String)?.takeIf { it.isNotEmpty() },
      requiresTermuxGlibc = json.optBoolean("requiresTermuxGlibc"),
      glibcReady = json.optBoolean("glibcReady", true),
      authenticated = json.optBoolean("authenticated"),
    )
  }
}

internal fun JSONArray?.objects(): List<JSONObject> =
  if (this == null) emptyList() else List(length()) { getJSONObject(it) }

internal fun JSONArray?.strings(): List<String> = if (this == null) emptyList() else List(length()) { getString(it) }
