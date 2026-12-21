package app.oopbot.ui.files

import app.oopbot.host.FileEntry
import app.oopbot.host.UPLOAD_LIMIT_BYTES
import app.oopbot.host.UploadPart
import app.oopbot.host.UploadTarget

/**
 * Streams [entry] out of the root chunk by chunk into [write] (a SAF document or a cache file the
 * caller owns), reporting bytes done of the file's size; returns why it couldn't. Cancellation
 * propagates, so the caller's cancel button stops between chunks.
 */
internal suspend fun FileExplorerState.download(
  entry: FileEntry,
  write: (ByteArray) -> Unit,
  onProgress: (done: Long, total: Long) -> Unit = { _, _ -> },
): String? {
  var offset = 0L
  while (true) {
    var chunk: app.oopbot.host.FileChunk? = null
    val failed = attempt { chunk = files.readChunk(root, kind, entry.path, offset) }
    if (failed != null) return settle(failed)
    val landed = chunk ?: return null
    if (landed.bytes.isNotEmpty()) write(landed.bytes)
    offset += landed.bytes.size
    onProgress(offset, landed.size)
    if (landed.eof) return null
    if (landed.bytes.isEmpty()) return settle(FileExplorerState.Failure("The file stopped arriving.", code = null))
  }
}

/**
 * Uploads [name] into [parent] from [read], which hands over the next chunk or null at the end — a
 * short chunk is not the end (a SAF stream may return one mid-file), so the final chunk is known by
 * looking one chunk ahead. An empty chunk also reads as the end: a source answering EOF with an
 * empty array instead of null once sent empty non-final chunks at 100% forever, the file never
 * landing. [total] is the source's size when
 * known, refused past
 * [UPLOAD_LIMIT_BYTES] before a byte moves. The engine renames into place on the final chunk,
 * refusing overwrite; any failure or cancellation aborts the engine-side temp. Returns why it
 * couldn't.
 */
internal suspend fun FileExplorerState.upload(
  parent: String,
  name: String,
  total: Long,
  read: () -> ByteArray?,
  onProgress: (done: Long, total: Long) -> Unit = { _, _ -> },
): String? {
  if (total > UPLOAD_LIMIT_BYTES) {
    return "Uploads are limited to 32 MiB."
  }
  val uploadId = "u${System.currentTimeMillis()}-${(0..999999).random()}"
  var offset = 0L
  // EOF is null or empty, whichever the source speaks; normalize once here so
  // no adapter can hang the lookahead below by answering EOF the other way.
  val nextChunk = { read()?.takeIf { it.isNotEmpty() } }
  try {
    var pending = nextChunk()
    while (true) {
      val next = if (pending == null) null else nextChunk()
      val chunk = pending ?: ByteArray(0)
      if (offset + chunk.size > UPLOAD_LIMIT_BYTES) {
        // The declared size was unknown (or lied): stop here instead of
        // sending a chunk the engine would refuse past the cap anyway.
        abortUpload(parent, name, uploadId)
        return "Uploads are limited to 32 MiB."
      }
      val part = UploadPart(UploadTarget(parent, name, uploadId), offset, chunk, final = next == null)
      val failed = attempt { files.uploadChunk(root, kind, part) }
      if (failed != null) {
        abortUpload(parent, name, uploadId)
        return settle(failed)
      }
      offset += chunk.size
      onProgress(offset, total)
      if (next == null) break
      pending = next
    }
  } catch (cancelled: kotlinx.coroutines.CancellationException) {
    abortUpload(parent, name, uploadId)
    throw cancelled
  }
  if (parent != ROOT_FOLDER) expanded += parent
  refresh()
  return null
}

private suspend fun FileExplorerState.abortUpload(parent: String, name: String, uploadId: String) {
  // NonCancellable: on the cancellation path this runs in a cancelled scope, and a plain
  // suspend call would die at its first suspension point, orphaning the engine-side temp.
  kotlinx.coroutines.withContext(kotlinx.coroutines.NonCancellable) {
    val part = UploadPart(UploadTarget(parent, name, uploadId), 0, ByteArray(0), final = false, abort = true)
    attempt { files.uploadChunk(root, kind, part) }
  }
}
