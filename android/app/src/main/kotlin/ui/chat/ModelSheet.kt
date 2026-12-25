package app.oopbot.ui.chat

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.oopbot.R
import app.oopbot.app.appGraph
import app.oopbot.ui.components.EvenRows
import app.oopbot.ui.components.LucideIcon
import app.oopbot.ui.components.OopbotSheet
import app.oopbot.ui.components.SearchField
import app.oopbot.ui.components.SheetRow
import app.oopbot.ui.components.SimmeringPot
import app.oopbot.ui.theme.OopbotTokens
import app.oopbot.ui.theme.oopbotColors
import org.json.JSONObject

/** The picker wraps its content up to this share of the screen, then scrolls inside. */
private const val PICKER_MAX_HEIGHT = 0.8f

/** A thinking level's pill, and the space between pills. */
private val LEVEL_SHAPE = RoundedCornerShape(12.dp)
private val LEVEL_GAP = 6.dp

/** How long a pick takes to fill its pill or show its check, short enough to finish before the sheet starts to move. */
private const val PICK_MILLIS = 100

/** A tap's pick, shown as picked while the sheet slides away: a [model], or a thinking [level]. */
private class Pick(val model: JSONObject? = null, val level: String? = null)

/**
 * The composer's model picker: a search field (starting at [initialQuery]) over the models grouped by provider, and
 * under them, for a reasoning [model], the thinking levels the engine offers for it with [thinkingLevel] picked.
 */
@Composable
internal fun ModelSheet(
  controller: ChatController,
  model: JSONObject?,
  thinkingLevel: String?,
  initialQuery: String,
  onDismiss: () -> Unit,
) {
  var models by remember { mutableStateOf<List<JSONObject>?>(null) }
  var query by rememberSaveable { mutableStateOf(initialQuery) }
  var pick by remember { mutableStateOf<Pick?>(null) }
  val accounts = LocalContext.current.appGraph.accountRepository
  val status by accounts.status.collectAsStateWithLifecycle()
  val refreshError by accounts.refreshError.collectAsStateWithLifecycle()
  LaunchedEffect(controller) { models = controller.query { availableModels() }.orEmpty() }
  LaunchedEffect(accounts) { accounts.refresh() }
  // The engine's RPC lists only models of providers with credentials (empty until one connects); settings.json
  // `enabledModels` picks the ones shown.
  // External ACP engines manage their own catalog and don't wait on the engine account scope.
  val scoped = remember(models, status, refreshError) {
    filterScopedModels(models, status?.scope, status != null || refreshError != null)
  }
  OopbotSheet(onDismissRequest = onDismiss, maxHeightFraction = PICKER_MAX_HEIGHT) { dismiss ->
    // The sheet shows the pick at once and switches the engine once it has slid away, so the engine's answer can't reshape it on the
    // way; other taps meanwhile are ignored. A finger that catches the sheet keeps it open to pick again.
    fun pickAndClose(picked: Pick, switch: () -> Unit) {
      if (pick != null) return
      pick = picked
      dismiss {
        switch()
        pick = null
      }
    }
    SearchField(query, onQueryChange = { query = it }, placeholder = stringResource(R.string.chat_model_search))
    ModelList(scoped, query.trim(), pick?.model ?: model, Modifier.weight(1f, fill = false)) { selected ->
      pickAndClose(Pick(model = selected)) {
        controller.setModel(selected.optString("provider"), selected.optString("id"))
      }
    }
    if (supportsThinking(model)) {
      ThinkingLevels(controller, model, pick?.level ?: thinkingLevel) { level ->
        pickAndClose(Pick(level = level)) { controller.setThinkingLevel(level) }
      }
    }
  }
}

/**
 * The reasoning-effort levels the engine offers for [model], as pills of one width with [current] filled in cobalt. As many
 * share a row as fit the widest name, so on a narrow screen or a large font they wrap instead of cutting it.
 */
@Composable
private fun ThinkingLevels(controller: ChatController, model: JSONObject?, current: String?, onPick: (String) -> Unit) {
  var levels by remember { mutableStateOf<List<String>?>(null) }
  // The engine clamps the available levels to the model, so they reload whenever it changes.
  LaunchedEffect(controller, model) { levels = controller.query { availableThinkingLevels() }.orEmpty() }
  val colors = oopbotColors
  SectionLabel(stringResource(R.string.chat_reasoning))
  val shown = levels
  if (shown == null) {
    Loading()
    return
  }
  EvenRows(
    gap = LEVEL_GAP,
    modifier = Modifier
      .fillMaxWidth()
      .padding(horizontal = OopbotTokens.Spacing.s12, vertical = OopbotTokens.Spacing.s4)
      .selectableGroup(),
  ) {
    shown.forEach { level ->
      val picked = level == current
      val fill by animateColorAsState(if (picked) colors.accent else colors.surface0, tween(PICK_MILLIS))
      val textColor by animateColorAsState(
        if (picked) colors.accentForeground else colors.foregroundMuted,
        tween(PICK_MILLIS),
      )
      Box(
        modifier = Modifier
          .heightIn(min = 36.dp)
          .clip(LEVEL_SHAPE)
          .background(fill)
          .selectable(selected = picked, role = Role.RadioButton, onClick = { onPick(level) })
          .padding(horizontal = OopbotTokens.Spacing.s12, vertical = OopbotTokens.Spacing.s8),
        contentAlignment = Alignment.Center,
      ) {
        Text(
          text = thinkingLevelLabel(level),
          color = textColor,
          fontSize = 12.5.sp,
          fontWeight = FontWeight.Bold,
          maxLines = 1,
        )
      }
    }
  }
}

/** A model row ready for display in [ModelList], with [subtitle] set when its [label] collides inside [provider]. */
internal data class ModelSheetEntry(
  val model: JSONObject,
  val provider: String,
  val id: String,
  val label: String,
  val subtitle: String?,
)

/** One provider heading and its visible [entries] in [ModelList]. */
internal data class ModelSheetGroup(val provider: String, val entries: List<ModelSheetEntry>)

internal fun filterScopedModels(
  models: List<JSONObject>?,
  scope: Set<String>?,
  hasAccountState: Boolean,
): List<JSONObject>? = when {
  models == null -> null
  models.any { it.optString("api") == "acp" } -> models
  !hasAccountState -> null
  scope == null -> models
  else -> models.filter { "${it.optString("provider")}/${it.optString("id")}" in scope }
}

/**
 * Deduplicates [models] by `(provider, id)`, checks per-provider display-name collisions across the full scoped list,
 * and returns the entries matching [query] grouped by provider with disambiguating `id` subtitles where needed.
 */
internal fun buildModelGroups(models: List<JSONObject>, query: String): List<ModelSheetGroup> {
  val trimmed = query.trim()
  val unique = models.distinctBy { it.optString("provider") to it.optString("id") }
  val labelCountsByProvider = unique
    .groupBy { it.optString("provider") }
    .mapValues { (_, items) -> items.groupingBy { modelLabel(it).orEmpty().trim().lowercase() }.eachCount() }
  return unique
    .filter { matches(it, trimmed) }
    .groupBy { it.optString("provider") }
    .map { (provider, providerModels) ->
      val counts = labelCountsByProvider[provider].orEmpty()
      val entries = providerModels.map { entry ->
        val id = entry.optString("id")
        val label = modelLabel(entry).orEmpty()
        val duplicated = (counts[label.trim().lowercase()] ?: 0) > 1
        ModelSheetEntry(
          model = entry,
          provider = provider,
          id = id,
          label = label,
          subtitle = id.takeIf { duplicated && it.isNotBlank() && it != label },
        )
      }
      ModelSheetGroup(provider = provider, entries = entries)
    }
}

/**
 * The empty sheet's words: no offered models at all means none is connected yet, so it says to connect one in
 * Settings instead of naming a catalog provider; models offered but none matching is a search/scope miss.
 */
internal fun modelSheetEmptyTextRes(modelsEmpty: Boolean): Int =
  if (modelsEmpty) R.string.chat_no_model_connect else R.string.chat_model_search_empty

/** Models matching [query], grouped by provider under a muted label; the current model is checked. */
@Composable
private fun ModelList(
  models: List<JSONObject>?,
  query: String,
  current: JSONObject?,
  modifier: Modifier,
  onSelect: (JSONObject) -> Unit,
) {
  if (models == null) {
    Loading()
    return
  }
  val groups = remember(models, query) { buildModelGroups(models, query) }
  if (groups.isEmpty()) {
    val empty = modelSheetEmptyTextRes(models.isEmpty())
    SheetRow(label = stringResource(empty), labelColor = oopbotColors.foregroundMuted)
    return
  }
  LazyColumn(modifier = modifier.fillMaxWidth().padding(top = OopbotTokens.Spacing.s4)) {
    groups.forEach { group ->
      item(key = "provider:${group.provider}") { SectionLabel(group.provider) }
      items(group.entries, key = { "model:${group.provider}/${it.id}" }) { entry ->
        ModelRow(
          entry = entry,
          selected = isSameModel(entry.model, current),
          onClick = { onSelect(entry.model) },
        )
      }
    }
  }
}

@Composable
private fun ModelRow(entry: ModelSheetEntry, selected: Boolean, onClick: () -> Unit) {
  val colors = oopbotColors
  Row(
    modifier = Modifier
      .fillMaxWidth()
      .heightIn(min = 44.dp)
      .clickable(onClick = onClick)
      .padding(horizontal = OopbotTokens.Spacing.s16, vertical = OopbotTokens.Spacing.s8),
    verticalAlignment = Alignment.CenterVertically,
    horizontalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s12),
  ) {
    Column(modifier = Modifier.weight(1f)) {
      Text(
        text = entry.label,
        color = colors.foreground,
        fontSize = OopbotTokens.FontSize.base,
        maxLines = 2,
        overflow = TextOverflow.Ellipsis,
      )
      if (entry.subtitle != null) {
        Text(
          text = entry.subtitle,
          color = colors.foregroundMuted,
          fontSize = OopbotTokens.FontSize.sm,
        )
      }
    }
    AnimatedVisibility(
      visible = selected,
      enter = fadeIn(tween(PICK_MILLIS)) + scaleIn(tween(PICK_MILLIS)),
      exit = fadeOut(tween(PICK_MILLIS)),
    ) { CheckIcon() }
  }
}

/** Case-insensitive match on the model's name, id or provider. */
private fun matches(model: JSONObject, query: String): Boolean = query.isEmpty() ||
  listOf(modelLabel(model).orEmpty(), model.optString("id"), model.optString("provider"))
    .any { it.contains(query, ignoreCase = true) }

/** A muted heading over a group of the sheet's rows: a provider's models, or the thinking levels. */
@Composable
private fun SectionLabel(text: String) {
  Text(
    text = text,
    modifier = Modifier.fillMaxWidth().padding(OopbotTokens.Spacing.s16, OopbotTokens.Spacing.s8),
    color = oopbotColors.foregroundMuted,
    fontSize = OopbotTokens.FontSize.sm,
  )
}

@Composable
private fun Loading() {
  Box(modifier = Modifier.fillMaxWidth().height(44.dp), contentAlignment = Alignment.Center) { SimmeringPot() }
}

@Composable
private fun CheckIcon() {
  LucideIcon(icon = R.drawable.ic_lucide_check, contentDescription = null, tint = oopbotColors.accent)
}
