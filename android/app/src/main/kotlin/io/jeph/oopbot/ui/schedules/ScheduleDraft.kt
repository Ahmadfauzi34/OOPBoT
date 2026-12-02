package io.jeph.oopbot.ui.schedules

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.listSaver
import io.jeph.oopbot.core.model.MisfirePolicy
import io.jeph.oopbot.core.model.NewScheduledJob
import io.jeph.oopbot.core.model.OverlapPolicy
import io.jeph.oopbot.core.model.ScheduleKind
import io.jeph.oopbot.core.model.ScheduleSpec
import io.jeph.oopbot.core.model.ScheduledJob
import io.jeph.oopbot.schedule.CronExpression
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
  val cronZoneId: String?,
  val onceTriggerAtMillis: Long,
  val reuseSession: Boolean,
  val reusableSessionPath: String?,
  val sessionCwd: String? = null,
  val overlapPolicy: OverlapPolicy,
  val misfirePolicy: MisfirePolicy,
  val maxRunSeconds: Int,
  val enabled: Boolean,
) {
  /** True when [reusableSessionPath] belongs to the currently selected [cwd] and may safely be reused. */
  val canReuseSession: Boolean
    get() = reusableSessionPath != null && (sessionCwd == null || normalizePath(cwd) == sessionCwd)

  /** True when [intervalMinutesText] parses to an in-range interval. */
  val isIntervalValid: Boolean
    get() = intervalMinutesText.trim().toIntOrNull()
      ?.let { it in ScheduleSpec.MIN_INTERVAL_MINUTES..ScheduleSpec.MAX_INTERVAL_MINUTES } == true

  /** Resolves the Cron evaluation zone, falling back safely to [fallbackZone] if unset or invalid. */
  fun effectiveCronZone(fallbackZone: ZoneId): ZoneId =
    cronZoneId?.takeIf { it.isNotBlank() }?.let { runCatching { ZoneId.of(it) }.getOrNull() } ?: fallbackZone

  /** Resets an explicit non-local Cron timezone back to [deviceZone]. */
  fun withDeviceCronZone(deviceZone: ZoneId): ScheduleDraft = copy(cronZoneId = deviceZone.id)

  /**
   * Updates the one-shot trigger timestamp. Moving a disabled past one-shot job into the future automatically
   * re-enables it so the *"pick a new time to enable it"* flow saves as enabled without an extra toggle.
   */
  fun withOnceTrigger(triggerAtMillis: Long, nowMillis: Long): ScheduleDraft {
    val autoEnable = !enabled && onceTriggerAtMillis <= nowMillis && triggerAtMillis > nowMillis
    return copy(onceTriggerAtMillis = triggerAtMillis, enabled = if (autoEnable) true else enabled)
  }

  /** Returns the first validation error blocking save, or `null` when valid. */
  fun validate(nowMillis: Long, zoneId: ZoneId): ScheduleDraftError? = when {
    name.isBlank() -> ScheduleDraftError.NameBlank
    cwd.isBlank() -> ScheduleDraftError.CwdBlank
    prompt.isBlank() -> ScheduleDraftError.PromptBlank
    else -> validateSpec(nowMillis, zoneId)
  }

  private fun validateSpec(nowMillis: Long, zoneId: ZoneId): ScheduleDraftError? = when (kind) {
    ScheduleKind.Interval -> if (isIntervalValid) null else ScheduleDraftError.IntervalOutOfBounds

    ScheduleKind.Cron -> when (val preview = previewCron(cronExpression, nowMillis, effectiveCronZone(zoneId), 1)) {
      is CronPreviewState.Invalid -> ScheduleDraftError.CronInvalid(preview.detail)
      is CronPreviewState.Valid -> null
    }

    ScheduleKind.Once -> if (enabled && onceTriggerAtMillis <= nowMillis) ScheduleDraftError.OnceInPast else null
  }

  /** Converts a validated draft into a [NewScheduledJob] for [io.jeph.oopbot.schedule.ScheduleRepository.createJob]. */
  fun toNewJob(nowMillis: Long, zoneId: ZoneId): NewScheduledJob {
    val specZone = if (kind == ScheduleKind.Cron) effectiveCronZone(zoneId) else zoneId
    return NewScheduledJob(
      name = name.trim(),
      cwd = cwd.trim(),
      sessionPath = effectiveSessionPath(),
      prompt = prompt.trim(),
      spec = buildSpec(existingSpec = null, nowMillis = nowMillis, zoneId = specZone),
      timezone = specZone.id,
      enabled = enabled,
      overlapPolicy = overlapPolicy,
      misfirePolicy = misfirePolicy,
      maxRunSeconds = maxRunSeconds,
    )
  }

  /**
   * Applies edited fields onto [existing], preserving `existing.engine`, keeping `Interval.anchorMillis` when
   * `everyMinutes` did not change, clearing `sessionPath` if `cwd` changed away from [sessionCwd], and preserving
   * `existing` runtime columns (which `ScheduleRepository.updateJob` also re-reads under its mutex).
   */
  fun applyTo(existing: ScheduledJob, nowMillis: Long, zoneId: ZoneId): ScheduledJob {
    val specZone = if (kind == ScheduleKind.Cron) effectiveCronZone(zoneId) else zoneId
    return existing.copy(
      name = name.trim(),
      cwd = cwd.trim(),
      sessionPath = effectiveSessionPath(),
      prompt = prompt.trim(),
      engine = existing.engine,
      spec = buildSpec(existingSpec = existing.spec, nowMillis = nowMillis, zoneId = specZone),
      timezone = specZone.id,
      enabled = enabled,
      overlapPolicy = overlapPolicy,
      misfirePolicy = misfirePolicy,
      maxRunSeconds = maxRunSeconds,
    )
  }

  private fun effectiveSessionPath(): String? = if (reuseSession && canReuseSession) reusableSessionPath else null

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
    private const val MORNING_HOUR = 8

    /** [Saver] so unsaved editor form state survives configuration changes and process death. */
    val Saver: Saver<ScheduleDraft, Any> = listSaver(
      save = { draft ->
        listOf(
          draft.name,
          draft.cwd,
          draft.prompt,
          draft.kind.name,
          draft.intervalMinutesText,
          draft.cronExpression,
          draft.cronZoneId,
          draft.onceTriggerAtMillis,
          draft.reuseSession,
          draft.reusableSessionPath,
          draft.overlapPolicy.name,
          draft.misfirePolicy.name,
          draft.maxRunSeconds,
          draft.enabled,
          draft.sessionCwd,
        )
      },
      restore = { saved ->
        ScheduleDraft(
          name = saved[0] as String,
          cwd = saved[1] as String,
          prompt = saved[2] as String,
          kind = ScheduleKind.valueOf(saved[3] as String),
          intervalMinutesText = saved[4] as String,
          cronExpression = saved[5] as String,
          cronZoneId = saved[6] as String?,
          onceTriggerAtMillis = saved[7] as Long,
          reuseSession = saved[8] as Boolean,
          reusableSessionPath = saved[9] as String?,
          sessionCwd = saved.getOrNull(14) as String?,
          overlapPolicy = OverlapPolicy.valueOf(saved[10] as String),
          misfirePolicy = MisfirePolicy.valueOf(saved[11] as String),
          maxRunSeconds = saved[12] as Int,
          enabled = saved[13] as Boolean,
        )
      },
    )

    fun empty(defaultCwd: String, nowMillis: Long): ScheduleDraft = ScheduleDraft(
      name = "",
      cwd = defaultCwd,
      prompt = "",
      kind = ScheduleKind.Interval,
      intervalMinutesText = DEFAULT_INTERVAL_MINUTES.toString(),
      cronExpression = DEFAULT_CRON_EXPRESSION,
      cronZoneId = null,
      onceTriggerAtMillis = truncateToMinute(nowMillis + DEFAULT_ONCE_LEAD_MILLIS),
      reuseSession = false,
      reusableSessionPath = null,
      sessionCwd = null,
      overlapPolicy = OverlapPolicy.Skip,
      misfirePolicy = MisfirePolicy.Skip,
      maxRunSeconds = ScheduleSpec.DEFAULT_MAX_RUN_SECONDS,
      enabled = true,
    )

    fun fromJob(job: ScheduledJob, nowMillis: Long, latestRunSessionPath: String? = null): ScheduleDraft {
      val defaultOnce = truncateToMinute(nowMillis + DEFAULT_ONCE_LEAD_MILLIS)
      val reusable = job.sessionPath ?: latestRunSessionPath
      val cronZone = (job.spec as? ScheduleSpec.Cron)?.zoneId?.takeIf { it.isNotBlank() }
        ?: job.timezone.takeIf { it.isNotBlank() }
      return ScheduleDraft(
        name = job.name,
        cwd = job.cwd,
        prompt = job.prompt,
        kind = job.spec.kind,
        intervalMinutesText = (job.spec as? ScheduleSpec.Interval)?.everyMinutes?.toString()
          ?: DEFAULT_INTERVAL_MINUTES.toString(),
        cronExpression = (job.spec as? ScheduleSpec.Cron)?.expression ?: DEFAULT_CRON_EXPRESSION,
        cronZoneId = cronZone,
        onceTriggerAtMillis = (job.spec as? ScheduleSpec.Once)?.triggerAtMillis ?: defaultOnce,
        reuseSession = job.sessionPath != null,
        reusableSessionPath = reusable,
        sessionCwd = if (reusable != null) normalizePath(job.cwd) else null,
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

    /**
     * Picks the most recent run session path eligible for reuse in [jobCwd], skipping sessions known to belong to a
     * different workspace so moving a job's `cwd` never re-offers stale cross-workspace transcripts.
     */
    fun resolveReusableSession(
      jobCwd: String,
      runSessionPaths: Iterable<String>,
      sessionCwdByPath: Map<String, String>,
    ): String? {
      val targetCwd = normalizePath(jobCwd)
      return runSessionPaths.firstOrNull { path ->
        val knownCwd = sessionCwdByPath[path]
        knownCwd == null || normalizePath(knownCwd) == targetCwd
      }
    }

    private fun truncateToMinute(epochMillis: Long): Long =
      Instant.ofEpochMilli(epochMillis).truncatedTo(ChronoUnit.MINUTES).toEpochMilli()

    private fun normalizePath(raw: String): String = raw.trim().let { if (it == "/") "/" else it.trimEnd('/') }
  }
}
