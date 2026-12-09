package app.oopbot.ui.chat

import org.junit.Assert.assertEquals
import org.junit.Test

class RemoteExportPathTest {
  private val home = "/data/data/com.termux/files/home"
  private val session = "$home/.pi/agent/sessions/--x--/2026-11-04_abc.jsonl"

  @Test
  fun aBlankPathGetsEnginesNameInTheHome() {
    assertEquals("$home/engine-session-2026-11-04_abc.html", remoteExportPath("", home, session))
  }

  @Test
  fun aRelativePathGoesUnderTheHome() {
    assertEquals("$home/out/chat.html", remoteExportPath("out/chat.html", home, session))
    // The engine doesn't expand a tilde that isn't followed by a slash, so this is a relative name too.
    assertEquals("$home/~report.html", remoteExportPath("~report.html", home, session))
  }

  @Test
  fun pathsEngineResolvesWithoutTheCwdStayAsTyped() {
    assertEquals("/sdcard/chat.html", remoteExportPath("/sdcard/chat.html", home, session))
    assertEquals("~/chat.html", remoteExportPath("~/chat.html", home, session))
    assertEquals("~", remoteExportPath("~", home, session))
  }

  @Test
  fun anInMemorySessionIsLeftForEngineToRefuse() {
    assertEquals("", remoteExportPath("", home, null))
  }
}
