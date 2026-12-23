package app.oopbot.schedule

import android.util.Log
import app.oopbot.agent.KeepAlive
import app.oopbot.core.model.OverlapPolicy
import app.oopbot.core.model.ScheduleRunStatus
import app.oopbot.core.model.ScheduleSpec
import app.oopbot.core.model.ScheduledJob
import app.oopbot.data.OopbotSqlException
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout

/** Outcome of a manual [ScheduleRunner.runNow] request so UI feedback matches overlap behavior. */
internal enum class RunNowOutcome {
  Started,
  Queued,
  Skipped,
  NotFound,
}

/** Outcome of executing one scheduled job via [ScheduledJobExecutor]. */
internal data class JobExecutionResult(
  val status: ScheduleRunStatus,
  val sessionPath: String? = null,
  val summary: String? = null,
  val error: String? = null,
)

/** Abstraction executing a single [ScheduledJob] (implemented by [AgentProcessJobExecutor] in production). */
internal fun interface ScheduledJobExecutor {
  /** Executes [job], reporting any created session file path via [onSessionPath] so timed-out runs retain it. */
  suspend fun execute(job: ScheduledJob, onSessionPath: (String) -> Unit): JobExecutionResult
}

/**
 * Coordinates headless execution of due scheduled jobs under [KeepAliveMode.Active] holds with per-job overlap guards,
 * a global concurrency cap ([MAX_CONCURRENT_RUNS]), and per-job timeouts so runaway runs cannot leak wake locks.
 */
@Suppress("LongParameterList")
internal class ScheduleRunner(
  private val repository: ScheduleRepository,
  private val keepAlive: KeepAlive,
  private val executor: ScheduledJobExecutor,
  private val scope: CoroutineScope,
  private val clock: () -> Long = System::currentTimeMillis,
  maxConcurrentRuns: Int = MAX_CONCURRENT_RUNS,
  private val isSessionUsable: (sessionPath: String, jobUpdatedAt: Long) -> Boolean = { _, _ -> true },
) {
  private val concurrency = Semaphore(maxConcurrentRuns.coerceAtLeast(1))
  private val stateLock = Any()
  private val runningJobIds = HashSet<String>()
  private val queuedRequireEnabled = HashMap<String, Boolean>()

  /**
   * Claims and dispatches all jobs due at [nowMillis]. Takes ownership of [initialHold] (acquired synchronously inside
   * [ScheduleAlarmReceiver.onReceive] while within Android's alarm FGS exemption window) and invokes [onDispatched]
   * once claiming and alarm re-arming finish (e.g. to release `BroadcastReceiver.PendingResult.finish()`).
   */
  fun dispatchDueJobs(
    initialHold: AutoCloseable? = null,
    nowMillis: Long = clock(),
    onDispatched: (() -> Unit)? = null,
  ): Job {
    if (!scope.isActive) {
      try {
        initialHold?.close()
      } finally {
        onDispatched?.invoke()
      }
      return Job().apply { cancel() }
    }
    val entered = AtomicBoolean(false)
    val launched = scope.launch {
      if (!entered.compareAndSet(false, true)) return@launch
      try {
        val dueJobs = repository.claimDueJobs(nowMillis)
        for (job in dueJobs) {
          launchJob(job, requireEnabled = true)
        }
      } finally {
        // Per-job holds are already acquired before this closes, so KeepAlive never dips to Standby/Off mid-handoff.
        try {
          initialHold?.close()
        } finally {
          onDispatched?.invoke()
        }
      }
    }
    launched.invokeOnCompletion {
      if (entered.compareAndSet(false, true)) {
        try {
          initialHold?.close()
        } finally {
          onDispatched?.invoke()
        }
      }
    }
    return launched
  }

  /** Manually executes [jobId] immediately without modifying its `nextRunAt` schedule. */
  suspend fun runNow(jobId: String): RunNowOutcome {
    repository.ensureInitialized()
    val job = repository.getJob(jobId) ?: return RunNowOutcome.NotFound
    return launchJob(job, requireEnabled = false)
  }

  private fun launchJob(job: ScheduledJob, requireEnabled: Boolean): RunNowOutcome {
    if (!scope.isActive) return RunNowOutcome.Skipped
    when (decideOverlap(job, requireEnabled)) {
      OverlapAction.Queued -> return RunNowOutcome.Queued

      OverlapAction.Coalesced -> {
        scope.launch {
          try {
            repository.recordInstantRun(
              jobId = job.id,
              atMillis = clock(),
              status = ScheduleRunStatus.Coalesced,
              sessionPath = job.sessionPath?.takeIf { isSessionUsable(it, job.updatedAt) },
              error = OVERLAP_COALESCE_ERROR,
              cwd = job.cwd,
              updateJobStatus = false,
            )
          } catch (error: OopbotSqlException) {
            Log.w(TAG, "Failed to record coalesced trigger for scheduled job '${job.name}' (${job.id})", error)
          }
        }
        return RunNowOutcome.Queued
      }

      OverlapAction.Skip -> {
        scope.launch {
          try {
            repository.recordInstantRun(
              jobId = job.id,
              atMillis = clock(),
              status = ScheduleRunStatus.Skipped,
              sessionPath = job.sessionPath?.takeIf { isSessionUsable(it, job.updatedAt) },
              error = OVERLAP_SKIP_ERROR,
              cwd = job.cwd,
              updateJobStatus = false,
            )
          } catch (error: OopbotSqlException) {
            Log.w(TAG, "Failed to record overlap skip for scheduled job '${job.name}' (${job.id})", error)
          }
        }
        return RunNowOutcome.Skipped
      }

      OverlapAction.Start -> Unit
    }

    // Acquire Active hold synchronously before launching coroutine so callers releasing initialHold never dip to Off.
    val jobHold = keepAlive.acquire("scheduled job: ${job.name}")
    val entered = AtomicBoolean(false)
    val launched = scope.launch {
      if (!entered.compareAndSet(false, true)) return@launch
      try {
        concurrency.withPermit {
          executeSingleRun(job, requireEnabled)
        }
      } finally {
        finishJobAndMaybeRunFollowUp(job, jobHold)
      }
    }
    launched.invokeOnCompletion {
      if (entered.compareAndSet(false, true)) {
        synchronized(stateLock) {
          runningJobIds.remove(job.id)
          queuedRequireEnabled.remove(job.id)
        }
        jobHold.close()
      }
    }
    return RunNowOutcome.Started
  }

  private fun decideOverlap(job: ScheduledJob, requireEnabled: Boolean): OverlapAction = synchronized(stateLock) {
    if (job.id in runningJobIds) {
      if (job.overlapPolicy == OverlapPolicy.Queue) {
        val existing = queuedRequireEnabled[job.id]
        queuedRequireEnabled[job.id] = if (existing == null) requireEnabled else (existing && requireEnabled)
        // First overlapping trigger queues the follow-up; later ones merge into it and are recorded Coalesced.
        if (existing == null) OverlapAction.Queued else OverlapAction.Coalesced
      } else {
        OverlapAction.Skip
      }
    } else {
      runningJobIds.add(job.id)
      OverlapAction.Start
    }
  }

  private suspend fun finishJobAndMaybeRunFollowUp(job: ScheduledJob, jobHold: AutoCloseable) {
    try {
      val followUpRequireEnabled = synchronized(stateLock) {
        runningJobIds.remove(job.id)
        queuedRequireEnabled.remove(job.id)
      }
      if (followUpRequireEnabled != null && scope.isActive) {
        val latest = runCatching { withContext(NonCancellable) { repository.getJob(job.id) } }.getOrNull()
        if (latest != null && (!followUpRequireEnabled || latest.enabled) && scope.isActive) {
          // Acquire queued run's hold before closing this run's hold so Active stays seamless.
          launchJob(latest, requireEnabled = followUpRequireEnabled)
        }
      }
    } finally {
      jobHold.close()
    }
  }

  private suspend fun executeSingleRun(job: ScheduledJob, requireEnabled: Boolean) {
    // Re-read after acquiring semaphore permit so jobs deleted/disabled while queued do not execute or trip FK errors.
    val current = repository.getJob(job.id) ?: return
    if (requireEnabled && !current.enabled && current.spec !is ScheduleSpec.Once) return

    // Never reopen or resurrect an archived or deleted bound chat; start a fresh session in job.cwd instead.
    val effectiveJob = if (current.sessionPath != null && !isSessionUsable(current.sessionPath, current.updatedAt)) {
      current.copy(sessionPath = null)
    } else {
      current
    }

    val startedAt = clock()
    val runId = repository.recordRunStart(
      jobId = effectiveJob.id,
      startedAt = startedAt,
      sessionPath = effectiveJob.sessionPath,
      cwd = effectiveJob.cwd,
    ) ?: return
    val timeoutMillis = effectiveJob.maxRunSeconds.toLong() * MILLIS_PER_SECOND
    val result = runExecutorWithTimeout(effectiveJob, runId, timeoutMillis)
    withContext(NonCancellable) {
      repository.recordRunFinish(
        runId = runId,
        jobId = effectiveJob.id,
        finishedAt = clock(),
        status = result.status,
        sessionPath = result.sessionPath ?: effectiveJob.sessionPath,
        summary = result.summary,
        error = result.error,
      )
    }
  }

  // Runner boundary: unexpected executor exceptions must still finalize the schedule_runs row instead of stranding it.
  @Suppress("TooGenericExceptionCaught")
  private suspend fun runExecutorWithTimeout(job: ScheduledJob, runId: Long, timeoutMillis: Long): JobExecutionResult {
    var observedSessionPath: String? = job.sessionPath
    return try {
      withTimeout(timeoutMillis) {
        executor.execute(job) { path -> observedSessionPath = path }
      }
    } catch (_: TimeoutCancellationException) {
      Log.w(TAG, "Scheduled job '${job.name}' (${job.id}) timed out after ${job.maxRunSeconds}s")
      JobExecutionResult(
        status = ScheduleRunStatus.TimedOut,
        sessionPath = observedSessionPath,
        error = "Timed out after ${job.maxRunSeconds}s",
      )
    } catch (cancelled: CancellationException) {
      withContext(NonCancellable) {
        repository.recordRunFinish(
          runId = runId,
          jobId = job.id,
          finishedAt = clock(),
          status = ScheduleRunStatus.Failed,
          sessionPath = observedSessionPath,
          summary = null,
          error = "Cancelled",
        )
      }
      throw cancelled
    } catch (error: Exception) {
      Log.w(TAG, "Scheduled job '${job.name}' (${job.id}) threw unexpected error", error)
      JobExecutionResult(
        status = ScheduleRunStatus.Failed,
        sessionPath = observedSessionPath,
        error = error.message ?: error.javaClass.simpleName,
      )
    }
  }

  private enum class OverlapAction { Start, Skip, Queued, Coalesced }

  companion object {
    const val MAX_CONCURRENT_RUNS = 2
    private const val MILLIS_PER_SECOND = 1_000L
    private const val TAG = "OOPBoT"
    private const val OVERLAP_SKIP_ERROR = "Previous run still active"
    private const val OVERLAP_COALESCE_ERROR = "Merged into the queued follow-up run"
  }
}
