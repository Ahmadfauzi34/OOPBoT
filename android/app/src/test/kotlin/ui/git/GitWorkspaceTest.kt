package app.oopbot.ui.git

import app.oopbot.host.GitChanges
import app.oopbot.host.GitCommits
import app.oopbot.host.GitDetection
import app.oopbot.host.GitDiff
import app.oopbot.host.GitDiffMode
import app.oopbot.host.GitErrorCode
import app.oopbot.host.GitHostApi
import app.oopbot.host.GitReply
import app.oopbot.host.HostText
import java.io.IOException
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class GitWorkspaceTest {
  /** A git that answers Changes from a queue and records exactly what each fetch was asked with. */
  private class FakeGit : GitHostApi {
    data class ChangesCall(val mode: GitDiffMode, val ignoreWhitespace: Boolean, val known: String?)

    val changesCalls = mutableListOf<ChangesCall>()
    private val changesReplies = ArrayDeque<() -> GitReply<GitChanges>>()

    fun enqueueChanges(reply: GitReply<GitChanges>) {
      changesReplies.add { reply }
    }

    fun enqueueChangesFailure(error: Throwable) {
      changesReplies.add { throw error }
    }

    override suspend fun detect(root: String, trusted: Boolean): GitReply<GitDetection> = error("not used")

    override suspend fun changes(
      root: String,
      mode: GitDiffMode,
      ignoreWhitespace: Boolean,
      known: String?,
    ): GitReply<GitChanges> {
      changesCalls += ChangesCall(mode, ignoreWhitespace, known)
      return changesReplies.removeFirst()()
    }

    override suspend fun commits(root: String, known: String?): GitReply<GitCommits> = error("not used")

    override suspend fun commitDiff(root: String, sha: String, ignoreWhitespace: Boolean): GitReply<GitDiff> =
      error("not used")
  }

  private fun loaded(fingerprint: String) =
    GitReply.Loaded(GitChanges(fingerprint, "feature", "main", GitDiff(emptyList(), tooLarge = false)))

  @Test
  fun loadedCarriesTheExactRequestAndTheFingerprintIsSentOnlyForThatSameRequest() = runBlocking {
    val git = FakeGit()
    val workspace = GitWorkspace("/work", git)
    git.enqueueChanges(loaded("fp-1"))
    assertTrue(workspace.refreshChanges(GitDiffMode.Base, ignoreWhitespace = true))
    val first = workspace.changes as ChangesContent.Loaded
    assertEquals(ChangesRequest(GitDiffMode.Base, ignoreWhitespace = true), first.request)

    git.enqueueChanges(loaded("fp-2"))
    assertTrue(workspace.refreshChanges(GitDiffMode.Base, ignoreWhitespace = true))
    git.enqueueChanges(loaded("fp-3"))
    assertTrue(workspace.refreshChanges(GitDiffMode.Base, ignoreWhitespace = false))
    val toggled = workspace.changes as ChangesContent.Loaded
    assertEquals(ChangesRequest(GitDiffMode.Base, ignoreWhitespace = false), toggled.request)
    git.enqueueChanges(loaded("fp-4"))
    assertTrue(workspace.refreshChanges(GitDiffMode.Uncommitted, ignoreWhitespace = false))

    assertEquals(
      listOf(
        FakeGit.ChangesCall(GitDiffMode.Base, ignoreWhitespace = true, known = null),
        FakeGit.ChangesCall(GitDiffMode.Base, ignoreWhitespace = true, known = "fp-1"),
        FakeGit.ChangesCall(GitDiffMode.Base, ignoreWhitespace = false, known = null),
        FakeGit.ChangesCall(GitDiffMode.Uncommitted, ignoreWhitespace = false, known = null),
      ),
      git.changesCalls,
    )
  }

  @Test
  fun anUnforcedRefreshInsideTheCooldownDoesNotFetchAndForceOrExpiryDoes() = runBlocking {
    var now = 10_000L
    val git = FakeGit()
    val workspace = GitWorkspace("/work", git, clock = { now })
    git.enqueueChanges(loaded("fp-1"))
    assertTrue(workspace.refreshChanges(GitDiffMode.Uncommitted, ignoreWhitespace = false))

    now = 12_999L
    assertTrue(workspace.refreshChanges(GitDiffMode.Uncommitted, ignoreWhitespace = false, force = false))
    assertEquals(1, git.changesCalls.size)

    now = 13_000L
    git.enqueueChanges(loaded("fp-2"))
    assertTrue(workspace.refreshChanges(GitDiffMode.Uncommitted, ignoreWhitespace = false, force = false))
    assertEquals(2, git.changesCalls.size)

    now = 13_001L
    git.enqueueChanges(loaded("fp-3"))
    assertTrue(workspace.refreshChanges(GitDiffMode.Uncommitted, ignoreWhitespace = false, force = true))
    assertEquals(3, git.changesCalls.size)
  }

  @Test
  fun aFirstLoadFailureShowsFailedButAnExceptionAfterLoadedKeepsItWhileAFailedReplyReplacesIt() = runBlocking {
    val git = FakeGit()
    val workspace = GitWorkspace("/work", git)
    git.enqueueChangesFailure(IOException("host down"))
    assertFalse(workspace.refreshChanges(GitDiffMode.Uncommitted, ignoreWhitespace = false))
    val firstFailure = workspace.changes as ChangesContent.Failed
    assertEquals("host down", firstFailure.message)

    git.enqueueChanges(loaded("fp-1"))
    assertTrue(workspace.refreshChanges(GitDiffMode.Uncommitted, ignoreWhitespace = false))
    val shown = workspace.changes as ChangesContent.Loaded

    git.enqueueChangesFailure(IOException("host down again"))
    assertFalse(workspace.refreshChanges(GitDiffMode.Uncommitted, ignoreWhitespace = false))
    assertSame(shown, workspace.changes)

    git.enqueueChanges(GitReply.Failed(GitErrorCode.Failed, HostText("git said no")))
    assertFalse(workspace.refreshChanges(GitDiffMode.Uncommitted, ignoreWhitespace = false))
    val replyFailure = workspace.changes as ChangesContent.Failed
    assertEquals("git said no", replyFailure.message)
  }
}
