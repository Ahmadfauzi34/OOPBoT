package app.oopbot.agent

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** Held unnamed turns: dropped with their process, delivered once when named, replaced by a later ending. */
@OptIn(ExperimentalCoroutinesApi::class)
class UnnamedTurnsTest {
  @Test
  fun droppingAClosedProcessRemovesTheTurnAndCancelsTheWait() = runTest {
    val turns = UnnamedTurns<String, String>(TestScope(testScheduler))
    val sessionFile = MutableStateFlow<String?>(null)
    val named = mutableListOf<String>()
    turns.hold("chat", sessionFile, "turn") { named += it }

    turns.drop("chat")
    sessionFile.value = "session.jsonl"
    advanceUntilIdle()

    assertNull(turns.held("chat"))
    assertEquals(emptyList<String>(), named)
  }

  @Test
  fun namingDeliversTheHeldTurnOnce() = runTest {
    val turns = UnnamedTurns<String, String>(TestScope(testScheduler))
    val sessionFile = MutableStateFlow<String?>(null)
    val named = mutableListOf<String>()
    turns.hold("chat", sessionFile, "turn") { named += it }

    sessionFile.value = "session.jsonl"
    advanceUntilIdle()

    assertEquals(listOf("turn"), named)
    assertNull(turns.held("chat"))
  }

  @Test
  fun aLaterEndingReplacesTheHeldTurn() = runTest {
    val turns = UnnamedTurns<String, String>(TestScope(testScheduler))
    val sessionFile = MutableStateFlow<String?>(null)
    val named = mutableListOf<String>()
    turns.hold("chat", sessionFile, "first") { named += it }
    turns.hold("chat", sessionFile, "second") { named += it }

    sessionFile.value = "session.jsonl"
    advanceUntilIdle()

    assertEquals(listOf("second"), named)
  }
}
