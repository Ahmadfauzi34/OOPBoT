package app.oopbot.host

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class EngineVersionTest {
  private val expected = "0.5.49"

  @Test
  fun classifyGrid() {
    assertEquals(EngineVersionState.MATCH, EngineVersionReport.classify("0.5.49", expected).state)
    assertEquals(EngineVersionState.SKEW_OLDER, EngineVersionReport.classify("0.5.48", expected).state)
    assertEquals(EngineVersionState.SKEW_OLDER, EngineVersionReport.classify("0.4.99", expected).state)
    assertEquals(EngineVersionState.SKEW_NEWER, EngineVersionReport.classify("0.5.50", expected).state)
    assertEquals(EngineVersionState.SKEW_NEWER, EngineVersionReport.classify("1.0.0", expected).state)
    assertEquals(EngineVersionState.SKEW_OLDER, EngineVersionReport.classify("0.5.49-beta", expected).state)
    // Unknown never matches and never forwards verbatim.
    for (raw in listOf<Any?>(null, "", "  ", 49, true, "v0.5.49", "0.5", "0.5.49\nsecret", "x".repeat(300))) {
      val report = EngineVersionReport.classify(raw, expected)
      assertEquals(EngineVersionState.UNKNOWN, report.state)
      assertNull(report.reported)
      assertFalse(report.isMatch)
    }
    assertEquals("0.5.48", EngineVersionReport.classify(" 0.5.48 ", expected).reported)
  }

  @Test
  fun helloCaptureAndCreatorVersionDegradation() {
    val hello = JSONObject().put("oopbotVersion", "0.5.48")
    assertEquals(EngineVersionState.SKEW_OLDER, EngineVersionReport.fromHello(hello, expected).state)
    assertEquals(
      EngineVersionState.UNKNOWN,
      EngineVersionReport.fromHello(JSONObject(), expected).state,
    )
    val wrongTyped = BackupInfo.from(
      JSONObject().put("name", "b.tar.gz").put("oopbotVersion", 49),
    )
    assertNull(wrongTyped.oopbotVersion)
    assertTrue(wrongTyped.versionDegraded)
    val absent = BackupInfo.from(JSONObject().put("name", "b.tar.gz"))
    assertNull(absent.oopbotVersion)
    assertFalse(absent.versionDegraded)
    val foreign = BackupInfo.from(
      JSONObject().put("name", "b.tar.gz").put("oopbotVersion", "0.5.49 INJECTED"),
    )
    assertNull(foreign.oopbotVersion)
    assertTrue(foreign.versionDegraded)
  }
}
