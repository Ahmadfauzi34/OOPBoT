package app.oopbot.agent

import org.json.JSONArray

/** Text blocks of an engine message's content array, joined by newlines; image blocks are skipped. */
internal fun JSONArray?.text(): String {
  if (this == null) return ""
  return (0 until length())
    .mapNotNull { optJSONObject(it)?.takeIf { block -> block.optString("type") == "text" }?.optString("text") }
    .joinToString("\n")
}

/** Image blocks of an engine message's content array, in order; a block without data or a mime type is left out. */
internal fun JSONArray?.images(): List<ImagePart> {
  if (this == null) return emptyList()
  return (0 until length()).mapNotNull { index ->
    optJSONObject(index)?.takeIf { it.optString("type") == "image" }?.let {
      val data = it.optString("data")
      val mimeType = it.optString("mimeType")
      if (data.isBlank() || mimeType.isBlank()) null else ImagePart(data, mimeType)
    }
  }
}
