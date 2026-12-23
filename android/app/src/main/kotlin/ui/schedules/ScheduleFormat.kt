package app.oopbot.ui.schedules

import android.content.res.Resources
import androidx.annotation.StringRes
import app.oopbot.R
import app.oopbot.core.model.ScheduleKind
import app.oopbot.core.model.ScheduleProposalUi
import app.oopbot.core.model.ScheduleRunStatus
import app.oopbot.core.model.ScheduleSpec
import app.oopbot.core.model.ScheduledJob
import app.oopbot.schedule.ParsedScheduleProposal
import app.oopbot.schedule.ParsedScheduleSpec
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale

/** Pure display classification for [ScheduleSpec.Interval] (tested on pure JVM). */
internal sealed interface IntervalDisplay {
  data class Minutes(val minutes: Int) : IntervalDisplay

  data object SingleHour : IntervalDisplay

  data class Hours(val hours: Int) : IntervalDisplay

  data object Daily : IntervalDisplay

  data class Days(val days: Int) : IntervalDisplay
}

/** Pure display classification for common 5-field POSIX cron expressions (tested on pure JVM). */
internal sealed interface CronDisplay {
  data object Hourly : CronDisplay

  data class DailyAt(val hour: Int, val minute: Int) : CronDisplay

  data class WeekdaysAt(val hour: Int, val minute: Int) : CronDisplay

  data class Custom(val expression: String) : CronDisplay
}

/** Pure duration classification for completed schedule runs. */
internal sealed interface RunDurationDisplay {
  data class Seconds(val seconds: Long) : RunDurationDisplay

  data class MinutesSeconds(val minutes: Long, val seconds: Long) : RunDurationDisplay
}

/** Pure-Kotlin schedule & timestamp formatting helpers plus Android [Resources] adapters. */
internal object ScheduleFormat {
  private const val MINUTES_PER_HOUR = 60
  private const val MINUTES_PER_DAY = 24 * 60
  private const val SECONDS_PER_MINUTE = 60L
  private const val MILLIS_PER_SECOND = 1_000L

  fun classifyInterval(minutes: Int): IntervalDisplay = when {
    minutes % MINUTES_PER_DAY == 0 -> {
      val days = minutes / MINUTES_PER_DAY
      if (days == 1) IntervalDisplay.Daily else IntervalDisplay.Days(days)
    }

    minutes % MINUTES_PER_HOUR == 0 -> {
      val hours = minutes / MINUTES_PER_HOUR
      if (hours == 1) IntervalDisplay.SingleHour else IntervalDisplay.Hours(hours)
    }

    else -> IntervalDisplay.Minutes(minutes)
  }

  fun classifyCron(expression: String): CronDisplay {
    val trimmed = expression.trim()
    val lower = trimmed.lowercase(Locale.ROOT)
    return when (lower) {
      "@hourly", "0 * * * *" -> CronDisplay.Hourly
      "@daily", "@midnight" -> CronDisplay.DailyAt(hour = 0, minute = 0)
      else -> classifyFiveFieldCron(trimmed)
    }
  }

  private fun classifyFiveFieldCron(trimmed: String): CronDisplay {
    val parts = trimmed.split(Regex("\\s+"))
    if (parts.size != 5) return CronDisplay.Custom(trimmed)
    val minute = parts[0].toIntOrNull()
    val hour = parts[1].toIntOrNull()
    val validTime = minute != null && minute in 0..59 && hour != null && hour in 0..23
    return when {
      validTime && parts[2] == "*" && parts[3] == "*" && parts[4] == "*" -> CronDisplay.DailyAt(hour, minute)
      validTime && parts[2] == "*" && parts[3] == "*" && parts[4] == "1-5" -> CronDisplay.WeekdaysAt(hour, minute)
      else -> CronDisplay.Custom(trimmed)
    }
  }

  fun formatTimeOfDay(hour: Int, minute: Int): String = "%02d:%02d".format(Locale.US, hour, minute)

  fun classifyDuration(startedAt: Long, finishedAt: Long?): RunDurationDisplay? {
    val end = finishedAt ?: return null
    val totalSeconds = ((end - startedAt).coerceAtLeast(0L)) / MILLIS_PER_SECOND
    return if (totalSeconds < SECONDS_PER_MINUTE) {
      RunDurationDisplay.Seconds(totalSeconds)
    } else {
      RunDurationDisplay.MinutesSeconds(totalSeconds / SECONDS_PER_MINUTE, totalSeconds % SECONDS_PER_MINUTE)
    }
  }

  /**
   * Formats [epochMillis] concisely in [zoneId]: `HH:mm` when on the same calendar day as [nowMillis],
   * `MMM d, HH:mm` in the same year, or `MMM d, yyyy HH:mm` across years.
   */
  fun formatTimestamp(
    epochMillis: Long,
    nowMillis: Long,
    zoneId: ZoneId,
    locale: Locale = Locale.getDefault(),
  ): String {
    val target = Instant.ofEpochMilli(epochMillis).atZone(zoneId)
    val today = Instant.ofEpochMilli(nowMillis).atZone(zoneId)
    val pattern = when {
      target.toLocalDate() == today.toLocalDate() -> "HH:mm"
      target.year == today.year -> "MMM d, HH:mm"
      else -> "MMM d, yyyy HH:mm"
    }
    return DateTimeFormatter.ofPattern(pattern, locale).format(target)
  }

  /** Formats [epochMillis] as a local calendar date (`MMM d, yyyy`) for the One-Shot date picker row. */
  fun formatDate(epochMillis: Long, zoneId: ZoneId, locale: Locale = Locale.getDefault()): String =
    DateTimeFormatter.ofPattern("MMM d, yyyy", locale).format(Instant.ofEpochMilli(epochMillis).atZone(zoneId))

  /** Formats [epochMillis] as a 24-hour local clock time (`HH:mm`) for the One-Shot time picker row. */
  fun formatClock(epochMillis: Long, zoneId: ZoneId, locale: Locale = Locale.getDefault()): String =
    DateTimeFormatter.ofPattern("HH:mm", locale).format(Instant.ofEpochMilli(epochMillis).atZone(zoneId))

  fun formatSpec(spec: ScheduleSpec, resources: Resources, nowMillis: Long, zoneId: ZoneId): String = when (spec) {
    is ScheduleSpec.Once -> resources.getString(
      R.string.schedule_format_once,
      formatTimestamp(spec.triggerAtMillis, nowMillis, zoneId),
    )

    is ScheduleSpec.Interval -> when (val display = classifyInterval(spec.everyMinutes)) {
      is IntervalDisplay.Minutes -> resources.getString(R.string.schedule_format_every_minutes, display.minutes)
      IntervalDisplay.SingleHour -> resources.getString(R.string.schedule_format_every_hour)
      is IntervalDisplay.Hours -> resources.getString(R.string.schedule_format_every_hours, display.hours)
      IntervalDisplay.Daily -> resources.getString(R.string.schedule_format_daily)
      is IntervalDisplay.Days -> resources.getString(R.string.schedule_format_every_days, display.days)
    }

    is ScheduleSpec.Cron -> {
      val base = when (val display = classifyCron(spec.expression)) {
        CronDisplay.Hourly -> resources.getString(R.string.schedule_format_every_hour)

        is CronDisplay.DailyAt -> resources.getString(
          R.string.schedule_format_daily_at,
          formatTimeOfDay(display.hour, display.minute),
        )

        is CronDisplay.WeekdaysAt -> resources.getString(
          R.string.schedule_format_weekdays_at,
          formatTimeOfDay(display.hour, display.minute),
        )

        is CronDisplay.Custom -> resources.getString(R.string.schedule_format_cron, display.expression)
      }
      formatCronZoneSuffix(base, spec.zoneId, zoneId)
    }
  }

  /** Appends ` (<cronZoneId>)` when [cronZoneId] differs from the display [displayZone]. */
  internal fun formatCronZoneSuffix(base: String, cronZoneId: String, displayZone: ZoneId): String =
    if (cronZoneId.isNotBlank() && cronZoneId != displayZone.id) "$base ($cronZoneId)" else base

  /** Formats a [ScheduleProposalUi] recurrence using [formatSpec]. */
  fun formatProposalSpec(proposal: ScheduleProposalUi, resources: Resources, nowMillis: Long, zoneId: ZoneId): String {
    val spec = when (ScheduleKind.fromWire(proposal.kind)) {
      ScheduleKind.Interval -> ScheduleSpec.Interval(
        everyMinutes = proposal.everyMinutes ?: ScheduleSpec.MIN_INTERVAL_MINUTES,
        anchorMillis = nowMillis,
      )

      ScheduleKind.Cron -> ScheduleSpec.Cron(
        expression = proposal.cronExpression.orEmpty(),
        zoneId = proposal.timezone,
      )

      ScheduleKind.Once -> ScheduleSpec.Once(
        triggerAtMillis = proposal.onceTriggerAtMillis ?: nowMillis,
      )
    }
    return formatSpec(spec, resources, nowMillis, zoneId)
  }

  /** Builds a single-line `"<name> · <spec>"` message for dialog notifications and inbox summaries. */
  fun formatProposalSummary(
    proposal: ParsedScheduleProposal,
    resources: Resources,
    nowMillis: Long,
    zoneId: ZoneId,
  ): String {
    val spec = when (val s = proposal.spec) {
      is ParsedScheduleSpec.Interval -> ScheduleSpec.Interval(s.everyMinutes, nowMillis)
      is ParsedScheduleSpec.Cron -> ScheduleSpec.Cron(s.expression, s.zoneId)
      is ParsedScheduleSpec.Once -> ScheduleSpec.Once(s.triggerAtMillis)
    }
    return proposal.name + resources.getString(R.string.separator_dot) + formatSpec(spec, resources, nowMillis, zoneId)
  }

  fun formatDuration(startedAt: Long, finishedAt: Long?, resources: Resources): String? =
    when (val duration = classifyDuration(startedAt, finishedAt)) {
      null -> null

      is RunDurationDisplay.Seconds -> resources.getString(R.string.schedule_format_duration_seconds, duration.seconds)

      is RunDurationDisplay.MinutesSeconds -> resources.getString(
        R.string.schedule_format_duration_minutes,
        duration.minutes,
        duration.seconds,
      )
    }

  /** Summary subtitle for the Schedules row in Settings › Agent. */
  fun formatSettingsSummary(jobs: List<ScheduledJob>, resources: Resources, nowMillis: Long, zoneId: ZoneId): String {
    if (jobs.isEmpty()) return resources.getString(R.string.settings_schedules_summary)
    val enabledJobs = jobs.filter { it.enabled }
    if (enabledJobs.isEmpty()) return resources.getString(R.string.schedules_all_paused)
    val activeText = resources.getQuantityString(R.plurals.schedules_active_count, enabledJobs.size, enabledJobs.size)
    val nextTrigger = enabledJobs.mapNotNull { it.nextRunAt }.minOrNull() ?: return activeText
    val nextText = resources.getString(R.string.schedules_next_short, formatTimestamp(nextTrigger, nowMillis, zoneId))
    return activeText + resources.getString(R.string.separator_dot) + nextText
  }

  @StringRes
  fun statusLabelRes(status: ScheduleRunStatus): Int = when (status) {
    ScheduleRunStatus.Never -> R.string.schedule_status_never
    ScheduleRunStatus.Running -> R.string.schedule_status_running
    ScheduleRunStatus.Succeeded -> R.string.schedule_status_succeeded
    ScheduleRunStatus.Failed -> R.string.schedule_status_failed
    ScheduleRunStatus.Skipped -> R.string.schedule_status_skipped
    ScheduleRunStatus.Coalesced -> R.string.schedule_status_coalesced
    ScheduleRunStatus.Missed -> R.string.schedule_status_missed
    ScheduleRunStatus.TimedOut -> R.string.schedule_status_timed_out
  }
}
