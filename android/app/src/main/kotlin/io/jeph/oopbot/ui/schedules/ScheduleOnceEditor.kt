package io.jeph.oopbot.ui.schedules

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.DatePicker
import androidx.compose.material3.DatePickerDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TimePicker
import androidx.compose.material3.rememberDatePickerState
import androidx.compose.material3.rememberTimePickerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import io.jeph.oopbot.R
import io.jeph.oopbot.ui.components.DialogConfirm
import io.jeph.oopbot.ui.components.OopbotDialog
import io.jeph.oopbot.ui.settings.SettingsCaption
import io.jeph.oopbot.ui.settings.SettingsDivider
import io.jeph.oopbot.ui.settings.SettingsRow
import io.jeph.oopbot.ui.settings.SettingsSection
import io.jeph.oopbot.ui.settings.SmallButton
import io.jeph.oopbot.ui.theme.OopbotTokens
import io.jeph.oopbot.ui.theme.oopbotColors
import java.time.Instant
import java.time.LocalDate
import java.time.LocalTime
import java.time.ZoneId
import java.time.ZoneOffset

private const val FIFTEEN_MINUTES_MILLIS = 15 * 60_000L
private const val ONE_HOUR_MILLIS = 60 * 60_000L

/** One-shot date/time presets and Material3 DatePickerDialog / TimePicker modal editors. */
@Composable
internal fun OnceEditorFields(
  draft: ScheduleDraft,
  nowMillis: Long,
  zoneId: ZoneId,
  onChange: (ScheduleDraft) -> Unit,
) {
  var showDatePicker by remember { mutableStateOf(false) }
  var showTimePicker by remember { mutableStateOf(false) }
  val zdt = remember(draft.onceTriggerAtMillis, zoneId) {
    Instant.ofEpochMilli(draft.onceTriggerAtMillis).atZone(zoneId)
  }

  val onPickTrigger: (Long) -> Unit = { onChange(draft.withOnceTrigger(it, System.currentTimeMillis())) }

  Column(verticalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s8)) {
    OnceQuickPresets(zoneId = zoneId, onSelectMillis = onPickTrigger)
    OnceDateTimeSection(
      triggerAtMillis = draft.onceTriggerAtMillis,
      zoneId = zoneId,
      onPickDate = { showDatePicker = true },
      onPickTime = { showTimePicker = true },
    )
    if (draft.enabled && draft.onceTriggerAtMillis <= nowMillis) {
      SettingsCaption(text = stringResource(R.string.schedule_error_once_past), color = oopbotColors.destructive)
    }
  }

  if (showDatePicker) {
    OnceDatePickerModal(
      initialDate = zdt.toLocalDate(),
      currentTime = zdt.toLocalTime(),
      zoneId = zoneId,
      onSelected = { epochMillis ->
        onPickTrigger(epochMillis)
        showDatePicker = false
      },
      onDismiss = { showDatePicker = false },
    )
  }
  if (showTimePicker) {
    OnceTimePickerModal(
      currentDate = zdt.toLocalDate(),
      initialTime = zdt.toLocalTime(),
      zoneId = zoneId,
      onSelected = { epochMillis ->
        onPickTrigger(epochMillis)
        showTimePicker = false
      },
      onDismiss = { showTimePicker = false },
    )
  }
}

@Composable
private fun OnceDateTimeSection(
  triggerAtMillis: Long,
  zoneId: ZoneId,
  onPickDate: () -> Unit,
  onPickTime: () -> Unit,
) {
  SettingsSection(title = null) {
    SettingsRow(title = stringResource(R.string.schedule_editor_once_date_label), onClick = onPickDate) {
      SmallButton(label = ScheduleFormat.formatDate(triggerAtMillis, zoneId), onClick = onPickDate)
    }
    SettingsDivider()
    SettingsRow(title = stringResource(R.string.schedule_editor_once_time_label), onClick = onPickTime) {
      SmallButton(label = ScheduleFormat.formatClock(triggerAtMillis, zoneId), onClick = onPickTime)
    }
  }
}

@Composable
private fun OnceQuickPresets(zoneId: ZoneId, onSelectMillis: (Long) -> Unit) {
  Row(
    modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
    horizontalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s8),
  ) {
    PresetChip(
      label = stringResource(R.string.schedule_preset_plus_15m),
      selected = false,
      onClick = { onSelectMillis(System.currentTimeMillis() + FIFTEEN_MINUTES_MILLIS) },
    )
    PresetChip(
      label = stringResource(R.string.schedule_preset_plus_1h),
      selected = false,
      onClick = { onSelectMillis(System.currentTimeMillis() + ONE_HOUR_MILLIS) },
    )
    PresetChip(
      label = stringResource(R.string.schedule_preset_tomorrow_8),
      selected = false,
      onClick = { onSelectMillis(ScheduleDraft.tomorrowMorningMillis(System.currentTimeMillis(), zoneId)) },
    )
  }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun OnceDatePickerModal(
  initialDate: LocalDate,
  currentTime: LocalTime,
  zoneId: ZoneId,
  onSelected: (Long) -> Unit,
  onDismiss: () -> Unit,
) {
  val initialUtcMillis = initialDate.atStartOfDay(ZoneOffset.UTC).toInstant().toEpochMilli()
  val pickerState = rememberDatePickerState(initialSelectedDateMillis = initialUtcMillis)
  DatePickerDialog(
    onDismissRequest = onDismiss,
    confirmButton = {
      TextButton(
        onClick = {
          val pickedUtc = pickerState.selectedDateMillis ?: initialUtcMillis
          val pickedDate = Instant.ofEpochMilli(pickedUtc).atZone(ZoneOffset.UTC).toLocalDate()
          val combined = pickedDate
            .atTime(currentTime.hour, currentTime.minute)
            .atZone(zoneId)
            .toInstant()
            .toEpochMilli()
          onSelected(combined)
        },
      ) {
        Text(stringResource(R.string.schedule_editor_picker_ok))
      }
    },
    dismissButton = {
      TextButton(onClick = onDismiss) {
        Text(stringResource(R.string.schedule_editor_picker_cancel))
      }
    },
  ) {
    DatePicker(state = pickerState)
  }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun OnceTimePickerModal(
  currentDate: LocalDate,
  initialTime: LocalTime,
  zoneId: ZoneId,
  onSelected: (Long) -> Unit,
  onDismiss: () -> Unit,
) {
  val timeState = rememberTimePickerState(
    initialHour = initialTime.hour,
    initialMinute = initialTime.minute,
    is24Hour = true,
  )
  OopbotDialog(
    title = stringResource(R.string.schedule_editor_once_pick_time),
    text = null,
    confirm = DialogConfirm(
      label = stringResource(R.string.schedule_editor_picker_ok),
      onClick = {
        val combined = currentDate
          .atTime(timeState.hour, timeState.minute)
          .atZone(zoneId)
          .toInstant()
          .toEpochMilli()
        onSelected(combined)
      },
    ),
    dismissLabel = stringResource(R.string.schedule_editor_picker_cancel),
    onDismiss = onDismiss,
  ) {
    Box(
      modifier = Modifier.fillMaxWidth().padding(top = OopbotTokens.Spacing.s16),
      contentAlignment = Alignment.Center,
    ) {
      TimePicker(state = timeState)
    }
  }
}
