package app.oopbot.ui.files

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.core.content.FileProvider
import app.oopbot.R
import app.oopbot.host.FileEntry
import app.oopbot.host.UPLOAD_LIMIT_BYTES
import app.oopbot.ui.theme.OopbotTokens
import java.io.File
import java.io.FileOutputStream
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** A running transfer's progress: [name], bytes [done] of [total] (0 when the size is unknown). */
internal class TransferProgress(val name: String, val done: Long, val total: Long)

/**
 * Leaving and entering Android from the Files tree: share/open-with stream the file chunk by chunk
 * into the app cache and hand it to another app through a [FileProvider] uri; download writes it to
 * a SAF document the user picks; upload reads a SAF document into a folder of the root, bounded at
 * 32 MiB. One transfer at a time, with progress and cancel; failures report through [report].
 */
internal class FileTransfer(
  private val state: FileExplorerState,
  private val scope: CoroutineScope,
  private val report: (String?) -> Unit,
) {
  var progress by mutableStateOf<TransferProgress?>(null)
    private set
  private var job: Job? = null

  /** The entry a SAF create-document result will download, and the folder an open-document uploads into. */
  var pendingDownload: FileEntry? = null
  var pendingUploadParent: String = ROOT_FOLDER

  fun cancel() {
    job?.cancel()
  }

  /** Streams [entry] to the cache, then shares it ([share]) or opens it with another app. */
  fun shareOrOpen(context: Context, entry: FileEntry, share: Boolean) {
    if (job?.isActive == true) return
    job = scope.launch {
      // A unique folder per share: the FileProvider uri names the path, so reusing
      // cache/shared/<name> would let an earlier recipient's grant read a later
      // same-named file shared to someone else.
      val file = shareCacheFile(context.cacheDir, entry.name)
      val failed = try {
        withContext(Dispatchers.IO) {
          FileOutputStream(file).use { out ->
            state.download(entry, out::write) { done, total ->
              progress = TransferProgress(entry.name, done, total)
            }
          }
        }
      } finally {
        progress = null
      }
      if (failed != null) {
        report(failed)
        return@launch
      }
      val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)
      val mime = mimeOf(entry.name)
      val intent = if (share) {
        Intent(Intent.ACTION_SEND)
          .setType(mime)
          .putExtra(Intent.EXTRA_STREAM, uri)
          .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
      } else {
        Intent(Intent.ACTION_VIEW)
          .setDataAndType(uri, mime)
          .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
      }
      runCatching { context.startActivity(Intent.createChooser(intent, entry.name)) }
        .onFailure { report(it.message) }
    }
  }

  /** Streams [entry] into the SAF document at [uri]. */
  fun downloadTo(context: Context, entry: FileEntry, uri: Uri) {
    if (job?.isActive == true) return
    job = scope.launch {
      val failed = try {
        withContext(Dispatchers.IO) {
          val out = context.contentResolver.openOutputStream(uri)
          if (out == null) {
            "Couldn't open that document."
          } else {
            out.use { stream ->
              state.download(entry, stream::write) { done, total ->
                progress = TransferProgress(entry.name, done, total)
              }
            }
          }
        }
      } finally {
        progress = null
      }
      report(failed)
    }
  }

  /** Uploads the SAF document at [uri] into [parent] of the root, under its display name. */
  fun uploadFrom(context: Context, parent: String, uri: Uri) {
    if (job?.isActive == true) return
    job = scope.launch {
      val (name, size) = documentNameSize(context, uri)
      if (size > UPLOAD_LIMIT_BYTES) {
        report("Uploads are limited to 32 MiB.")
        return@launch
      }
      val failed = try {
        withContext(Dispatchers.IO) {
          val input = context.contentResolver.openInputStream(uri)
          if (input == null) {
            "Couldn't open that document."
          } else {
            input.use { stream ->
              // readNBytes answers EOF with an empty array, not null; say so in the
              // upload contract's own terms (null at the end).
              val read = { stream.readNBytes(CHUNK_READ).takeIf { it.isNotEmpty() } }
              state.upload(parent, name, size, read = read) { done, total ->
                progress = TransferProgress(name, done, total)
              }
            }
          }
        }
      } finally {
        progress = null
      }
      report(failed)
    }
  }

  private fun documentNameSize(context: Context, uri: Uri): Pair<String, Long> {
    var name = "upload"
    var size = 0L
    context.contentResolver.query(uri, null, null, null, null)?.use { cursor ->
      if (cursor.moveToFirst()) {
        val nameAt = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
        val sizeAt = cursor.getColumnIndex(OpenableColumns.SIZE)
        if (nameAt >= 0) cursor.getString(nameAt)?.let { name = it.replace('/', '_') }
        if (sizeAt >= 0 && !cursor.isNull(sizeAt)) size = cursor.getLong(sizeAt)
      }
    }
    return name to size
  }

  private companion object {
    const val CHUNK_READ = 512 * 1024
  }
}

/**
 * The cache file one share streams into: a folder unique to this share under `shared/`, so its
 * FileProvider uri is never an earlier share's uri. Creating it also sweeps share folders older
 * than a day, so copies don't accumulate without bound.
 */
internal fun shareCacheFile(cacheDir: File, name: String, now: Long = System.currentTimeMillis()): File {
  val shared = File(cacheDir, "shared").apply { mkdirs() }
  sweepSharedCache(shared, now)
  val dir = File(shared, "$now-${(0..999999).random()}").apply { mkdirs() }
  return File(dir, name.replace('/', '_'))
}

/** Deletes share folders (and legacy loose files) in [shared] last touched over a day before [now]. */
internal fun sweepSharedCache(shared: File, now: Long) {
  shared.listFiles()?.forEach { entry ->
    if (now - entry.lastModified() > SHARE_CACHE_MAX_AGE_MS) entry.deleteRecursively()
  }
}

private const val SHARE_CACHE_MAX_AGE_MS = 24L * 60 * 60 * 1000

private fun mimeOf(name: String): String {
  val extension = name.substringAfterLast('.', "").lowercase()
  return MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension) ?: "*/*"
}

/**
 * The transfer actions for [state]'s tree, with the SAF launchers registered here: download asks
 * where, upload asks what. The returned holder also carries the running transfer's progress.
 */
@Composable
internal fun rememberFileTransfer(
  state: FileExplorerState,
  scope: CoroutineScope,
  report: (String?) -> Unit,
): Pair<FileTransfer, TransferActions> {
  val context = LocalContext.current
  val transfer = remember(state) { FileTransfer(state, scope, report) }
  val createDocument = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("*/*")) { uri ->
    val entry = transfer.pendingDownload
    transfer.pendingDownload = null
    if (uri != null && entry != null) transfer.downloadTo(context, entry, uri)
  }
  val openDocument = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
    if (uri != null) transfer.uploadFrom(context, transfer.pendingUploadParent, uri)
  }
  val actions = TransferActions(
    onShare = { entry -> transfer.shareOrOpen(context, entry, share = true) },
    onOpenWith = { entry -> transfer.shareOrOpen(context, entry, share = false) },
    onDownload = { entry ->
      transfer.pendingDownload = entry
      createDocument.launch(entry.name)
    },
    onUploadHere = { entry ->
      transfer.pendingUploadParent = newFolderParent(entry)
      openDocument.launch(arrayOf("*/*"))
    },
  )
  return transfer to actions
}

/** [progress] as a person reads it: name, percent, and sizes — a bare bar says nothing about speed. */
internal fun transferProgressLabel(progress: TransferProgress): String {
  if (progress.total <= 0) return "${progress.name} — ${formatSize(progress.done)}"
  val percent = (progress.done * 100 / progress.total).coerceIn(0, 100)
  return "${progress.name} — $percent% (${formatSize(progress.done)} of ${formatSize(progress.total)})"
}

/** The running transfer's progress bar with cancel, while one runs. */
@Composable
internal fun TransferBar(transfer: FileTransfer) {
  val progress = transfer.progress ?: return
  Column(modifier = Modifier.fillMaxWidth().padding(horizontal = OopbotTokens.Spacing.s12)) {
    BarRow {
      BarText(transferProgressLabel(progress))
      BarAction(stringResource(R.string.files_cancel)) { transfer.cancel() }
    }
    if (progress.total > 0) {
      LinearProgressIndicator(
        progress = { (progress.done.toFloat() / progress.total).coerceIn(0f, 1f) },
        modifier = Modifier.fillMaxWidth(),
      )
    } else {
      LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
    }
  }
}
