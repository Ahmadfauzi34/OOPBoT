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

/** How a save ended: written, refused because the file changed since it was read, or failed saying why. */
internal sealed interface SaveOutcome {
  data object Saved : SaveOutcome

  data object Conflict : SaveOutcome

  data class Failed(val message: String) : SaveOutcome
}

/** One open file of the workspace folder [cwd], at the workspace-relative [path], which [read] reads from the host. */
internal class FileTab(
  val id: Int,
  val cwd: String,
  val path: String,
  val kind: FilesRootKind = FilesRootKind.Workspace,
  private val write: suspend (
    cwd: String,
    kind: FilesRootKind,
    path: String,
    content: String,
    baseHash: String,
    force: Boolean,
  ) -> String = { _, _, _, _, _, _ -> error("not writable") },
  // Last, so a trailing lambda still binds to the read as it did before the editor.
  private val read: suspend (cwd: String, kind: FilesRootKind, path: String) -> FileContent,
) {
  private val stateFlow = MutableStateFlow<FileState>(FileState.Loading)

  val name: String get() = path.substringAfterLast('/')

  /** The folder holding the file, relative to the workspace; empty at its top. */
  val folder: String get() = path.substringBeforeLast('/', "")

  val state: StateFlow<FileState> = stateFlow.asStateFlow()

  /** Whether a markdown file shows rendered rather than as its source; Paseo opens markdown rendered. */
  var showsPreview by mutableStateOf(true)

  /** Whether the editor is open on this file; the draft survives switching tabs, so nothing is lost by leaving. */
  var editing by mutableStateOf(false)
    private set

  /** The editor's text, or null outside edit mode. */
  var draft by mutableStateOf<String?>(null)
    private set

  /** The content hash the draft was read at; a save carries it back so an agent edit meanwhile conflicts. */
  private var baseHash = ""

  var saving by mutableStateOf(false)
    private set

  /** The draft differs from what was read: closing the tab or discarding asks first. */
  val dirty: Boolean
    get() = editing && draft != null && draft != (stateFlow.value as? FileState.Loaded)
      ?.let { (it.content as? FileContent.Text)?.text }

  /** Opens the editor on the loaded text; only text at the read bound can be edited, never binary or image. */
  fun startEdit() {
    val text = (stateFlow.value as? FileState.Loaded)?.content as? FileContent.Text ?: return
    draft = text.text
    baseHash = text.hash
    editing = true
  }

  fun updateDraft(text: String) {
    if (editing) draft = text
  }

  /** Leaves edit mode, dropping the draft; the caller confirms first while [dirty]. */
  fun discardEdit() {
    editing = false
    draft = null
  }

  /**
   * Saves the draft. A file that changed since the read ends in [SaveOutcome.Conflict] with the draft kept,
   * for the overwrite-or-reload dialog; [force] is that dialog's overwrite. Success leaves edit mode with
   * the saved text shown.
   */
  suspend fun save(force: Boolean = false): SaveOutcome {
    val text = draft ?: return SaveOutcome.Failed("")
    if (saving) return SaveOutcome.Failed("")
    saving = true
    return try {
      val hash = write(cwd, kind, path, text, baseHash, force)
      stateFlow.value = FileState.Loaded(FileContent.Text(text, text.toByteArray().size.toLong(), hash))
      discardEdit()
      SaveOutcome.Saved
    } catch (error: FileError) {
      if (error.code == "files_conflict") SaveOutcome.Conflict else SaveOutcome.Failed(error.message)
    } catch (error: HostRejected) {
      SaveOutcome.Failed(error.error)
    } catch (error: IOException) {
      SaveOutcome.Failed(error.message.orEmpty())
    } finally {
      saving = false
    }
  }

  /**
   * Reads the file again, since the engine may have changed it; what was read before stays shown until then.
   * A dirty draft is never clobbered: the reload waits until the edit is saved or discarded, and the hash
   * check at save time is what catches the agent's change.
   */
  suspend fun reload() {
    if (dirty) return
    val loaded = try {
      FileState.Loaded(read(cwd, kind, path))
    } catch (error: HostRejected) {
      FileState.Failed(error.error)
    } catch (error: FileError) {
      FileState.Failed(error.message, error.code)
    } catch (error: IOException) {
      FileState.Failed(error.message.orEmpty())
    }
    stateFlow.value = loaded
    if (editing) {
      val text = (loaded as? FileState.Loaded)?.content as? FileContent.Text
      if (text == null) {
        discardEdit()
      } else {
        draft = text.text
        baseHash = text.hash
      }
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
    } ?: WorkspaceTab.File(FileTab(nextId++, folder, path, kind, files::write, files::read))
  }
}
