package app.oopbot.schedule

import app.oopbot.core.model.NewScheduledJob
import app.oopbot.core.model.OopbotHome
import app.oopbot.core.model.ScheduleRun
import app.oopbot.core.model.ScheduleRunStatus
import app.oopbot.core.model.ScheduleSpec
import app.oopbot.core.model.ScheduledJob
import app.oopbot.core.model.belongsToSession
import app.oopbot.data.ScheduleDbStore
import java.time.ZoneId
import java.util.UUID
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/** Injectable time & timezone source for deterministic testing. */
internal class ScheduleClock(
  val nowMillis: () -> Long = System::currentTimeMillis,
  val systemZoneId: () -> String = { ZoneId.systemDefault().id },
)

/**
 * Single source of truth for scheduled jobs, serializing SQLite mutations and single-alarm [AlarmScheduler] updates
 * off the main thread.
 */
internal class ScheduleRepository(
  private val store: ScheduleDbStore,
  private val alarmScheduler: AlarmScheduler,
  private val preferExactAlarms: StateFlow<Boolean>,
  scope: CoroutineScope,
  private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
  private val clock: ScheduleClock = ScheduleClock(),
) {
  private val mutex = Mutex()

  @Volatile
  private var initialized = false

  private val hydratedState = MutableStateFlow(false)
  private val jobsState = MutableStateFlow<List<ScheduledJob>>(emptyList())

  /** True once the initial SQLite load completes so UI screens don't flash empty/deleted state on process restore. */
  val hydrated: StateFlow<Boolean> = hydratedState.asStateFlow()

  /** Current list of configured jobs for UI observers. */
  val jobs: StateFlow<List<ScheduledJob>> = jobsState.asStateFlow()

  init {
    scope.launch(ioDispatcher) {
      preferExactAlarms.collect {
        if (initialized) resyncAlarm()
      }
    }
  }

  /** Recovers interrupted `running` records once, loads jobs into [jobs], and arms/cancels the wake alarm. */
  suspend fun ensureInitialized() {
    mutex.withLock {
      if (initialized) return
      withContext(ioDispatcher) {
        store.recoverInterruptedRuns(clock.nowMillis(), INTERRUPTED_ERROR)
        refreshAndSyncAlarmLocked()
        initialized = true
      }
    }
  }

  /** Validates and creates a new job, computing its initial `nextRunAt` and syncing the wake alarm. */
  suspend fun createJob(draft: NewScheduledJob): ScheduledJob = mutex.withLock {
    ensureInitializedLocked()
    validateJobFields(draft.name, draft.cwd, draft.prompt)
    val now = clock.nowMillis()
    val (timezone, normalizedSpec) = normalizeTimezoneAndSpec(draft.timezone, draft.spec)
    ScheduleCalculator.validate(normalizedSpec, timezone)
    val clampedMaxRun = draft.maxRunSeconds.coerceIn(
      ScheduleSpec.MIN_MAX_RUN_SECONDS,
      ScheduleSpec.MAX_MAX_RUN_SECONDS,
    )
    val nextRunAt = if (draft.enabled) ScheduleCalculator.nextTriggerAfter(normalizedSpec, now) else null
    val effectiveEnabled = if (normalizedSpec is ScheduleSpec.Once) {
      draft.enabled && nextRunAt != null
    } else {
      draft.enabled
    }
    val job = ScheduledJob(
      id = UUID.randomUUID().toString(),
      name = draft.name.trim(),
      cwd = draft.cwd.trim(),
      sessionPath = draft.sessionPath,
      creatorSessionPath = draft.creatorSessionPath,
      prompt = draft.prompt.trim(),
      engine = draft.engine?.takeIf { it.isNotBlank() },
      spec = normalizedSpec,
      timezone = timezone,
      enabled = effectiveEnabled,
      overlapPolicy = draft.overlapPolicy,
      misfirePolicy = draft.misfirePolicy,
      maxRunSeconds = clampedMaxRun,
      nextRunAt = nextRunAt,
      createdAt = now,
      updatedAt = now,
    )
    withContext(ioDispatcher) {
      store.upsertJob(job)
      refreshAndSyncAlarmLocked()
    }
    job
  }

  /**
   * Validates and updates an existing job in place (preserving run history AND live `lastRunAt`/`lastStatus`/
   * `lastError`/`createdAt` fields from SQLite), normalizing timezone and recomputing `nextRunAt`.
   * Returns `null` without resurrecting the row if [job] was deleted concurrently.
   */
  suspend fun updateJob(job: ScheduledJob): ScheduledJob? = mutex.withLock {
    ensureInitializedLocked()
    validateJobFields(job.name, job.cwd, job.prompt)
    val now = clock.nowMillis()
    val (timezone, normalizedSpec) = normalizeTimezoneAndSpec(job.timezone, job.spec)
    ScheduleCalculator.validate(normalizedSpec, timezone)
    val clampedMaxRun = job.maxRunSeconds.coerceIn(
      ScheduleSpec.MIN_MAX_RUN_SECONDS,
      ScheduleSpec.MAX_MAX_RUN_SECONDS,
    )
    val nextRunAt = if (job.enabled) ScheduleCalculator.nextTriggerAfter(normalizedSpec, now) else null
    val effectiveEnabled = if (normalizedSpec is ScheduleSpec.Once) job.enabled && nextRunAt != null else job.enabled
    withContext(ioDispatcher) {
      val existing = store.getJob(job.id) ?: return@withContext null
      val updated = job.copy(
        name = job.name.trim(),
        cwd = job.cwd.trim(),
        prompt = job.prompt.trim(),
        engine = job.engine?.takeIf { it.isNotBlank() },
        spec = normalizedSpec,
        timezone = timezone,
        maxRunSeconds = clampedMaxRun,
        enabled = effectiveEnabled,
        nextRunAt = nextRunAt,
        lastRunAt = existing.lastRunAt,
        lastStatus = existing.lastStatus,
        lastError = existing.lastError,
        creatorSessionPath = existing.creatorSessionPath,
        createdAt = existing.createdAt,
        updatedAt = now,
      )
      store.upsertJob(updated)
      refreshAndSyncAlarmLocked()
      updated
    }
  }

  /** Toggles [enabled] on [jobId], recomputing `nextRunAt` when re-enabling, and syncs the wake alarm. */
  suspend fun setEnabled(jobId: String, enabled: Boolean): ScheduledJob? = mutex.withLock {
    ensureInitializedLocked()
    val now = clock.nowMillis()
    withContext(ioDispatcher) {
      val current = store.getJob(jobId) ?: return@withContext null
      val nextRun = if (enabled) ScheduleCalculator.nextTriggerAfter(current.spec, now) else null
      val effectiveEnabled = if (current.spec is ScheduleSpec.Once) enabled && nextRun != null else enabled
      store.updateJobScheduleState(jobId, nextRun, effectiveEnabled, now)
      refreshAndSyncAlarmLocked()
      store.getJob(jobId)
    }
  }

  /** Deletes [jobId] (and its cascaded `schedule_runs` history) and resyncs the wake alarm. */
  suspend fun deleteJob(jobId: String) = mutex.withLock {
    ensureInitializedLocked()
    withContext(ioDispatcher) {
      store.deleteJob(jobId)
      refreshAndSyncAlarmLocked()
    }
  }

  /** Jobs belonging to the chat owning [activeSessionPath] (created there or bound to run there). */
  suspend fun listJobsForSession(activeSessionPath: String): List<ScheduledJob> = mutex.withLock {
    ensureInitializedLocked()
    withContext(ioDispatcher) {
      store.listJobs().filter { it.belongsToSession(activeSessionPath) }
    }
  }

  /**
   * Deletes [jobId] only when it belongs to the chat owning [activeSessionPath], checked and deleted under the
   * same lock so ownership cannot change between check and delete. Returns the deleted job, or null when no such
   * job belongs to that chat (unknown id and another chat's job are indistinguishable to the caller).
   */
  suspend fun cancelJobForSession(jobId: String, activeSessionPath: String): ScheduledJob? = mutex.withLock {
    ensureInitializedLocked()
    withContext(ioDispatcher) {
      val job = store.getJob(jobId)?.takeIf { it.belongsToSession(activeSessionPath) }
        ?: return@withContext null
      store.deleteJob(job.id)
      refreshAndSyncAlarmLocked()
      job
    }
  }

  /**
   * Unbinds any scheduled jobs referencing deleted [sessionPaths] so subsequent runs start a fresh chat instead of
   * resurrecting deleted `.jsonl` transcripts.
   */
  suspend fun clearSessionPaths(sessionPaths: Collection<String>): Int = mutex.withLock {
    if (sessionPaths.isEmpty()) return@withLock 0
    ensureInitializedLocked()
    val now = clock.nowMillis()
    withContext(ioDispatcher) {
      // Jobs recorded against the pre-system/ spelling unbind too.
      val expanded = sessionPaths.flatMap {
        listOf(OopbotHome.canonicalSessionPath(it), OopbotHome.legacySessionPath(it))
      }.distinct()
      val cleared = store.clearSessionPaths(expanded, now)
      if (cleared > 0) refreshSnapshotLocked()
      cleared
    }
  }

  suspend fun getJob(jobId: String): ScheduledJob? = withContext(ioDispatcher) {
    store.getJob(jobId)
  }

  suspend fun listRuns(jobId: String, limit: Int = ScheduleDbStore.MAX_RUNS_PER_JOB): List<ScheduleRun> =
    withContext(ioDispatcher) { store.listRuns(jobId, limit) }

  /**
   * Atomically claims all enabled jobs due at or before [nowMillis], advancing each job's `nextRunAt` (and recording
   * missed triggers under [MisfirePolicy.Skip]) BEFORE execution starts so the next alarm is always persisted.
   */
  suspend fun claimDueJobs(nowMillis: Long = clock.nowMillis()): List<ScheduledJob> = mutex.withLock {
    ensureInitializedLocked()
    val exactActive = preferExactAlarms.value && alarmScheduler.canScheduleExactAlarms()
    val graceMillis = ScheduleCalculator.misfireGraceMillis(exactActive)
    withContext(ioDispatcher) {
      val due = store.listDueJobs(nowMillis)
      val toRun = mutableListOf<ScheduledJob>()
      for (job in due) {
        val eval = ScheduleCalculator.evaluateDue(job, nowMillis, graceMillis)
        if (eval.missed) {
          store.recordInstantRun(
            jobId = job.id,
            atMillis = nowMillis,
            status = ScheduleRunStatus.Missed,
            sessionPath = null,
            error = MISSED_ERROR,
            cwd = job.cwd,
          )
          store.updateJobScheduleState(job.id, eval.nextRunAt, eval.enabled, nowMillis)
        } else {
          store.updateJobScheduleState(job.id, eval.nextRunAt, eval.enabled, nowMillis)
          if (eval.shouldRun) toRun += job
        }
      }
      refreshAndSyncAlarmLocked()
      toRun
    }
  }

  /** Re-arms the single wake alarm after boot or app update without altering stored `nextRunAt` values. */
  suspend fun resyncAfterBoot() = mutex.withLock {
    ensureInitializedLocked()
    withContext(ioDispatcher) { refreshAndSyncAlarmLocked() }
  }

  /** Recomputes `nextRunAt` for enabled jobs after `ACTION_TIMEZONE_CHANGED` or `ACTION_TIME_CHANGED`. */
  suspend fun recomputeForClockChange(timezoneChanged: Boolean) = mutex.withLock {
    ensureInitializedLocked()
    val now = clock.nowMillis()
    val zone = clock.systemZoneId()
    withContext(ioDispatcher) {
      for (job in store.listJobs()) {
        if (!job.enabled) continue
        val recomputed = ScheduleCalculator.recomputeForClockChange(job, now, zone, timezoneChanged)
        if (recomputed != job) store.upsertJob(recomputed)
      }
      refreshAndSyncAlarmLocked()
    }
  }

  suspend fun recordRunStart(jobId: String, startedAt: Long, sessionPath: String?, cwd: String? = null): Long? =
    mutex.withLock {
      ensureInitializedLocked()
      withContext(ioDispatcher) {
        val runId = store.recordRunStart(jobId, startedAt, sessionPath, cwd)
        refreshSnapshotLocked()
        runId
      }
    }

  @Suppress("LongParameterList")
  suspend fun recordInstantRun(
    jobId: String,
    atMillis: Long,
    status: ScheduleRunStatus,
    sessionPath: String? = null,
    summary: String? = null,
    error: String? = null,
    cwd: String? = null,
    updateJobStatus: Boolean = true,
  ): Long? = mutex.withLock {
    ensureInitializedLocked()
    withContext(ioDispatcher) {
      val runId = store.recordInstantRun(
        jobId = jobId,
        atMillis = atMillis,
        status = status,
        sessionPath = sessionPath,
        summary = summary,
        error = error,
        cwd = cwd,
        updateJobStatus = updateJobStatus,
      )
      refreshSnapshotLocked()
      runId
    }
  }

  suspend fun recordRunFinish(
    runId: Long,
    jobId: String,
    finishedAt: Long,
    status: ScheduleRunStatus,
    sessionPath: String?,
    summary: String?,
    error: String?,
  ) = mutex.withLock {
    ensureInitializedLocked()
    withContext(ioDispatcher) {
      store.recordRunFinish(runId, jobId, finishedAt, status, sessionPath, summary, error)
      refreshSnapshotLocked()
    }
  }

  private fun validateJobFields(name: String, cwd: String, prompt: String) {
    require(name.isNotBlank()) { "Schedule name must not be blank" }
    require(cwd.isNotBlank()) { "Schedule workspace cwd must not be blank" }
    require(prompt.isNotBlank()) { "Schedule prompt must not be blank" }
  }

  private fun normalizeTimezoneAndSpec(rawTimezone: String, spec: ScheduleSpec): Pair<String, ScheduleSpec> {
    val timezone = rawTimezone.ifBlank { clock.systemZoneId() }
    val normalizedSpec = when (spec) {
      is ScheduleSpec.Cron -> spec.copy(zoneId = spec.zoneId.ifBlank { timezone })
      is ScheduleSpec.Once, is ScheduleSpec.Interval -> spec
    }
    return timezone to normalizedSpec
  }

  /** Re-syncs the wake alarm (exact vs inexact) without recomputing `nextRunAt` values. */
  suspend fun resyncAlarm() = mutex.withLock {
    ensureInitializedLocked()
    withContext(ioDispatcher) {
      alarmScheduler.sync(store.nextTriggerAt(), preferExactAlarms.value, hasEnabledJobs = store.hasEnabledJobs())
    }
  }

  private suspend fun ensureInitializedLocked() {
    if (initialized) return
    withContext(ioDispatcher) {
      store.recoverInterruptedRuns(clock.nowMillis(), INTERRUPTED_ERROR)
      refreshAndSyncAlarmLocked()
      initialized = true
    }
  }

  private fun refreshAndSyncAlarmLocked() {
    val all = refreshSnapshotLocked()
    alarmScheduler.sync(
      nextTriggerAtMillis = store.nextTriggerAt(),
      preferExact = preferExactAlarms.value,
      hasEnabledJobs = all.any { it.enabled },
    )
  }

  private fun refreshSnapshotLocked(): List<ScheduledJob> {
    val all = store.listJobs()
    jobsState.value = all
    hydratedState.value = true
    return all
  }

  private companion object {
    const val INTERRUPTED_ERROR = "Interrupted by process stop"
    const val MISSED_ERROR = "Missed schedule window"
  }
}
