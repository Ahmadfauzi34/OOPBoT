package app.oopbot.workspace

import app.oopbot.core.model.Pane
import app.oopbot.core.model.folderKey
import app.oopbot.host.GitCommit
import app.oopbot.host.GitDiff
import app.oopbot.host.GitErrorCode
import app.oopbot.host.GitHostApi
import app.oopbot.host.GitReply
import app.oopbot.host.HostRejected
import app.oopbot.host.RemoteFailure
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

internal sealed interface CommitDiffState {
  data object Loading : CommitDiffState

  /** The diff as git gave it with whitespace changes left out or not, as [ignoreWhitespace] says. */
  class Loaded(val ignoreWhitespace: Boolean, val diff: GitDiff) : CommitDiffState

  /** Git can't find the commit any more. */
  data object NotFound : CommitDiffState

  /** [remote] is set when the workspace's remote host couldn't be reached. */
  class Failed(val message: String, val remote: RemoteFailure? = null) : CommitDiffState
}

/** One open commit of the workspace folder [cwd]: what it changed, read once, since a commit never changes. */
internal class CommitTab(val id: Int, val cwd: String, val commit: GitCommit, private val git: GitHostApi) {
  private val stateFlow = MutableStateFlow<CommitDiffState>(CommitDiffState.Loading)

  /**
   * Which load may write [stateFlow]: only the newest. Main-thread confined like the registry, so a plain
   * counter is enough; calling [load] off the main thread would need it atomic.
   */
  private var generation = 0

  /** Paseo's commit tab title: the short SHA, then the subject. */
  val title: String get() = "${commit.shortSha} ${commit.subject}"

  val state: StateFlow<CommitDiffState> = stateFlow.asStateFlow()

  /**
   * Reads the diff unless it's already loaded with whitespace changes [ignoreWhitespace]d or not; what was read
   * before stays shown until then. A commit that was amended or rebased away still shows while git keeps it.
   */
  suspend fun load(ignoreWhitespace: Boolean) {
    // Before the early return: asking again for what is shown still cancels a load in flight for the other mode.
    val mine = ++generation
    val shown = stateFlow.value
    if (shown is CommitDiffState.Loaded && shown.ignoreWhitespace == ignoreWhitespace) return
    val reply = try {
      git.commitDiff(cwd, commit.sha, ignoreWhitespace)
    } catch (error: HostRejected) {
      if (mine == generation) stateFlow.value = CommitDiffState.Failed(error.error)
      return
    } catch (error: IOException) {
      if (mine == generation) stateFlow.value = CommitDiffState.Failed(error.message.orEmpty())
      return
    }
    if (mine != generation) return
    stateFlow.value = when (reply) {
      // Only a reply carrying the fingerprint sent as known is unchanged, and none is sent.
      GitReply.Unchanged -> shown

      is GitReply.Failed -> if (reply.code == GitErrorCode.CommitNotFound) {
        CommitDiffState.NotFound
      } else {
        CommitDiffState.Failed(reply.message, reply.remote)
      }

      is GitReply.Loaded -> CommitDiffState.Loaded(ignoreWhitespace, reply.value)
    }
  }
}

/**
 * Opens commits, which belong to a folder rather than a chat, like files: every chat in a folder shows the same ones.
 * A commit has at most one tab per folder. [tabs] holds and closes them; a folder that stops being one of the
 * [trusted] ones, as removing its workspace makes it, loses its commit tabs, so none of them runs git there again.
 * Main-thread confined.
 */
internal class CommitTabRegistry(
  private val git: GitHostApi,
  private val tabs: OpenTabs,
  private val trusted: StateFlow<Set<String>>,
  scope: CoroutineScope,
) {
  private var nextId = 1

  init {
    scope.launch {
      trusted.collect { folders ->
        tabs.tabs.value.filter { it is WorkspaceTab.Commit && it.cwd !in folders }.forEach(tabs::close)
      }
    }
  }

  /**
   * Shows [commit]'s tab in the folder [cwd] in [pane], opening one when the commit has none. Returns false, showing
   * nothing, when the other pane shows the commit.
   */
  fun open(pane: Pane, cwd: String, commit: GitCommit): Boolean = tabs.show(pane, tabFor(cwd, commit))

  /**
   * [commit]'s tab in the folder [cwd]: the open one, else a new one, which isn't open until [OpenTabs] holds it. Null
   * when the folder isn't one of the trusted ones, where no commit tab may run git.
   */
  fun restoredTab(cwd: String, commit: GitCommit): WorkspaceTab? =
    if (folderKey(cwd) in trusted.value) tabFor(cwd, commit) else null

  private fun tabFor(cwd: String, commit: GitCommit): WorkspaceTab {
    val folder = folderKey(cwd)
    return tabs.tabs.value.firstOrNull {
      it is WorkspaceTab.Commit && it.cwd == folder && it.commit.commit.sha == commit.sha
    } ?: WorkspaceTab.Commit(CommitTab(nextId++, folder, commit, git))
  }
}
