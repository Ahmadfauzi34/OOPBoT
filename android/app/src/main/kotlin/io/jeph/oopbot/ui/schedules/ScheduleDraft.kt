package io.jeph.oopbot.ui.schedules

import androidx.compose.runtime.Immutable
import io.jeph.oopbot.schedule.CronExpression
import io.jeph.oopbot.schedule.MisfirePolicy
import io.jeph.oopbot.schedule.NewScheduledJob
import io.jeph.oopbot.schedule.OverlapPolicy
import io.jeph.oopbot.schedule.ScheduleKind
import io.jeph.oopbot.schedule.ScheduleSpec
import io.jeph.oopbot.schedule.ScheduledJob
import java.time.Instant
import java.time.ZoneId
import java.time.temporal.ChronoUnit

/** Validation error for [ScheduleDraft], mapped to localized strings in the editor UI. */
@Immutable
internal sealed interface ScheduleDraftError {
  data object NameBlank : ScheduleDraftError

  data object CwdBlank : ScheduleDraftError

  data object PromptBlank : ScheduleDraftError

  data object IntervalOutOfBounds : ScheduleDraftError

  data class CronInvalid(val detail: String) : ScheduleDraftError

  data object OnceInPast : ScheduleDraftError
}

/** Live preview state for the 5-field POSIX cron input in [ScheduleEditorScreen]. */
@Immutable
internal sealed interface CronPreviewState {
  @Immutable
  data class Valid(val upcomingMillis: List<Long>) : CronPreviewState

  @Immutable
  data class Invalid(val detail: String) : CronPreviewState
}

/** Immutable editor form state bridging [ScheduledJob] persistence with Compose form inputs. */
@Immutable
internal data class ScheduleDraft(
  val name: String,
  val cwd: String,
  val prompt: String,
  val kind: ScheduleKind,
  val intervalMinutesText: String,
  val cronExpression: String,
  val onceTriggerAtMillis: Long,
  val reuseSession: Boolean,
  val reusableSessionPath: String?,
  val overlapPolicy: OverlapPolicy,
  val misfirePolicy: MisfirePolicy,
  val maxRunSeconds: Int,
  val enabled: Boolean,
) {
  /** Returns the first validation error blocking save, or `null` when valid. */
  fun validate(nowMillis: Long, zoneId: ZoneId): ScheduleDraftError? = when {
    name.isBlank() -> ScheduleDraftError.NameBlank
    cwd.isBlank() -> ScheduleDraftError.CwdBlank
    prompt.isBlank() -> ScheduleDraftError.PromptBlank
    else -> validateSpec(nowMillis, zoneId)
  }

  private fun validateSpec(nowMillis: Long, zoneId: ZoneId): ScheduleDraftError? = when (kind) {
    ScheduleKind.Interval -> {
      val minutes = intervalMinutesText.trim().toIntOrNull()
      if (minutes == null || minutes !in ScheduleSpec.MIN_INTERVAL_MINUTES..ScheduleSpec.MAX_INTERVAL_MINUTES) {
        ScheduleDraftError.IntervalOutOfBounds
      } else {
        null
      }
    }

    ScheduleKind.Cron -> when (val preview = previewCron(cronExpression, nowMillis, zoneId, count = 1)) {
      is CronPreviewState.Invalid -> ScheduleDraftError.CronInvalid(preview.detail)
      is CronPreviewState.Valid -> null
    }

    ScheduleKind.Once -> if (onceTriggerAtMillis <= nowMillis) ScheduleDraftError.OnceInPast else null
  }

  /** Converts a validated draft into a [NewScheduledJob] for [io.jeph.oopbot.schedule.ScheduleRepository.createJob]. */
  fun toNewJob(nowMillis: Long, zoneId: ZoneId): NewScheduledJob = NewScheduledJob(
    name = name.trim(),
    cwd = cwd.trim(),
    sessionPath = if (reuseSession) reusableSessionPath else null,
    prompt = prompt.trim(),
    spec = buildSpec(existingSpec = null, nowMillis = nowMillis, zoneId = zoneId),
    timezone = zoneId.id,
    enabled = enabled,
    overlapPolicy = overlapPolicy,
    misfirePolicy = misfirePolicy,
    maxRunSeconds = maxRunSeconds,
  )

  /**
   * Applies edited fields onto [existing], preserving `existing.engine`, keeping `Interval.anchorMillis` when
   * `everyMinutes` did not change, and preserving `existing` runtime columns (which `ScheduleRepository.updateJob`
   * also re-reads under its mutex).
   */
  fun applyTo(existing: ScheduledJob, nowMillis: Long, zoneId: ZoneId): ScheduledJob {
    val targetZone = if (kind == ScheduleKind.Cron && existing.spec is ScheduleSpec.Cron) {
      existing.timezone.ifBlank { zoneId.id }
    } else {
      zoneId.id
    }
    val specZone = runCatching { ZoneId.of(targetZone) }.getOrElse { zoneId }
    return existing.copy(
      name = name.trim(),
      cwd = cwd.trim(),
      sessionPath = if (reuseSession) reusableSessionPath else null,
      prompt = prompt.trim(),
      engine = existing.engine,
      spec = buildSpec(existingSpec = existing.spec, nowMillis = nowMillis, zoneId = specZone),
      timezone = targetZone,
      enabled = enabled,
      overlapPolicy = overlapPolicy,
      misfirePolicy = misfirePolicy,
      maxRunSeconds = maxRunSeconds,
    )
  }

  private fun buildSpec(existingSpec: ScheduleSpec?, nowMillis: Long, zoneId: ZoneId): ScheduleSpec = when (kind) {
    ScheduleKind.Once -> ScheduleSpec.Once(onceTriggerAtMillis)

    ScheduleKind.Interval -> {
      val minutes = intervalMinutesText.trim().toInt()
      val anchor = if (existingSpec is ScheduleSpec.Interval && existingSpec.everyMinutes == minutes) {
        existingSpec.anchorMillis
      } else {
        nowMillis
      }
      ScheduleSpec.Interval(everyMinutes = minutes, anchorMillis = anchor)
    }

    ScheduleKind.Cron -> ScheduleSpec.Cron(expression = cronExpression.trim(), zoneId = zoneId.id)
  }

  companion object {
    const val DEFAULT_INTERVAL_MINUTES = 60
    const val DEFAULT_CRON_EXPRESSION = "0 8 * * *"
    private const val DEFAULT_ONCE_LEAD_MILLIS = 60 * 60_000L

    fun empty(defaultCwd: String, nowMillis: Long): ScheduleDraft = ScheduleDraft(
      name = "",
      cwd = defaultCwd,
      prompt = "",
      kind = ScheduleKind.Interval,
      intervalMinutesText = DEFAULT_INTERVAL_MINUTES.toString(),
      cronExpression = DEFAULT_CRON_EXPRESSION,
      onceTriggerAtMillis = roundUpToMinute(nowMillis + DEFAULT_ONCE_LEAD_MILLIS),
      reuseSession = false,
      reusableSessionPath = null,
      overlapPolicy = OverlapPolicy.Skip,
      misfirePolicy = MisfirePolicy.Skip,
      maxRunSeconds = ScheduleSpec.DEFAULT_MAX_RUN_SECONDS,
      enabled = true,
    )

    fun fromJob(job: ScheduledJob, nowMillis: Long, latestRunSessionPath: String? = null): ScheduleDraft {
      val defaultOnce = roundUpToMinute(nowMillis + DEFAULT_ONCE_LEAD_MILLIS)
      val reusable = job.sessionPath ?: latestRunSessionPath
      return ScheduleDraft(
        name = job.name,
        cwd = job.cwd,
        prompt = job.prompt,
        kind = job.spec.kind,
        intervalMinutesText = (job.spec as? ScheduleSpec.Interval)?.everyMinutes?.toString()
          ?: DEFAULT_INTERVAL_MINUTES.toString(),
        cronExpression = (job.spec as? ScheduleSpec.Cron)?.expression ?: DEFAULT_CRON_EXPRESSION,
        onceTriggerAtMillis = (job.spec as? ScheduleSpec.Once)?.triggerAtMillis ?: defaultOnce,
        reuseSession = job.sessionPath != null,
        reusableSessionPath = reusable,
        overlapPolicy = job.overlapPolicy,
        misfirePolicy = job.misfirePolicy,
        maxRunSeconds = job.maxRunSeconds,
        enabled = job.enabled,
      )
    }

    /** Parses [expression] and computes up to [count] upcoming trigger timestamps in [zoneId]. */
    fun previewCron(expression: String, nowMillis: Long, zoneId: ZoneId, count: Int = 3): CronPreviewState {
      val parsed = try {
        CronExpression.parse(expression)
      } catch (error: IllegalArgumentException) {
        return CronPreviewState.Invalid(error.message.orEmpty())
      }
      val results = ArrayList<Long>(count)
      var cursor = nowMillis
      repeat(count) {
        val next = parsed.nextAfter(cursor, zoneId) ?: return@repeat
        results += next
        cursor = next
      }
      return if (results.isEmpty()) {
        CronPreviewState.Invalid("No upcoming matches")
      } else {
        CronPreviewState.Valid(results)
      }
    }

    /** Computes `tomorrow at 08:00` local time in [zoneId] for the one-shot quick preset. */
    fun tomorrowMorningMillis(nowMillis: Long, zoneId: ZoneId): Long = Instant.ofEpochMilli(nowMillis)
      .atZone(zoneId)
      .toLocalDate()
      .plusDays(1)
      .atTime(MORNING_HOUR, 0)
      .atZone(zoneId)
      .toInstant()
      .toEpochMilli()

    private fun roundUpToMinute(epochMillis: Long): Long =
      Instant.ofEpochMilli(epochMillis).truncatedTo(ChronoUnit.MINUTES).toEpochMilli()

    private const val MORNING_HOUR = 8
  }
}
