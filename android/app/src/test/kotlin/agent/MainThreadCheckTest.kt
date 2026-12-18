package app.oopbot.agent

import android.util.Log
import java.util.concurrent.atomic.AtomicReference
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.shadows.ShadowLog

/** The main-thread contract check: silent on the main thread, logging off it, throwing only when strict. */
@RunWith(RobolectricTestRunner::class)
class MainThreadCheckTest {
  @Test
  fun strictFromABackgroundThreadThrows() {
    val thrown = AtomicReference<Throwable?>()
    val thread = Thread {
      try {
        checkMainThread("ChatInbox", strict = true)
      } catch (error: IllegalStateException) {
        thrown.set(error)
      }
    }
    thread.start()
    thread.join()

    assertNotNull(thrown.get())
    assertTrue(thrown.get()!!.message!!.contains("must run on the main thread"))
    // The log comes before the throw: exactly one warning, under the app tag, naming the owner.
    val logs = ShadowLog.getLogsForTag("OOPBoT")
    assertEquals(1, logs.size)
    assertEquals(Log.WARN, logs[0].type)
    assertTrue(logs[0].msg.contains("ChatInbox must run on the main thread"))
  }

  @Test
  fun lenientFromABackgroundThreadOnlyLogs() {
    val thrown = AtomicReference<Throwable?>()
    val thread = Thread {
      try {
        checkMainThread("ChatInbox", strict = false)
      } catch (error: Throwable) {
        thrown.set(error)
      }
    }
    thread.start()
    thread.join()

    assertNull(thrown.get())
    // Lenient still logs: the warning is the whole mechanism in a release build.
    val logs = ShadowLog.getLogsForTag("OOPBoT")
    assertEquals(1, logs.size)
    assertEquals(Log.WARN, logs[0].type)
    assertTrue(logs[0].msg.contains("ChatInbox must run on the main thread"))
  }

  @Test
  fun strictOnTheMainThreadPasses() {
    checkMainThread("ChatInbox", strict = true)

    assertEquals(0, ShadowLog.getLogsForTag("OOPBoT").size)
  }
}
