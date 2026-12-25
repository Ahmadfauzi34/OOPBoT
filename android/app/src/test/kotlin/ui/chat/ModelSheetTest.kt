package app.oopbot.ui.chat

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ModelSheetTest {
  private fun model(provider: String, id: String, name: String? = null): JSONObject = JSONObject().apply {
    put("provider", provider)
    put("id", id)
    if (name != null) put("name", name)
  }

  @Test
  fun `models sharing a display name under one provider show their ids as subtitles`() {
    val models = listOf(
      model("google", "antigravity-agent-preview-04", "Antigravity Agent Preview"),
      model("google", "antigravity-agent-preview-05", "Antigravity Agent Preview"),
      model("google", "gemini-2.5-flash", "Gemini 2.5 Flash"),
    )

    val groups = buildModelGroups(models, query = "")

    assertEquals(1, groups.size)
    val entries = groups.single().entries
    assertEquals(3, entries.size)
    assertEquals("Antigravity Agent Preview", entries[0].label)
    assertEquals("antigravity-agent-preview-04", entries[0].subtitle)
    assertEquals("Antigravity Agent Preview", entries[1].label)
    assertEquals("antigravity-agent-preview-05", entries[1].subtitle)
    assertEquals("Gemini 2.5 Flash", entries[2].label)
    assertNull(entries[2].subtitle)
  }

  @Test
  fun `same display name under different providers does not add subtitles`() {
    val models = listOf(
      model("google", "gemini-2.5-flash", "Gemini 2.5 Flash"),
      model("openrouter", "google/gemini-2.5-flash", "Gemini 2.5 Flash"),
    )

    val groups = buildModelGroups(models, query = "")

    assertEquals(listOf("google", "openrouter"), groups.map { it.provider })
    assertNull(groups[0].entries.single().subtitle)
    assertNull(groups[1].entries.single().subtitle)
  }

  @Test
  fun `searching by id keeps the disambiguating subtitle when one duplicate remains`() {
    val models = listOf(
      model("google", "antigravity-agent-preview-04", "Antigravity Agent Preview"),
      model("google", "antigravity-agent-preview-05", "Antigravity Agent Preview"),
    )

    val groups = buildModelGroups(models, query = "  preview-05 ")

    val entry = groups.single().entries.single()
    assertEquals("antigravity-agent-preview-05", entry.id)
    assertEquals("Antigravity Agent Preview", entry.label)
    assertEquals("antigravity-agent-preview-05", entry.subtitle)
  }

  @Test
  fun `duplicate provider and id entries are collapsed cleanly`() {
    val models = listOf(
      model("google", "gemini-2.5-flash", "Gemini 2.5 Flash"),
      model("google", "gemini-2.5-flash", "Gemini 2.5 Flash"),
    )

    val entries = buildModelGroups(models, query = "").single().entries

    assertEquals(1, entries.size)
    assertNull(entries.single().subtitle)
  }

  @Test
  fun `isSameModel requires matching id and modelLabel falls back to id`() {
    val first = model("google", "antigravity-agent-preview-04", "Antigravity Agent Preview")
    val second = model("google", "antigravity-agent-preview-05", "Antigravity Agent Preview")
    val unnamed = model("google", "gemini-custom", "   ")

    assertTrue(isSameModel(first, model("google", "antigravity-agent-preview-04", "Antigravity Agent Preview")))
    assertFalse(isSameModel(first, second))
    assertEquals("gemini-custom", modelLabel(unnamed))
    assertNull(modelLabel(null))
  }

  @Test
  fun `no model connected is not a text-only model`() {
    assertEquals(ImageAttachState.NoModel, imageAttachState(null))
    assertEquals(
      ImageAttachState.TextOnly,
      imageAttachState(model("google", "text").put("input", org.json.JSONArray().put("text"))),
    )
    assertEquals(
      ImageAttachState.Accepts,
      imageAttachState(model("google", "vision").put("input", org.json.JSONArray().put("text").put("image"))),
    )
  }

  @Test
  fun `empty sheet says connect a provider only when no models are offered`() {
    assertEquals(app.oopbot.R.string.chat_no_model_connect, modelSheetEmptyTextRes(modelsEmpty = true))
    assertEquals(app.oopbot.R.string.chat_model_search_empty, modelSheetEmptyTextRes(modelsEmpty = false))
  }

  @Test
  fun `acp models bypass engine enabledModels scope even before account status loads`() {
    val acpModels = listOf(
      model("acp:antigravity", "gemini-4-neon-high", "Gemini 4 Neon (High)").put("api", "acp"),
      model("acp:antigravity", "gemini-4-neon-low", "Gemini 4 Neon (Low)").put("api", "acp"),
    )

    val filtered = filterScopedModels(
      models = acpModels,
      scope = setOf("google/gemini-2.5-flash"),
      hasAccountState = false,
    )

    assertEquals(2, filtered?.size)
  }
}
