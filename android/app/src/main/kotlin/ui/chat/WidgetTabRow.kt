package app.oopbot.ui.chat

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationVector1D
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.oopbot.R
import app.oopbot.ui.components.LucideIcon
import app.oopbot.ui.theme.OopbotFonts
import app.oopbot.ui.theme.OopbotTokens
import app.oopbot.ui.theme.oopbotColors
import java.text.NumberFormat

private val TAB_HEIGHT = 26.dp
private val TAB_LABEL_MAX_WIDTH = 150.dp
private const val TAB_RISE_MILLIS = 220

/**
 * The strip's tabs in a sideways-scrolling row: the Subagents tab first, the Changes tab after it, then the engine's
 * widget tabs. A tab added later rises out of the composer's border; [risen] holds the keys that already rose.
 */
@Composable
internal fun WidgetTabRow(
  shown: List<KeyedWidget>,
  shownSubagents: SubagentsTab?,
  shownChanges: ChangesTab?,
  tabs: WidgetTabs,
  edge: WidgetEdge,
  belowEditor: Boolean,
  risen: MutableSet<String>,
) {
  val fromBorder = if (belowEditor) -1 else 1
  val rising = { key: String -> Animatable(if (risen.add(key)) 1f else 0f) }
  val state = rememberLazyListState()
  LazyRow(
    modifier = Modifier
      .fillMaxWidth()
      .padding(vertical = OopbotTokens.Spacing.s6)
      .height(TAB_HEIGHT)
      .clipToBounds()
      .fadeScrolledEdges(state, vertical = false),
    state = state,
    contentPadding = PaddingValues(horizontal = OopbotTokens.Spacing.s2),
    horizontalArrangement = Arrangement.spacedBy(5.dp),
  ) {
    // First, so the dot of a subagent waiting on the user never scrolls out of sight behind the widgets.
    shownSubagents?.let { tab ->
      item(key = SUBAGENTS_TAB_KEY) {
        val rise = remember { rising(SUBAGENTS_TAB_KEY) }
        LaunchedEffect(Unit) { rise.animateTo(0f, tween(TAB_RISE_MILLIS)) }
        SubagentsTabChip(tab, Modifier.animateItem().risenBy(rise, fromBorder))
      }
    }
    shownChanges?.let { tab ->
      item(key = CHANGES_TAB_KEY) {
        val rise = remember { rising(CHANGES_TAB_KEY) }
        LaunchedEffect(Unit) { rise.animateTo(0f, tween(TAB_RISE_MILLIS)) }
        ChangesTabChip(tab, Modifier.animateItem().risenBy(rise, fromBorder))
      }
    }
    items(shown, key = { it.key }) { item ->
      val rise = remember { rising(item.key) }
      LaunchedEffect(Unit) { rise.animateTo(0f, tween(TAB_RISE_MILLIS)) }
      WidgetTab(
        label = widgetLabel(item.key),
        open = item.key == edge.shown?.key,
        changed = tabs.changed(item.key, item.widget),
        belowEditor = belowEditor,
        onClick = { tabs.toggle(item.key, belowEditor) },
        modifier = Modifier.animateItem().risenBy(rise, fromBorder),
      )
    }
  }
}

/**
 * The Subagents tab: a pill like a widget's, with the bot icon, its label, how many subagents are queued or running,
 * and a yellow dot while one waits on the user. TalkBack reads the running and queued ones apart. It never opens a
 * panel; tapping it opens the list of subagents.
 */
@Composable
private fun SubagentsTabChip(tab: SubagentsTab, modifier: Modifier) {
  val colors = oopbotColors
  val numbers = remember { NumberFormat.getIntegerInstance() }
  val count = remember(tab.active) { numbers.format(tab.active) }
  val running = pluralStringResource(R.plurals.subagents_tab_description, tab.running, numbers.format(tab.running))
  val active = if (tab.queued > 0) {
    pluralStringResource(R.plurals.subagents_tab_queued, tab.queued, running, numbers.format(tab.queued))
  } else {
    running
  }
  val description = if (tab.waiting) stringResource(R.string.subagents_tab_waiting, active) else active
  Row(
    modifier = modifier
      .height(TAB_HEIGHT)
      .clip(CircleShape)
      .background(colors.surface2)
      .clickable(onClickLabel = stringResource(R.string.subagents_open_list), role = Role.Button, onClick = tab.onClick)
      .clearAndSetSemantics { contentDescription = description }
      .padding(horizontal = 10.dp),
    verticalAlignment = Alignment.CenterVertically,
    horizontalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s6),
  ) {
    LucideIcon(
      icon = R.drawable.ic_lucide_bot,
      contentDescription = null,
      size = OopbotTokens.IconSize.xs,
      tint = colors.foregroundMuted,
    )
    Text(
      text = stringResource(R.string.subagents_title),
      color = colors.foregroundMuted,
      fontSize = 11.5.sp,
      fontWeight = FontWeight.SemiBold,
      maxLines = 1,
    )
    if (tab.active > 0) {
      Text(
        text = count,
        color = colors.foregroundMuted,
        fontSize = 11.5.sp,
        style = LocalTextStyle.current.copy(fontFeatureSettings = OopbotFonts.TABULAR),
        maxLines = 1,
      )
    }
    if (tab.waiting) Box(modifier = Modifier.size(7.dp).background(colors.dotWarning, CircleShape))
  }
}

/**
 * The Changes tab: a pill like a widget's, with the git-commit icon, its label and how many files the agent edited.
 * It never opens a panel; tapping it opens the list of the agent's edited files.
 */
@Composable
private fun ChangesTabChip(tab: ChangesTab, modifier: Modifier) {
  val colors = oopbotColors
  val numbers = remember { NumberFormat.getIntegerInstance() }
  val count = numbers.format(tab.count)
  val label = stringResource(R.string.git_explorer_changes)
  Row(
    modifier = modifier
      .height(TAB_HEIGHT)
      .clip(CircleShape)
      .background(colors.surface2)
      .clickable(onClickLabel = stringResource(R.string.changes_open_list), role = Role.Button, onClick = tab.onClick)
      .clearAndSetSemantics { contentDescription = "$label, $count" }
      .padding(horizontal = 10.dp),
    verticalAlignment = Alignment.CenterVertically,
    horizontalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s6),
  ) {
    LucideIcon(
      icon = R.drawable.ic_lucide_git_commit_horizontal,
      contentDescription = null,
      size = OopbotTokens.IconSize.xs,
      tint = colors.foregroundMuted,
    )
    Text(
      text = label,
      color = colors.foregroundMuted,
      fontSize = 11.5.sp,
      fontWeight = FontWeight.SemiBold,
      maxLines = 1,
    )
    Text(
      text = count,
      color = colors.foregroundMuted,
      fontSize = 11.5.sp,
      style = LocalTextStyle.current.copy(fontFeatureSettings = OopbotFonts.TABULAR),
      maxLines = 1,
    )
  }
}

/**
 * One tab: a pill with an icon for its edge, the label, and a chevron while it's open or a yellow dot when the widget
 * changed since the user last saw it. An open tab is tinted cobalt.
 */
@Composable
private fun WidgetTab(
  label: String,
  open: Boolean,
  changed: Boolean,
  belowEditor: Boolean,
  onClick: () -> Unit,
  modifier: Modifier,
) {
  val colors = oopbotColors
  val content = if (open) colors.accent else colors.foregroundMuted
  val description = if (changed) stringResource(R.string.chat_widget_changed, label) else label
  val action = stringResource(if (open) R.string.chat_widget_close else R.string.chat_widget_open)
  Row(
    modifier = modifier
      .height(TAB_HEIGHT)
      .clip(CircleShape)
      .background(if (open) colors.accentSoft else colors.surface2)
      .clickable(onClickLabel = action, role = Role.Tab, onClick = onClick)
      .semantics {
        contentDescription = description
        selected = open
      }
      .padding(horizontal = 10.dp),
    verticalAlignment = Alignment.CenterVertically,
    horizontalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s6),
  ) {
    LucideIcon(
      icon = if (belowEditor) R.drawable.ic_lucide_panel_bottom else R.drawable.ic_lucide_panel_top,
      contentDescription = null,
      size = OopbotTokens.IconSize.xs,
      tint = content,
    )
    Text(
      text = label,
      modifier = Modifier.widthIn(max = TAB_LABEL_MAX_WIDTH),
      color = content,
      fontSize = 11.5.sp,
      fontWeight = FontWeight.SemiBold,
      maxLines = 1,
      overflow = TextOverflow.Ellipsis,
    )
    when {
      open -> LucideIcon(
        icon = if (belowEditor) R.drawable.ic_lucide_chevron_up else R.drawable.ic_lucide_chevron_down,
        contentDescription = null,
        size = OopbotTokens.IconSize.xs,
        tint = content,
      )

      changed -> Box(modifier = Modifier.size(7.dp).background(colors.dotWarning, CircleShape))
    }
  }
}

/** Moves a tab [rise] of its height out of the border, [fromBorder] being which way that is: 1 is down, -1 up. */
private fun Modifier.risenBy(rise: Animatable<Float, AnimationVector1D>, fromBorder: Int): Modifier =
  graphicsLayer { translationY = rise.value * size.height * fromBorder }
