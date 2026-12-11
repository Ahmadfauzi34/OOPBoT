package app.oopbot.agent

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TimelineModelsTest {
  @Test
  fun deepCopyOfNullIsNull() {
    val missing: JSONObject? = null
    assertNull(missing.deepCopy())
  }

  @Test
  fun deepCopyKeepsValuesButSharesNothing() {
    val nested = JSONObject().put("tokens", 1200)
    val source = JSONObject()
      .put("id", "r1")
      .put("nested", nested)
      .put("tags", JSONArray().put("a"))
    val copy = source.deepCopy()!!

    assertEquals("r1", copy.optString("id"))
    assertEquals(1200, copy.optJSONObject("nested")?.optInt("tokens"))
    assertEquals("a", copy.optJSONArray("tags")?.optString(0))

    // Mutating the source afterwards leaves the copy alone, nested objects included.
    nested.put("tokens", 0)
    source.put("id", "r2")
    source.optJSONArray("tags")?.put("b")
    assertEquals("r1", copy.optString("id"))
    assertEquals(1200, copy.optJSONObject("nested")?.optInt("tokens"))
    assertEquals(1, copy.optJSONArray("tags")?.length())
  }

  @Test
  fun deepCopyKeepsJsonNullAndNumbers() {
    val source = JSONObject().put("nothing", JSONObject.NULL).put("whole", 3).put("fraction", 1.5)
    val copy = source.deepCopy()!!
    assertTrue(copy.isNull("nothing"))
    assertEquals(3, copy.optInt("whole"))
    assertEquals(1.5, copy.optDouble("fraction"), 0.0)
  }
}
