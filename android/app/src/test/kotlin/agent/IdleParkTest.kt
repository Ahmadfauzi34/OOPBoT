package app.oopbot.agent

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class IdleParkTest {
  private val idle = IdleParkState(
    shown = false,
    idleParkMillis = 50,
    turnActive = false,
    queuedWork = false,
    backgroundOrWakeupAlive = false,
  )

  @Test
  fun aHiddenIdleChatParksAfterItsDelayAndAtOnceToMakeRoom() {
    assertEquals(50L, idleParkDelayMillis(idle))
    assertTrue(canParkToMakeRoom(idle))
  }

  @Test
  fun everyBlockerStopsBothIdleParkingAndMakingRoom() {
    val blocked = listOf(
      idle.copy(shown = true),
      idle.copy(turnActive = true),
      idle.copy(queuedWork = true),
      idle.copy(backgroundOrWakeupAlive = true),
    )
    for (state in blocked) {
      assertNull(idleParkDelayMillis(state))
      assertFalse(canParkToMakeRoom(state))
    }
  }

  @Test
  fun neverStopsIdleParkingButNotMakingRoom() {
    val never = idle.copy(idleParkMillis = null)
    assertNull(idleParkDelayMillis(never))
    assertTrue(canParkToMakeRoom(never))
  }
}
