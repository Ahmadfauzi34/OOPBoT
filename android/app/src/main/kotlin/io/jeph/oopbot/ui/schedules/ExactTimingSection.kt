package io.jeph.oopbot.ui.schedules

import android.content.ActivityNotFoundException
import android.content.Context
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import io.jeph.oopbot.R
import io.jeph.oopbot.schedule.exactAlarmSettingsIntent
import io.jeph.oopbot.ui.components.LucideIcon
import io.jeph.oopbot.ui.components.SnackbarStackState
import io.jeph.oopbot.ui.settings.SettingsCaption
import io.jeph.oopbot.ui.settings.SettingsDivider
import io.jeph.oopbot.ui.settings.SettingsItemWidth
import io.jeph.oopbot.ui.settings.SettingsRow
import io.jeph.oopbot.ui.settings.SettingsSection
import io.jeph.oopbot.ui.settings.SettingsSwitch
import io.jeph.oopbot.ui.settings.SmallButton
import io.jeph.oopbot.ui.theme.OopbotTokens
import io.jeph.oopbot.ui.theme.oopbotColors
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/** Toggle card and contextual status caption for opt-in `SCHEDULE_EXACT_ALARM` schedule timing. */
@Composable
internal fun ExactTimingSection(controls: ExactTimingControls) {
  val captionRes = when (controls.status.mode) {
    ExactAlarmMode.Off -> R.string.schedules_exact_caption_off
    ExactAlarmMode.Active -> R.string.schedules_exact_caption_active
    ExactAlarmMode.NeedsPermission -> R.string.schedules_exact_caption_pending
  }
  Column(modifier = SettingsItemWidth, verticalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s8)) {
    SettingsSection(title = null) {
      SettingsRow(
        title = stringResource(R.string.schedules_exact_timing),
        subtitle = stringResource(R.string.schedules_exact_timing_summary),
        modifier = Modifier.toggleable(
          value = controls.status.preferExact,
          role = Role.Switch,
          onValueChange = controls.onToggle,
        ),
      ) {
        SettingsSwitch(checked = controls.status.preferExact)
      }
      if (controls.status.needsSystemSettings) {
        SettingsDivider()
        ExactAlarmPermissionRow(onOpenSettings = controls.onOpenSettings)
      }
    }
    SettingsCaption(text = stringResource(captionRes))
  }
}

@Composable
private fun ExactAlarmPermissionRow(onOpenSettings: () -> Unit) {
  val colors = oopbotColors
  val spacing = OopbotTokens.Spacing
  Row(
    modifier = Modifier.fillMaxWidth().padding(spacing.s16),
    horizontalArrangement = Arrangement.spacedBy(spacing.s12),
    verticalAlignment = Alignment.Top,
  ) {
    LucideIcon(
      icon = R.drawable.ic_lucide_triangle_alert,
      contentDescription = null,
      modifier = Modifier.padding(top = spacing.s2),
      tint = colors.accent,
    )
    Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(spacing.s8)) {
      Text(
        text = stringResource(R.string.schedules_exact_permission_needed),
        color = colors.foregroundMuted,
        fontSize = OopbotTokens.FontSize.sm,
      )
      Box {
        SmallButton(
          label = stringResource(R.string.schedules_exact_open_settings),
          onClick = onOpenSettings,
        )
      }
    }
  }
}

internal fun openExactAlarmSettings(context: Context, snackbar: SnackbarStackState, scope: CoroutineScope) {
  val intent = exactAlarmSettingsIntent(context) ?: return
  try {
    context.startActivity(intent)
  } catch (_: ActivityNotFoundException) {
    scope.launch { snackbar.show(context.getString(R.string.schedules_exact_settings_unavailable)) }
  }
}
