package app.oopbot.host

import java.io.IOException
import java.util.Base64
import kotlinx.coroutines.CoroutineScope
import org.json.JSONArray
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

  /** [hash] is the content hash the editor carries back on save, so an agent edit meanwhile conflicts. */
  class Text(val text: String, override val size: Long, val hash: String = "") : FileContent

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
 * path the client sends, OOPBoT's own home [Oopbot] (`~/.oopbot`), Termux's [Home], which the engine
 * resolves from its own `$HOME`, or Android's [Shared] storage (`/sdcard`), which the engine resolves
 * itself too — the client sends no path for any of those three, and the engine refuses one.
 */
internal enum class FilesRootKind(val wire: String) {
  Workspace("workspace"),
  Oopbot("oopbot"),
  Home("home"),
  Shared("shared"),
}

/** How a files search matches: by entry [Name], or by text [Content] inside files. */
internal enum class SearchMode(val wire: String) { Name("name"), Content("content") }

/** One search hit: root-relative [path]; content hits carry the first matching [line] and its [snippet]. */
internal data class SearchHit(
  val name: String,
  val path: String,
  val isDirectory: Boolean,
  val line: Int? = null,
  val snippet: String? = null,
)

/** A search's [hits]; [truncated] when the engine's result/visit/time bound stopped the walk early. */
internal class SearchResults(val hits: List<SearchHit>, val truncated: Boolean)

/** One chunk of a file leaving its root: [bytes] at [offset], the file's [size], and whether it ends there. */
internal class FileChunk(val bytes: ByteArray, val offset: Long, val size: Long, val eof: Boolean)

/** One batch entry's outcome: [path] succeeded, or [error] says why not, in the app's language. */
internal data class BatchResult(val path: String, val ok: Boolean, val error: String? = null)

/** One trashed entry: where it came from ([originalPath], root-relative) and when it was deleted. */
internal data class TrashEntry(
  val id: String,
  val name: String,
  val originalPath: String,
  val isDirectory: Boolean,
  val deletedAt: Long,
)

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

  /** Moves [paths] into the root's trash; per-entry results, one failure never stops the batch. */
  suspend fun trash(root: String, kind: FilesRootKind, paths: List<String>): List<BatchResult>

  /** The root's trash entries, newest first. */
  suspend fun trashList(root: String, kind: FilesRootKind): List<TrashEntry>

  /** Restores trash [ids] to their origins; an occupied origin fails per entry, never overwrites. */
  suspend fun restore(root: String, kind: FilesRootKind, ids: List<String>): List<BatchResult>

  /** Permanently deletes trash [ids], or every entry when [all]. */
  suspend fun purge(root: String, kind: FilesRootKind, ids: List<String>, all: Boolean): List<BatchResult>

  /** Moves or copies [paths] into folder [dest] of the same root; refuses overwrite and into-itself. */
  suspend fun transfer(
    root: String,
    kind: FilesRootKind,
    paths: List<String>,
    dest: String,
    copy: Boolean,
  ): List<BatchResult>

  /** The chunk of the file at [path] from [offset], for download/share/open out of the root. */
  suspend fun readChunk(root: String, kind: FilesRootKind, path: String, offset: Long): FileChunk

  /** One sequential [UploadPart] of an upload; returns the bytes the engine holds. */
  suspend fun uploadChunk(root: String, kind: FilesRootKind, part: UploadPart): Long
}

/** Name/content substring search under a root, bounded by the engine; see [SearchResults]. */
internal interface FilesSearch {
  suspend fun search(root: String, kind: FilesRootKind, query: String, mode: SearchMode): SearchResults
}

/** Where an upload lands: [name] in folder [parent], under client-chosen [uploadId]. */
internal class UploadTarget(val parent: String, val name: String, val uploadId: String)

/**
 * One chunk of an upload to [target]: [offset] must be what the engine already holds, [final] renames
 * it into place refusing overwrite, [abort] drops it. Uploads are bounded at [UPLOAD_LIMIT_BYTES].
 */
internal class UploadPart(
  val target: UploadTarget,
  val offset: Long,
  val bytes: ByteArray,
  val final: Boolean,
  val abort: Boolean = false,
)

/** The upload bound, decided before tahap 4 (grill condition 7): 32 MiB, in [CHUNK_BYTES] chunks. */
internal const val UPLOAD_LIMIT_BYTES = 32L * 1024 * 1024

/** One download/upload chunk's raw size; the engine caps it at the same bound. */
internal const val CHUNK_BYTES = 512 * 1024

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
) : WorkspaceFolders,
  FilesSearch {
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
      "text" -> FileContent.Text(reply.optString("content"), size, reply.optString("hash"))
      "image" -> FileContent.Image(Base64.getDecoder().decode(reply.optString("content")), size)
      "too_large" -> FileContent.TooLarge(size)
      else -> FileContent.Binary(size)
    }
  }

  /**
   * Saves [content] over the text file at [path], carrying the [baseHash] its read returned: a file that
   * changed since (the agent wrote) fails with code `files_conflict` unless [force], the user's overwrite
   * choice in the conflict dialog. Returns the saved content's hash.
   */
  suspend fun write(
    root: String,
    kind: FilesRootKind,
    path: String,
    content: String,
    baseHash: String,
    force: Boolean = false,
  ): String {
    val message = message(WRITE, root, kind)
      .put("path", path)
      .put("content", content)
      .put("baseHash", baseHash)
      .put("force", force)
    return request(message, READ_TIMEOUT_MILLIS).optString("hash")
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

  override suspend fun trash(root: String, kind: FilesRootKind, paths: List<String>): List<BatchResult> =
    batch(message(TRASH, root, kind).put("paths", JSONArray(paths)), root, kind)

  override suspend fun trashList(root: String, kind: FilesRootKind): List<TrashEntry> {
    val reply = request(message(TRASH_LIST, root, kind), listTimeout(root, kind))
    return reply.optJSONArray("entries").objects().map {
      TrashEntry(
        id = it.optString("id"),
        name = it.optString("name"),
        originalPath = it.optString("originalPath"),
        isDirectory = it.optBoolean("isDirectory"),
        deletedAt = it.optLong("deletedAt"),
      )
    }
  }

  override suspend fun restore(root: String, kind: FilesRootKind, ids: List<String>): List<BatchResult> =
    batch(message(RESTORE, root, kind).put("ids", JSONArray(ids)), root, kind)

  override suspend fun purge(root: String, kind: FilesRootKind, ids: List<String>, all: Boolean) =
    batch(message(PURGE, root, kind).put("ids", JSONArray(ids)).put("all", all), root, kind)

  override suspend fun transfer(
    root: String,
    kind: FilesRootKind,
    paths: List<String>,
    dest: String,
    copy: Boolean,
  ): List<BatchResult> = batch(
    message(if (copy) COPY else MOVE, root, kind).put("paths", JSONArray(paths)).put("dest", dest),
    root,
    kind,
  )

  override suspend fun readChunk(root: String, kind: FilesRootKind, path: String, offset: Long): FileChunk {
    val message = message(READ_CHUNK, root, kind).put("path", path).put("offset", offset).put("limit", CHUNK_BYTES)
    val reply = request(message, listTimeout(root, kind))
    return FileChunk(
      bytes = Base64.getDecoder().decode(reply.optString("content")),
      offset = reply.optLong("offset"),
      size = reply.optLong("size"),
      eof = reply.optBoolean("eof"),
    )
  }

  override suspend fun uploadChunk(root: String, kind: FilesRootKind, part: UploadPart): Long {
    val message = message(UPLOAD_CHUNK, root, kind)
      .put("path", part.target.parent)
      .put("name", part.target.name)
      .put("uploadId", part.target.uploadId)
      .put("offset", part.offset)
      .put("content", Base64.getEncoder().encodeToString(part.bytes))
      .put("final", part.final)
      .put("abort", part.abort)
    return request(message, listTimeout(root, kind)).optLong("received")
  }

  override suspend fun search(root: String, kind: FilesRootKind, query: String, mode: SearchMode): SearchResults {
    val message = message(SEARCH, root, kind).put("query", query).put("mode", mode.wire)
    // The engine bounds its own walk (5s); the client waits past it, and
    // past a remote workspace's connect, before calling it unreachable.
    val timeout = if (kind == FilesRootKind.Workspace && isRemote(root)) {
      REMOTE_LIST_TIMEOUT_MILLIS
    } else {
      SEARCH_TIMEOUT_MILLIS
    }
    val reply = request(message, timeout)
    val hits = reply.optJSONArray("results").objects().map {
      SearchHit(
        name = it.optString("name"),
        path = it.optString("path"),
        isDirectory = it.optString("kind") == "directory",
        line = it.optInt("line").takeIf { line -> line > 0 },
        snippet = it.optString("snippet").takeIf(String::isNotEmpty),
      )
    }
    return SearchResults(hits, reply.optBoolean("truncated"))
  }

  /** One batch request's per-entry results; a whole-request failure still throws as [request] does. */
  private suspend fun batch(message: JSONObject, root: String, kind: FilesRootKind): List<BatchResult> {
    val reply = request(message, listTimeout(root, kind))
    return reply.optJSONArray("results").objects().map {
      BatchResult(
        path = it.optString("path"),
        ok = it.optBoolean("ok"),
        error = HostText.field(it, "error")?.resolve(),
      )
    }
  }

  /**
   * One request's root fields. Home and shared send no path — the engine resolves its own `$HOME` and
   * `/sdcard` — and a remote workspace refuses both outright: its engine's home and storage are another
   * machine's, not this phone's.
   */
  private fun message(type: String, root: String, kind: FilesRootKind): JSONObject {
    require(kind == FilesRootKind.Workspace || !isRemote(root)) { "That root isn't available for a remote workspace." }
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
    const val WRITE = "oopbot_files_write"
    const val MKDIR = "oopbot_files_mkdir"
    const val CREATE = "oopbot_files_create"
    const val RENAME = "oopbot_files_rename"
    const val TRASH = "oopbot_files_trash"
    const val TRASH_LIST = "oopbot_files_trash_list"
    const val RESTORE = "oopbot_files_restore"
    const val PURGE = "oopbot_files_purge"
    const val MOVE = "oopbot_files_move"
    const val COPY = "oopbot_files_copy"
    const val READ_CHUNK = "oopbot_files_read_chunk"
    const val UPLOAD_CHUNK = "oopbot_files_upload_chunk"
    const val SEARCH = "oopbot_files_search"
    const val LIST_TIMEOUT_MILLIS = 15_000L
    const val SEARCH_TIMEOUT_MILLIS = 15_000L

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
