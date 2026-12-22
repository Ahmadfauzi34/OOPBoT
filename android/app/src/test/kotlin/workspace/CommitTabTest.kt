package app.oopbot.workspace

import app.oopbot.host.GitChanges
import app.oopbot.host.GitCommit
import app.oopbot.host.GitCommits
import app.oopbot.host.GitDetection
import app.oopbot.host.GitDiff
import app.oopbot.host.GitDiffMode
import app.oopbot.host.GitErrorCode
import app.oopbot.host.GitHostApi
import app.oopbot.host.GitReply
import app.oopbot.host.HostText
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertTrue
import org.junit.Test

class CommitTabTest {
  /** A git whose commit diffs wait on a gate per whitespace mode, so a test decides which load finishes first. */
  private class GatedGit : GitHostApi {
    private val enteredModes = HashMap<Boolean, CompletableDeferred<Unit>>()
    private val gates = HashMap<Boolean, CompletableDeferred<GitReply<GitDiff>>>()

    fun entered(ignoreWhitespace: Boolean): CompletableDeferred<Unit> =
      enteredModes.getOrPut(ignoreWhitespace) { CompletableDeferred() }

    fun gate(ignoreWhitespace: Boolean): CompletableDeferred<GitReply<GitDiff>> =
      gates.getOrPut(ignoreWhitespace) { CompletableDeferred() }

    override suspend fun detect(root: String, trusted: Boolean): GitReply<GitDetection> = error("not used")

    override suspend fun changes(
      root: String,
      mode: GitDiffMode,
      ignoreWhitespace: Boolean,
      known: String?,
    ): GitReply<GitChanges> = error("not used")

    override suspend fun commits(root: String, known: String?): GitReply<GitCommits> = error("not used")

    override suspend fun commitDiff(root: String, sha: String, ignoreWhitespace: Boolean): GitReply<GitDiff> {
      entered(ignoreWhitespace).complete(Unit)
      return gate(ignoreWhitespace).await()
    }
  }

  private fun tab(git: GatedGit) = CommitTab(1, "/work", GitCommit("abc1234def", "subject", 0), git)

  private fun loaded(ignoreWhitespace: Boolean) = GitReply.Loaded(GitDiff(emptyList(), tooLarge = ignoreWhitespace))

  @Test
  fun theLastModeAskedForWinsNotTheLastLoadToFinish() = runBlocking {
    val git = GatedGit()
    val tab = tab(git)
    val stale = async { tab.load(ignoreWhitespace = false) }
    git.entered(false).await()
    val newest = async { tab.load(ignoreWhitespace = true) }
    git.gate(true).complete(loaded(true))
    newest.await()
    git.gate(false).complete(loaded(false))
    stale.await()
    val shown = tab.state.value
    assertTrue(shown is CommitDiffState.Loaded && shown.ignoreWhitespace)
  }

  @Test
  fun aStaleFailureDoesNotOverwriteTheNewerMode() = runBlocking {
    val git = GatedGit()
    val tab = tab(git)
    val stale = async { tab.load(ignoreWhitespace = false) }
    git.entered(false).await()
    val newest = async { tab.load(ignoreWhitespace = true) }
    git.gate(true).complete(loaded(true))
    newest.await()
    git.gate(false).complete(GitReply.Failed(GitErrorCode.Failed, reason()))
    stale.await()
    val shown = tab.state.value
    assertTrue(shown is CommitDiffState.Loaded && shown.ignoreWhitespace)
  }

  @Test
  fun askingAgainForTheShownModeCancelsTheLoadInFlight() = runBlocking {
    val git = GatedGit()
    val tab = tab(git)
    git.gate(false).complete(loaded(false))
    tab.load(ignoreWhitespace = false)
    val stale = async { tab.load(ignoreWhitespace = true) }
    git.entered(true).await()
    // The shown mode is asked for again while the other mode is in flight: no fetch, but the flight is stale.
    tab.load(ignoreWhitespace = false)
    git.gate(true).complete(loaded(true))
    stale.await()
    val shown = tab.state.value
    assertTrue(shown is CommitDiffState.Loaded && !shown.ignoreWhitespace)
  }

  private fun reason() = HostText("boom")
}
