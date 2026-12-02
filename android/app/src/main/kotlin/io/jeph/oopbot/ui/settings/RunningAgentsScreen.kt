package io.jeph.oopbot.ui.settings

import androidx.annotation.StringRes
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.jeph.oopbot.R
import io.jeph.oopbot.agent.AgentRegistry
import io.jeph.oopbot.app.appGraph
import io.jeph.oopbot.core.model.IdleStop
import io.jeph.oopbot.ui.components.LucideIcon
import io.jeph.oopbot.ui.theme.oopbotColors

/** How many chats keep their agent running at once, how long idle ones keep it, and low-power background standby. */
@Composable
internal fun RunningAgentsScreen(onBack: () -> Unit) {
  val preferences = LocalContext.current.appGraph.preferences
  val maxRunning by preferences.maxRunningChats.collectAsStateWithLifecycle()
  val idleStop by preferences.idleStop.collectAsStateWithLifecycle()
  val backgroundStandby by preferences.backgroundStandby.collectAsStateWithLifecycle()
  SettingsPage(title = stringResource(R.string.settings_running_agents), onBack = onBack) {
    SettingsSection(title = null) {
      SettingsRow(title = stringResource(R.string.settings_running_chats)) {
        Stepper(
          value = maxRunning,
          range = AgentRegistry.RUNNING_LIMITS,
          onChange = preferences::setMaxRunningChats,
          fewer = stringResource(R.string.settings_running_chats_fewer),
          more = stringResource(R.string.settings_running_chats_more),
        )
      }
    }
    SettingsCaption(
      text = pluralStringResource(
        R.plurals.settings_running_chats_caption,
        AgentRegistry.DEFAULT_MAX_RUNNING,
        AgentRegistry.DEFAULT_MAX_RUNNING,
      ),
    )
    SettingsSection(title = stringResource(R.string.settings_idle_stop)) {
      IdleStop.entries.forEachIndexed { index, stop ->
        if (index > 0) SettingsDivider()
        val selected = stop == idleStop
        SettingsRow(
          title = stringResource(stop.label),
          modifier =
            Modifier.selectable(selected = selected, role = Role.RadioButton) { preferences.setIdleStop(stop) },
        ) {
          if (selected) {
            LucideIcon(icon = R.drawable.ic_lucide_check, contentDescription = null, tint = oopbotColors.accent)
          }
        }
      }
    }
    SettingsCaption(text = stringResource(R.string.settings_idle_stop_caption))
    SettingsSection(title = null) {
      SettingsRow(
        title = stringResource(R.string.settings_background_standby),
        subtitle = stringResource(R.string.settings_background_standby_summary),
        modifier = Modifier.toggleable(
          value = backgroundStandby,
          role = Role.Switch,
          onValueChange = preferences::setBackgroundStandby,
        ),
      ) {
        SettingsSwitch(checked = backgroundStandby)
      }
    }
    SettingsCaption(text = stringResource(R.string.settings_background_standby_caption))
  }
}

private val IdleStop.label: Int
  @StringRes get() = when (this) {
    IdleStop.OneMinute -> R.string.settings_idle_stop_1_minute
    IdleStop.FiveMinutes -> R.string.settings_idle_stop_5_minutes
    IdleStop.FifteenMinutes -> R.string.settings_idle_stop_15_minutes
    IdleStop.ThirtyMinutes -> R.string.settings_idle_stop_30_minutes
    IdleStop.Never -> R.string.settings_idle_stop_never
  }
