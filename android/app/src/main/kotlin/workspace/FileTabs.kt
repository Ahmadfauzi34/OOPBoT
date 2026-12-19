package app.oopbot.workspace

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.oopbot.core.model.Pane
import app.oopbot.core.model.folderKey
import app.oopbot.host.FileContent
import app.oopbot.host.FileError
import app.oopbot.host.FileHost
import app.oopbot.host.FilesRootKind
import app.oopbot.host.HostRejected
import java.io.IOException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

internal sealed interface FileState {
  data object Loading : FileState

  data class Loaded(val content: FileContent) : FileState

  /** [code] names a failed connection to a remote workspace's host, such as `remote_not_connected`. */
  data class Failed(val message: String, val code: String? = null) : FileState
}

/** One open file of the workspace folder [cwd], at the workspace-relative [path], which [read] reads from the host. */
internal class FileTab(
  val id: Int,
  val cwd: String,
  val path: String,
  val kind: FilesRootKind = FilesRootKind.Workspace,
  private val read: suspend (cwd: String, kind: FilesRootKind, path: String) -> FileContent,
) {
  private val stateFlow = MutableStateFlow<FileState>(FileState.Loading)

  val name: String get() = path.substringAfterLast('/')

  /** The folder holding the file, relative to the workspace; empty at its top. */
  val folder: String get() = path.substringBeforeLast('/', "")

  val state: StateFlow<FileState> = stateFlow.asStateFlow()

  /** Whether a markdown file shows rendered rather than as its source; Paseo opens markdown rendered. */
  var showsPreview by mutableStateOf(true)

  /** Reads the file again, since the engine may have changed it; what was read before stays shown until then. */
  suspend fun reload() {
    stateFlow.value = try {
      FileState.Loaded(read(cwd, kind, path))
    } catch (error: HostRejected) {
      FileState.Failed(error.error)
    } catch (error: FileError) {
      FileState.Failed(error.message, error.code)
    } catch (error: IOException) {
      FileState.Failed(error.message.orEmpty())
    }
  }
}

/**
 * Opens files, which belong to a folder rather than a chat, like terminals: every chat in a folder shows the same ones.
 * A file has at most one tab per folder. [tabs] holds and closes them. Main-thread confined.
 */
internal class FileTabRegistry(private val files: FileHost, private val tabs: OpenTabs) {
  private var nextId = 1

  /**
   * Shows [path]'s tab in the folder [cwd] in [pane], opening one when the file has none. Returns false, showing
   * nothing, when the other pane shows the file.
   */
  fun open(pane: Pane, cwd: String, path: String, kind: FilesRootKind = FilesRootKind.Workspace): Boolean =
    tabs.show(pane, tabFor(cwd, path, kind))

  /** [path]'s tab in the folder [cwd]: the open one, else a new one, which isn't open until [OpenTabs] holds it. */
  fun tabFor(cwd: String, path: String, kind: FilesRootKind = FilesRootKind.Workspace): WorkspaceTab {
    val folder = folderKey(cwd)
    return tabs.tabs.value.firstOrNull {
      it is WorkspaceTab.File && it.cwd == folder && it.file.path == path && it.file.kind == kind
    } ?: WorkspaceTab.File(FileTab(nextId++, folder, path, kind, files::read))
  }
}
