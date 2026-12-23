package app.oopbot.ui.schedules

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import app.oopbot.R
import app.oopbot.core.model.MisfirePolicy
import app.oopbot.core.model.OverlapPolicy
import app.oopbot.core.model.ScheduleKind
import app.oopbot.ui.components.LucideIcon
import app.oopbot.ui.settings.SegmentedControl
import app.oopbot.ui.settings.SettingsCaption
import app.oopbot.ui.settings.SettingsDivider
import app.oopbot.ui.settings.SettingsFieldShape
import app.oopbot.ui.settings.SettingsRow
import app.oopbot.ui.settings.SettingsSection
import app.oopbot.ui.settings.SettingsSwitch
import app.oopbot.ui.settings.settingsFieldColors
import app.oopbot.ui.sidebar.FolderNames
import app.oopbot.ui.theme.OopbotFonts
import app.oopbot.ui.theme.OopbotTokens
import app.oopbot.ui.theme.oopbotColors
import java.time.ZoneId

private const val SECONDS_PER_MINUTE = 60

@Composable
internal fun TaskEditorSection(
  draft: ScheduleDraft,
  workspaces: List<String>,
  folders: FolderNames,
  onChange: (ScheduleDraft) -> Unit,
) {
  val spacing = OopbotTokens.Spacing
  Column(verticalArrangement = Arrangement.spacedBy(spacing.s12)) {
    OutlinedTextField(
      value = draft.name,
      onValueChange = { onChange(draft.copy(name = it)) },
      modifier = Modifier.fillMaxWidth(),
      label = { Text(stringResource(R.string.schedule_editor_name_label)) },
      placeholder = { Text(stringResource(R.string.schedule_editor_name_placeholder)) },
      singleLine = true,
      shape = SettingsFieldShape,
      colors = settingsFieldColors(),
    )
    WorkspaceField(draft = draft, workspaces = workspaces, folders = folders, onChange = onChange)
    OutlinedTextField(
      value = draft.prompt,
      onValueChange = { onChange(draft.copy(prompt = it)) },
      modifier = Modifier.fillMaxWidth(),
      label = { Text(stringResource(R.string.schedule_editor_prompt_label)) },
      placeholder = { Text(stringResource(R.string.schedule_editor_prompt_placeholder)) },
      minLines = 3,
      maxLines = 6,
      shape = SettingsFieldShape,
      colors = settingsFieldColors(),
    )
    if (draft.canReuseSession) {
      SettingsSection(title = null) {
        SettingsRow(
          title = stringResource(R.string.schedule_editor_session_reuse),
          subtitle = stringResource(R.string.schedule_editor_session_reuse_caption),
          modifier = Modifier.toggleable(
            value = draft.reuseSession,
            role = Role.Switch,
            onValueChange = { onChange(draft.copy(reuseSession = it)) },
          ),
        ) {
          SettingsSwitch(checked = draft.reuseSession)
        }
      }
    }
  }
}

@Composable
private fun WorkspaceField(
  draft: ScheduleDraft,
  workspaces: List<String>,
  folders: FolderNames,
  onChange: (ScheduleDraft) -> Unit,
) {
  val spacing = OopbotTokens.Spacing
  Column(verticalArrangement = Arrangement.spacedBy(spacing.s8)) {
    if (workspaces.isNotEmpty()) {
      Row(
        modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
        horizontalArrangement = Arrangement.spacedBy(spacing.s8),
      ) {
        workspaces.forEach { path ->
          PresetChip(
            label = folders.name(path),
            selected = draft.cwd == path,
            onClick = { onChange(draft.copy(cwd = path)) },
          )
        }
      }
    }
    OutlinedTextField(
      value = draft.cwd,
      onValueChange = { onChange(draft.copy(cwd = it)) },
      modifier = Modifier.fillMaxWidth(),
      label = { Text(stringResource(R.string.schedule_editor_workspace_label)) },
      placeholder = { Text(stringResource(R.string.schedule_editor_workspace_placeholder)) },
      singleLine = true,
      textStyle = TextStyle(fontFamily = OopbotFonts.mono, fontSize = OopbotTokens.FontSize.code),
      shape = SettingsFieldShape,
      colors = settingsFieldColors(),
    )
  }
}

@Composable
internal fun RecurrenceEditorSection(
  draft: ScheduleDraft,
  nowMillis: Long,
  zoneId: ZoneId,
  onChange: (ScheduleDraft) -> Unit,
) {
  val spacing = OopbotTokens.Spacing
  Column(verticalArrangement = Arrangement.spacedBy(spacing.s12)) {
    SegmentedControl(
      options = listOf(ScheduleKind.Interval, ScheduleKind.Cron, ScheduleKind.Once),
      selected = draft.kind,
      onSelect = { onChange(draft.copy(kind = it)) },
    ) { kind, isSelected ->
      val label = when (kind) {
        ScheduleKind.Interval -> stringResource(R.string.schedule_kind_interval)
        ScheduleKind.Cron -> stringResource(R.string.schedule_kind_cron)
        ScheduleKind.Once -> stringResource(R.string.schedule_kind_once)
      }
      Text(
        text = label,
        color = if (isSelected) oopbotColors.foreground else oopbotColors.foregroundMuted,
        fontSize = OopbotTokens.FontSize.sm,
        fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Medium,
      )
    }
    when (draft.kind) {
      ScheduleKind.Interval -> IntervalEditorFields(draft = draft, onChange = onChange)
      ScheduleKind.Cron -> CronEditorFields(draft = draft, nowMillis = nowMillis, zoneId = zoneId, onChange = onChange)
      ScheduleKind.Once -> OnceEditorFields(draft = draft, nowMillis = nowMillis, zoneId = zoneId, onChange = onChange)
    }
    SettingsSection(title = null) {
      SettingsRow(
        title = stringResource(R.string.schedule_editor_enabled_label),
        subtitle = stringResource(R.string.schedule_editor_enabled_caption),
        modifier = Modifier.toggleable(
          value = draft.enabled,
          role = Role.Switch,
          onValueChange = { onChange(draft.copy(enabled = it)) },
        ),
      ) {
        SettingsSwitch(checked = draft.enabled)
      }
    }
  }
}

private val INTERVAL_PRESETS = listOf(
  15 to R.string.schedule_preset_15m,
  30 to R.string.schedule_preset_30m,
  60 to R.string.schedule_preset_1h,
  360 to R.string.schedule_preset_6h,
  720 to R.string.schedule_preset_12h,
  1440 to R.string.schedule_preset_24h,
)

@Composable
private fun IntervalEditorFields(draft: ScheduleDraft, onChange: (ScheduleDraft) -> Unit) {
  val spacing = OopbotTokens.Spacing
  val currentMinutes = draft.intervalMinutesText.trim().toIntOrNull()
  val isInvalid = !draft.isIntervalValid
  Column(verticalArrangement = Arrangement.spacedBy(spacing.s8)) {
    Row(
      modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
      horizontalArrangement = Arrangement.spacedBy(spacing.s8),
    ) {
      INTERVAL_PRESETS.forEach { (minutes, labelRes) ->
        PresetChip(
          label = stringResource(labelRes),
          selected = currentMinutes == minutes,
          onClick = { onChange(draft.copy(intervalMinutesText = minutes.toString())) },
        )
      }
    }
    OutlinedTextField(
      value = draft.intervalMinutesText,
      onValueChange = { input ->
        onChange(draft.copy(intervalMinutesText = input.filter { it.isDigit() }))
      },
      modifier = Modifier.fillMaxWidth(),
      label = { Text(stringResource(R.string.schedule_editor_interval_minutes_label)) },
      singleLine = true,
      isError = isInvalid,
      keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
      shape = SettingsFieldShape,
      colors = settingsFieldColors(),
    )
    if (isInvalid) {
      SettingsCaption(
        text = stringResource(R.string.schedule_error_interval_bounds),
        color = oopbotColors.destructive,
      )
    } else {
      SettingsCaption(text = stringResource(R.string.schedule_editor_interval_caption))
    }
  }
}

private val CRON_PRESETS = listOf(
  "0 * * * *" to R.string.schedule_preset_hourly,
  "0 8 * * *" to R.string.schedule_preset_daily_8,
  "0 9 * * 1-5" to R.string.schedule_preset_weekdays_9,
  "0 9 * * 1" to R.string.schedule_preset_weekly_mon,
)

@Composable
private fun CronEditorFields(
  draft: ScheduleDraft,
  nowMillis: Long,
  zoneId: ZoneId,
  onChange: (ScheduleDraft) -> Unit,
) {
  val spacing = OopbotTokens.Spacing
  val effectiveZone = draft.effectiveCronZone(zoneId)
  val preview = remember(draft.cronExpression, nowMillis, effectiveZone) {
    ScheduleDraft.previewCron(draft.cronExpression, nowMillis, effectiveZone)
  }
  Column(verticalArrangement = Arrangement.spacedBy(spacing.s8)) {
    Row(
      modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
      horizontalArrangement = Arrangement.spacedBy(spacing.s8),
    ) {
      CRON_PRESETS.forEach { (expr, labelRes) ->
        PresetChip(
          label = stringResource(labelRes),
          selected = draft.cronExpression.trim() == expr,
          onClick = { onChange(draft.copy(cronExpression = expr)) },
        )
      }
    }
    OutlinedTextField(
      value = draft.cronExpression,
      onValueChange = { onChange(draft.copy(cronExpression = it)) },
      modifier = Modifier.fillMaxWidth(),
      label = { Text(stringResource(R.string.schedule_editor_cron_label)) },
      placeholder = { Text(stringResource(R.string.schedule_editor_cron_placeholder)) },
      singleLine = true,
      isError = preview is CronPreviewState.Invalid,
      textStyle = TextStyle(fontFamily = OopbotFonts.mono, fontSize = OopbotTokens.FontSize.code),
      shape = SettingsFieldShape,
      colors = settingsFieldColors(),
    )
    SettingsCaption(text = stringResource(R.string.schedule_editor_cron_caption, effectiveZone.id))
    if (effectiveZone.id != zoneId.id) {
      PresetChip(
        label = stringResource(R.string.schedule_editor_cron_use_local_zone, zoneId.id),
        selected = false,
        onClick = { onChange(draft.withDeviceCronZone(zoneId)) },
      )
    }
    when (preview) {
      is CronPreviewState.Invalid -> SettingsCaption(
        text = stringResource(R.string.schedule_error_cron_invalid, preview.detail),
        color = oopbotColors.destructive,
      )

      is CronPreviewState.Valid -> CronUpcomingPreview(
        upcomingMillis = preview.upcomingMillis,
        nowMillis = nowMillis,
        zoneId = effectiveZone,
      )
    }
  }
}

@Composable
private fun CronUpcomingPreview(upcomingMillis: List<Long>, nowMillis: Long, zoneId: ZoneId) {
  SettingsSection(title = stringResource(R.string.schedule_editor_cron_preview_label)) {
    upcomingMillis.forEachIndexed { index, ts ->
      if (index > 0) SettingsDivider()
      SettingsRow(title = ScheduleFormat.formatTimestamp(ts, nowMillis, zoneId))
    }
  }
}

private val MAX_RUN_OPTIONS = listOf(
  300 to R.string.schedule_editor_max_run_5m,
  900 to R.string.schedule_editor_max_run_15m,
  1800 to R.string.schedule_editor_max_run_30m,
  3600 to R.string.schedule_editor_max_run_60m,
)

@Composable
internal fun AdvancedEditorSection(draft: ScheduleDraft, onChange: (ScheduleDraft) -> Unit) {
  var expanded by rememberSaveable { mutableStateOf(false) }
  SettingsSection(title = null) {
    SettingsRow(
      title = stringResource(R.string.schedule_editor_advanced_title),
      onClick = { expanded = !expanded },
    ) {
      LucideIcon(
        icon = if (expanded) R.drawable.ic_lucide_chevron_up else R.drawable.ic_lucide_chevron_down,
        contentDescription = null,
        tint = oopbotColors.foregroundMuted,
      )
    }
    if (expanded) {
      SettingsDivider()
      PolicySegmentRow(
        title = stringResource(R.string.schedule_editor_overlap_label),
        options = listOf(OverlapPolicy.Skip, OverlapPolicy.Queue),
        selected = draft.overlapPolicy,
        onSelect = { onChange(draft.copy(overlapPolicy = it)) },
        labelFor = { policy ->
          when (policy) {
            OverlapPolicy.Skip -> stringResource(R.string.schedule_editor_overlap_skip)
            OverlapPolicy.Queue -> stringResource(R.string.schedule_editor_overlap_queue)
          }
        },
        caption = when (draft.overlapPolicy) {
          OverlapPolicy.Skip -> stringResource(R.string.schedule_editor_overlap_skip_caption)
          OverlapPolicy.Queue -> stringResource(R.string.schedule_editor_overlap_queue_caption)
        },
      )
      SettingsDivider()
      PolicySegmentRow(
        title = stringResource(R.string.schedule_editor_misfire_label),
        options = listOf(MisfirePolicy.Skip, MisfirePolicy.RunOnce),
        selected = draft.misfirePolicy,
        onSelect = { onChange(draft.copy(misfirePolicy = it)) },
        labelFor = { policy ->
          when (policy) {
            MisfirePolicy.Skip -> stringResource(R.string.schedule_editor_misfire_skip)
            MisfirePolicy.RunOnce -> stringResource(R.string.schedule_editor_misfire_run_once)
          }
        },
        caption = when (draft.misfirePolicy) {
          MisfirePolicy.Skip -> stringResource(R.string.schedule_editor_misfire_skip_caption)
          MisfirePolicy.RunOnce -> stringResource(R.string.schedule_editor_misfire_run_once_caption)
        },
      )
      SettingsDivider()
      MaxRunRow(
        selectedSeconds = draft.maxRunSeconds,
        options = MAX_RUN_OPTIONS,
        onSelect = { onChange(draft.copy(maxRunSeconds = it)) },
      )
    }
  }
}

@Composable
private fun <T> PolicySegmentRow(
  title: String,
  options: List<T>,
  selected: T,
  onSelect: (T) -> Unit,
  labelFor: @Composable (T) -> String,
  caption: String,
) {
  Column(
    modifier = Modifier.fillMaxWidth().padding(OopbotTokens.Spacing.s16),
    verticalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s8),
  ) {
    Text(
      text = title,
      color = oopbotColors.foreground,
      fontSize = OopbotTokens.FontSize.base,
      fontWeight = FontWeight.Medium,
    )
    SegmentedControl(options = options, selected = selected, onSelect = onSelect) { option, isSelected ->
      Text(
        text = labelFor(option),
        color = if (isSelected) oopbotColors.foreground else oopbotColors.foregroundMuted,
        fontSize = OopbotTokens.FontSize.sm,
        fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Medium,
      )
    }
    Text(
      text = caption,
      color = oopbotColors.foregroundMuted,
      fontSize = OopbotTokens.FontSize.sm,
    )
  }
}

@Composable
private fun MaxRunRow(selectedSeconds: Int, options: List<Pair<Int, Int>>, onSelect: (Int) -> Unit) {
  val spacing = OopbotTokens.Spacing
  val isCustom = options.none { it.first == selectedSeconds }
  Column(
    modifier = Modifier.fillMaxWidth().padding(spacing.s16),
    verticalArrangement = Arrangement.spacedBy(spacing.s8),
  ) {
    Text(
      text = stringResource(R.string.schedule_editor_max_run_label),
      color = oopbotColors.foreground,
      fontSize = OopbotTokens.FontSize.base,
      fontWeight = FontWeight.Medium,
    )
    Row(
      modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
      horizontalArrangement = Arrangement.spacedBy(spacing.s8),
    ) {
      if (isCustom) {
        val customMinutes = (selectedSeconds / SECONDS_PER_MINUTE).coerceAtLeast(1)
        PresetChip(
          label = stringResource(R.string.schedule_editor_max_run_custom, customMinutes),
          selected = true,
          onClick = { onSelect(selectedSeconds) },
        )
      }
      options.forEach { (seconds, labelRes) ->
        PresetChip(
          label = stringResource(labelRes),
          selected = selectedSeconds == seconds,
          onClick = { onSelect(seconds) },
        )
      }
    }
  }
}

@Composable
internal fun PresetChip(label: String, selected: Boolean, onClick: () -> Unit) {
  val colors = oopbotColors
  Box(
    modifier = Modifier
      .heightIn(min = 32.dp)
      .clip(CircleShape)
      .background(if (selected) colors.accent else colors.surface2)
      .clickable(onClick = onClick)
      .padding(horizontal = OopbotTokens.Spacing.s12),
    contentAlignment = Alignment.Center,
  ) {
    Text(
      text = label,
      color = if (selected) colors.accentForeground else colors.foreground,
      fontSize = OopbotTokens.FontSize.meta,
      fontWeight = FontWeight.SemiBold,
    )
  }
}
