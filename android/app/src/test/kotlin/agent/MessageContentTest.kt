package app.oopbot.agent

import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Test

class MessageContentTest {
  @Test
  fun imageBlocksWithoutDataOrMimeTypeAreLeftOut() {
    val blocks = JSONArray(
      """[
        {"type":"image","data":"aGk=","mimeType":"image/png"},
        {"type":"image","data":"","mimeType":"image/png"},
        {"type":"image","data":"aGk="},
        {"type":"image"},
        {"type":"text","text":"hi"}
      ]""",
    )

    assertEquals(listOf(ImagePart("aGk=", "image/png")), blocks.images())
  }
}
