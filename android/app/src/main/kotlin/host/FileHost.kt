package app.oopbot.host

import java.io.IOException
import java.util.Base64
import kotlinx.coroutines.CoroutineScope
import org.json.JSONObject

/** One entry of a workspace folder. [path] is relative to the workspace, `/`-separated; [modified] in epoch millis. */
internal data class FileEntry(
  val name: String,
  val path: String,
  val isDirectory: Boolean,
  val size: Long,
  val modified: Long,
)

/** A workspace file as the `files` host read it. */
internal sealed interface FileContent {
  val size: Long

  class Text(val text: String, override val size: Long) : FileContent

  class Image(val bytes: ByteArray, override val size: Long) : FileContent

  class Binary(override val size: Long) : FileContent

  class TooLarge(override val size: Long) : FileContent
}

/**
 * The `files` host ran the request and couldn't do it; [message] says why, for the user, in the app's language.
 * [code] is the files host's machine code for the failure (`files_gone`, ...); it is null when no code came back
 * with the failure.
 */
internal class FileError(private val reason: HostText, val code: String? = null) : IOException() {
  override val message: String get() = reason.resolve()
}

/**
 * Which root a files request browses, as the engine's allowlist spells it: the chat's [Workspace], whose
 * path the client sends, or Termux's [Home], which the engine resolves from its own `$HOME` — the client
 * sends no path for it, and the engine refuses one.
 */
internal enum class FilesRootKind(val wire: String) { Workspace("workspace"), Home("home") }

/** A root's folders as the file explorer lists and adds to them. [root] is the workspace path, unused for home. */
internal interface WorkspaceFolders {
  /** The entries of folder [path] in [root] of [kind], folders first; hidden ones included. */
  suspend fun list(root: String, kind: FilesRootKind, path: String): List<FileEntry>

  /** Creates folder [name] in folder [parent] of [root] of [kind]; returns its root-relative path. */
  suspend fun createFolder(root: String, kind: FilesRootKind, parent: String, name: String): String

  /** Creates empty file [name] in folder [parent]; refuses when the name is taken. Returns its path. */
  suspend fun createFile(root: String, kind: FilesRootKind, parent: String, name: String): String

  /** Renames the entry at [path] to [name] in the same folder; refuses overwrite and links. Returns its path. */
  suspend fun rename(root: String, kind: FilesRootKind, path: String, name: String): String
}

/**
 * Workspace files through one long-lived `files` host shared by every workspace, so expanding a folder or opening a
 * file doesn't pay for starting Termux each time. The host starts with the first request and ends once none has come
 * for [IDLE_MILLIS]. Requests run concurrently, matched to their replies by id. [isRemote] tells a remote workspace's
 * stand-in, whose requests wait longer. Main-thread confined.
 */
internal class FileHost(
  hostClient: HostClient,
  scope: CoroutineScope,
  private val isRemote: (root: String) -> Boolean = { false },
) : WorkspaceFolders {
  private val host = SharedHost(scope, IDLE_MILLIS, hostClient::openFiles)

  override suspend fun list(root: String, kind: FilesRootKind, path: String): List<FileEntry> {
    val reply = request(message(LIST, root, kind).put("path", path), listTimeout(root, kind))
    return reply.optJSONArray("entries").objects().map {
      FileEntry(
        name = it.optString("name"),
        path = it.optString("path"),
        isDirectory = it.optString("kind") == "directory",
        size = it.optLong("size"),
        modified = it.optLong("modified"),
      )
    }
  }

  suspend fun read(root: String, path: String): FileContent = read(root, FilesRootKind.Workspace, path)

  suspend fun read(root: String, kind: FilesRootKind, path: String): FileContent {
    val timeout = if (kind == FilesRootKind.Workspace && isRemote(root)) {
      REMOTE_READ_TIMEOUT_MILLIS
    } else {
      READ_TIMEOUT_MILLIS
    }
    val reply = request(message(READ, root, kind).put("path", path), timeout)
    val size = reply.optLong("size")
    return when (reply.optString("kind")) {
      "text" -> FileContent.Text(reply.optString("content"), size)
      "image" -> FileContent.Image(Base64.getDecoder().decode(reply.optString("content")), size)
      "too_large" -> FileContent.TooLarge(size)
      else -> FileContent.Binary(size)
    }
  }

  override suspend fun createFolder(root: String, kind: FilesRootKind, parent: String, name: String): String {
    val message = message(MKDIR, root, kind).put("path", parent).put("name", name)
    return request(message, listTimeout(root, kind)).optString("path")
  }

  override suspend fun createFile(root: String, kind: FilesRootKind, parent: String, name: String): String {
    val message = message(CREATE, root, kind).put("path", parent).put("name", name)
    return request(message, listTimeout(root, kind)).optString("path")
  }

  override suspend fun rename(root: String, kind: FilesRootKind, path: String, name: String): String {
    val message = message(RENAME, root, kind).put("path", path).put("name", name)
    return request(message, listTimeout(root, kind)).optString("path")
  }

  /**
   * One request's root fields. Home sends no path — the engine resolves its own `$HOME` — and a remote
   * workspace refuses home outright: its engine's home is another machine's, not this Termux's.
   */
  private fun message(type: String, root: String, kind: FilesRootKind): JSONObject {
    require(kind == FilesRootKind.Workspace || !isRemote(root)) { "Home isn't available for a remote workspace." }
    val message = JSONObject().put("type", type).put("rootKind", kind.wire)
    if (kind == FilesRootKind.Workspace) message.put("root", root)
    return message
  }

  private fun listTimeout(root: String, kind: FilesRootKind) =
    if (kind == FilesRootKind.Workspace && isRemote(root)) REMOTE_LIST_TIMEOUT_MILLIS else LIST_TIMEOUT_MILLIS

  private suspend fun request(message: JSONObject, timeoutMillis: Long): JSONObject {
    val reply = host.request(message, timeoutMillis)
    HostText.field(reply, "error")?.let {
      throw FileError(it, (reply.opt("errorCode") as? String)?.takeIf(String::isNotEmpty))
    }
    return reply
  }

  private companion object {
    const val LIST = "oopbot_files_list"
    const val READ = "oopbot_files_read"
    const val MKDIR = "oopbot_files_mkdir"
    const val CREATE = "oopbot_files_create"
    const val RENAME = "oopbot_files_rename"
    const val LIST_TIMEOUT_MILLIS = 15_000L

    /** A 2 MiB text file or 8 MiB image crosses Termux's socket as one JSON line. */
    const val READ_TIMEOUT_MILLIS = 30_000L

    /**
     * Past the host's own limits for a remote workspace, so the user sees why its host can't be reached: `ssh`'s
     * 15-second connect timeout, or 20 seconds of silence plus a 5-second check on a connection that went dead.
     */
    const val REMOTE_LIST_TIMEOUT_MILLIS = 45_000L

    /** As [REMOTE_LIST_TIMEOUT_MILLIS], with time for an 8 MiB image over the network. */
    const val REMOTE_READ_TIMEOUT_MILLIS = 90_000L

    /** Long enough that browsing and reading files in a sitting reuses one host. */
    const val IDLE_MILLIS = 120_000L
  }
}
