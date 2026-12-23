package app.oopbot.schedule

import app.oopbot.agent.KeepAlive
import app.oopbot.agent.KeepAliveMode
import app.oopbot.core.model.NewScheduledJob
import app.oopbot.core.model.OverlapPolicy
import app.oopbot.core.model.ScheduleRunStatus
import app.oopbot.core.model.ScheduleSpec
import app.oopbot.data.JdbcSqlDb
import app.oopbot.data.ScheduleDbStore
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ScheduleRunnerTest {
  private val sqlDb = JdbcSqlDb()
  private val store = ScheduleDbStore(sqlDb)

  @After
  fun tearDown() {
    sqlDb.close()
  }

  @Test
  fun missedRunsOmitBoundSessionPathAndPreserveJobCwd() = runTest {
    val harness = createHarness(this)
    harness.now = 5_000L
    val job = harness.repository.createJob(
      NewScheduledJob(
        name = "Bound Missed",
        cwd = "/w/missed",
        sessionPath = "/s/archived.jsonl",
        prompt = "check",
        spec = ScheduleSpec.Interval(everyMinutes = 60, anchorMillis = 10_000L),
        timezone = "UTC",
      ),
    )

    // Claim 2 hours late (beyond Doze grace) -> MisfirePolicy.Skip records Missed with sessionPath = null.
    val toRun = harness.repository.claimDueJobs(nowMillis = 10_000L + 2 * 60 * 60_000L)
    assertTrue(toRun.isEmpty())
    val missed = harness.repository.listRuns(job.id).single()
    assertEquals(ScheduleRunStatus.Missed, missed.status)
    assertEquals(null, missed.sessionPath)
    assertEquals("/w/missed", missed.cwd)
  }

  @Test
  fun dispatchHandsOffInitialHoldWithoutDipAndAdvancesNextRunBeforeExecution() = runTest {
    val started = CompletableDeferred<Unit>()
    val finishGate = CompletableDeferred<Unit>()
    val dispatched = AtomicInteger(0)
    val harness = createHarness(this) { job, _ ->
      // nextRunAt must ALREADY be advanced & next alarm armed before execution finishes.
      val persisted = store.getJob(job.id)
      assertEquals(10_000L + 15 * 60_000L, persisted?.nextRunAt)
      started.complete(Unit)
      finishGate.await()
      JobExecutionResult(
        status = ScheduleRunStatus.Succeeded,
        sessionPath = "/s/new.jsonl",
        summary = "Done!",
      )
    }

    harness.now = 5_000L
    val job = harness.repository.createJob(intervalDraft("brief", everyMinutes = 15, anchorMillis = 10_000L))
    assertEquals(10_000L, job.nextRunAt)
    assertEquals(10_000L, harness.alarmDriver.lastTriggerAt)

    // Simulate AlarmReceiver acquiring Active hold synchronously before dispatchDueJobs.
    harness.now = 10_500L
    val initialHold = harness.keepAlive.acquire("alarm")
    harness.runner.dispatchDueJobs(
      initialHold = initialHold,
      nowMillis = harness.now,
      onDispatched = { dispatched.incrementAndGet() },
    )
    runCurrent()
    started.await()

    // onDispatched fired once claim/re-arm finished (without waiting for agent run) and Active never dipped.
    assertEquals(1, dispatched.get())
    assertEquals(listOf(KeepAliveMode.Active), harness.modeTransitions)
    assertEquals(10_000L + 15 * 60_000L, harness.alarmDriver.lastTriggerAt)

    finishGate.complete(Unit)
    runCurrent()

    assertEquals(listOf(KeepAliveMode.Active, KeepAliveMode.Off), harness.modeTransitions)
    val run = harness.repository.listRuns(job.id).single()
    assertEquals(ScheduleRunStatus.Succeeded, run.status)
    assertEquals("/s/new.jsonl", run.sessionPath)
    assertEquals("Done!", run.summary)
  }

  @Test
  fun dispatchReleasesInitialHoldAndCallsOnDispatchedWhenNoJobsDueOrScopeCancelled() = runTest {
    val harness = createHarness(this)
    harness.repository.ensureInitialized()

    val dispatched = AtomicInteger(0)
    val hold = harness.keepAlive.acquire("alarm-empty")
    val dispatchJob = harness.runner.dispatchDueJobs(
      initialHold = hold,
      nowMillis = 1_000L,
      onDispatched = { dispatched.incrementAndGet() },
    )
    runCurrent()
    assertTrue(dispatchJob.isCompleted)
    assertEquals(1, dispatched.get())
    assertEquals(KeepAliveMode.Off, harness.keepAlive.mode)

    // Cancelled scope must still release initialHold and call onDispatched immediately.
    val cancelledScope = CoroutineScope(SupervisorJob() + StandardTestDispatcher(testScheduler))
    cancelledScope.cancel()
    val cancelledRunner = ScheduleRunner(
      repository = harness.repository,
      keepAlive = harness.keepAlive,
      executor = { _, _ -> JobExecutionResult(ScheduleRunStatus.Succeeded) },
      scope = cancelledScope,
      clock = { harness.now },
    )
    val cancelledHold = harness.keepAlive.acquire("alarm-cancelled")
    assertEquals(KeepAliveMode.Active, harness.keepAlive.mode)
    cancelledRunner.dispatchDueJobs(
      initialHold = cancelledHold,
      nowMillis = 2_000L,
      onDispatched = { dispatched.incrementAndGet() },
    )
    assertEquals(2, dispatched.get())
    assertEquals(KeepAliveMode.Off, harness.keepAlive.mode)
  }

  @Test
  fun overlapSkipRecordsSkippedAndQueueCoalescesSingleFollowUp() = runTest {
    val skipGate = CompletableDeferred<Unit>()
    val queueFirstStarted = CompletableDeferred<Unit>()
    val queueFirstGate = CompletableDeferred<Unit>()
    val queueExecutions = AtomicInteger(0)

    val harness = createHarness(this) { job, _ ->
      when (job.name) {
        "skip-job" -> {
          skipGate.await()
          JobExecutionResult(ScheduleRunStatus.Succeeded)
        }

        else -> {
          val n = queueExecutions.incrementAndGet()
          if (n == 1) {
            queueFirstStarted.complete(Unit)
            queueFirstGate.await()
          }
          JobExecutionResult(ScheduleRunStatus.Succeeded, summary = "run-$n")
        }
      }
    }

    val skipJob = harness.repository.createJob(
      intervalDraft("skip-job", everyMinutes = 10, anchorMillis = 100_000L, overlap = OverlapPolicy.Skip),
    )
    val queueJob = harness.repository.createJob(
      intervalDraft("queue-job", everyMinutes = 10, anchorMillis = 100_000L, overlap = OverlapPolicy.Queue),
    )

    assertEquals(RunNowOutcome.Started, harness.runner.runNow(skipJob.id))
    runCurrent()
    assertEquals(ScheduleRunStatus.Running, harness.repository.getJob(skipJob.id)?.lastStatus)
    assertEquals(RunNowOutcome.Skipped, harness.runner.runNow(skipJob.id))
    runCurrent()
    assertEquals(ScheduleRunStatus.Running, harness.repository.getJob(skipJob.id)?.lastStatus)
    skipGate.complete(Unit)
    runCurrent()

    assertEquals(ScheduleRunStatus.Succeeded, harness.repository.getJob(skipJob.id)?.lastStatus)
    val skipStatuses = harness.repository.listRuns(skipJob.id).map { it.status }.toSet()
    assertEquals(setOf(ScheduleRunStatus.Succeeded, ScheduleRunStatus.Skipped), skipStatuses)

    harness.modeTransitions.clear()
    assertEquals(RunNowOutcome.Started, harness.runner.runNow(queueJob.id))
    runCurrent()
    queueFirstStarted.await()
    // Fire 3 overlapping triggers while first run is active -> coalesced into ONE follow-up run.
    assertEquals(RunNowOutcome.Queued, harness.runner.runNow(queueJob.id))
    assertEquals(RunNowOutcome.Queued, harness.runner.runNow(queueJob.id))
    assertEquals(RunNowOutcome.Queued, harness.runner.runNow(queueJob.id))
    queueFirstGate.complete(Unit)
    runCurrent()

    assertEquals(2, queueExecutions.get())
    // 3 overlapping triggers: first queued the follow-up, the other two merged and are recorded Coalesced.
    val queueStatuses = harness.repository.listRuns(queueJob.id).map { it.status }
    assertEquals(2, queueStatuses.count { it == ScheduleRunStatus.Coalesced })
    assertEquals(2, queueStatuses.count { it == ScheduleRunStatus.Succeeded })
    // Seamless Active handoff between run 1 and coalesced run 2 (never dipped to Off mid-queue).
    assertEquals(listOf(KeepAliveMode.Active, KeepAliveMode.Off), harness.modeTransitions)
    // runNow never modified nextRunAt.
    assertEquals(100_000L, harness.repository.getJob(queueJob.id)?.nextRunAt)
  }

  @Test
  fun pausedQueueJobRunsFollowUpWhenTriggeredManuallyViaRunNow() = runTest {
    val firstStarted = CompletableDeferred<Unit>()
    val firstGate = CompletableDeferred<Unit>()
    val executions = AtomicInteger(0)

    val harness = createHarness(this) { _, _ ->
      val n = executions.incrementAndGet()
      if (n == 1) {
        firstStarted.complete(Unit)
        firstGate.await()
      }
      JobExecutionResult(ScheduleRunStatus.Succeeded, summary = "manual-$n")
    }

    assertEquals(false, harness.repository.hydrated.value)
    val job = harness.repository.createJob(
      intervalDraft("paused-queue", everyMinutes = 10, anchorMillis = 100_000L, overlap = OverlapPolicy.Queue),
    )
    assertEquals(true, harness.repository.hydrated.value)
    harness.repository.setEnabled(job.id, false)

    assertEquals(RunNowOutcome.Started, harness.runner.runNow(job.id))
    runCurrent()
    firstStarted.await()
    assertEquals(RunNowOutcome.Queued, harness.runner.runNow(job.id))
    firstGate.complete(Unit)
    runCurrent()

    assertEquals(2, executions.get())
    assertEquals(KeepAliveMode.Off, harness.keepAlive.mode)
  }

  @Test
  fun enforcesGlobalConcurrencyCapTimeoutSessionCaptureAndUnexpectedExceptions() = runTest {
    val active = AtomicInteger(0)
    val peak = AtomicInteger(0)
    val harness = createHarness(this, maxConcurrentRuns = 2) { job, onSessionPath ->
      when (job.name) {
        "timeout-job" -> {
          onSessionPath("/s/timed-out-session.jsonl")
          delay(60_000L)
          JobExecutionResult(ScheduleRunStatus.Succeeded)
        }

        "crash-job" -> error("boom")

        else -> {
          val nowActive = active.incrementAndGet()
          peak.accumulateAndGet(nowActive, ::maxOf)
          delay(500L)
          active.decrementAndGet()
          JobExecutionResult(ScheduleRunStatus.Succeeded)
        }
      }
    }

    harness.now = 5_000L
    for (i in 1..4) {
      harness.repository.createJob(intervalDraft("cap-$i", everyMinutes = 10, anchorMillis = 10_000L))
    }
    harness.runner.dispatchDueJobs(nowMillis = 10_000L)
    runCurrent()
    advanceTimeBy(1_500L)
    runCurrent()
    assertEquals(2, peak.get())
    assertEquals(KeepAliveMode.Off, harness.keepAlive.mode)

    val timeoutJob = harness.repository.createJob(
      intervalDraft("timeout-job", everyMinutes = 10, anchorMillis = 999_000L, maxRunSeconds = 30),
    )
    harness.runner.runNow(timeoutJob.id)
    runCurrent()
    advanceTimeBy(31_000L)
    runCurrent()
    val timedOutRun = harness.repository.listRuns(timeoutJob.id).single()
    assertEquals(ScheduleRunStatus.TimedOut, timedOutRun.status)
    assertEquals("/s/timed-out-session.jsonl", timedOutRun.sessionPath)
    assertEquals(KeepAliveMode.Off, harness.keepAlive.mode)

    val crashJob = harness.repository.createJob(
      intervalDraft("crash-job", everyMinutes = 10, anchorMillis = 999_000L),
    )
    harness.runner.runNow(crashJob.id)
    runCurrent()
    val crashRun = harness.repository.listRuns(crashJob.id).single()
    assertEquals(ScheduleRunStatus.Failed, crashRun.status)
    assertEquals("boom", crashRun.error)
    assertEquals(KeepAliveMode.Off, harness.keepAlive.mode)

    assertEquals(RunNowOutcome.NotFound, harness.runner.runNow("non-existent-id"))
  }

  @Test
  fun deletingJobWhileQueuedBehindSemaphoreOrSkippingDoesNotCrashWithFkError() = runTest {
    val gate = CompletableDeferred<Unit>()
    val executedNames = CopyOnWriteArrayList<String>()
    val harness = createHarness(this, maxConcurrentRuns = 1) { job, _ ->
      executedNames += job.name
      if (job.name == "holder") gate.await()
      JobExecutionResult(ScheduleRunStatus.Succeeded)
    }

    harness.now = 5_000L
    val holder = harness.repository.createJob(intervalDraft("holder", everyMinutes = 10, anchorMillis = 9_000L))
    val queued = harness.repository.createJob(intervalDraft("queued", everyMinutes = 10, anchorMillis = 10_000L))

    harness.runner.dispatchDueJobs(nowMillis = 10_000L)
    runCurrent()
    assertEquals(listOf("holder"), executedNames)

    // Delete queued job before semaphore frees, AND trigger OverlapAction.Skip on holder then delete holder too.
    harness.repository.deleteJob(queued.id)
    harness.runner.runNow(holder.id)
    harness.repository.deleteJob(holder.id)
    gate.complete(Unit)
    runCurrent()

    // Queued deleted job never executed; zero FK crash; KeepAlive returned cleanly to Off.
    assertEquals(listOf("holder"), executedNames)
    assertEquals(KeepAliveMode.Off, harness.keepAlive.mode)
  }

  @Test
  fun updateJobPreservesConcurrentRunStatusNormalizesTimezoneAndValidatesBlankInputs() = runTest {
    val harness = createHarness(this)
    harness.now = 1_000L
    val created = harness.repository.createJob(
      NewScheduledJob(
        name = "Daily",
        cwd = "/w/app",
        prompt = "Check repo",
        spec = ScheduleSpec.Cron("0 8 * * *", ""),
        timezone = "",
      ),
    )
    assertEquals("UTC", created.timezone)

    // Simulate a background run updating live DB fields while the UI holds an older snapshot (`created`).
    val runId = requireNotNull(harness.repository.recordRunStart(created.id, startedAt = 2_000L, sessionPath = "/s/1"))
    harness.repository.recordRunFinish(
      runId = runId,
      jobId = created.id,
      finishedAt = 3_000L,
      status = ScheduleRunStatus.Succeeded,
      sessionPath = "/s/1",
      summary = "ok",
      error = null,
    )

    // Save edit using the stale `created` snapshot (lastStatus=Never, blank timezone).
    val updated = requireNotNull(
      harness.repository.updateJob(
        created.copy(
          name = "Daily Edited",
          spec = ScheduleSpec.Cron("0 9 * * *", ""),
          timezone = "",
        ),
      ),
    )
    assertEquals("Daily Edited", updated.name)
    assertEquals("UTC", updated.timezone)
    assertEquals(2_000L, updated.lastRunAt)
    assertEquals(ScheduleRunStatus.Succeeded, updated.lastStatus)
    assertEquals(1_000L, updated.createdAt)

    // Blank name, cwd, or prompt must be rejected.
    val blankNameErr = runCatching {
      harness.repository.createJob(intervalDraft("   ", everyMinutes = 10, anchorMillis = 10_000L))
    }.exceptionOrNull()
    assertTrue(blankNameErr is IllegalArgumentException)

    val blankPromptErr = runCatching {
      harness.repository.updateJob(updated.copy(prompt = "  "))
    }.exceptionOrNull()
    assertTrue(blankPromptErr is IllegalArgumentException)

    // Deleting the job while an edit screen is open must make updateJob() return null instead of resurrecting it.
    harness.repository.deleteJob(updated.id)
    assertEquals(null, harness.alarmDriver.lastTriggerAt)
    val resurrected = harness.repository.updateJob(updated.copy(name = "Ghost Edit"))
    assertEquals(null, resurrected)
    assertEquals(null, harness.repository.getJob(updated.id))
    assertEquals(null, harness.alarmDriver.lastTriggerAt)
  }

  @Test
  fun enablesReceiverBeforeArmingAlarmAndCancelsBeforeDisabling() = runTest {
    val harness = createHarness(this)
    harness.now = 5_000L

    harness.repository.ensureInitialized()
    assertEquals(listOf("alarm:cancel", "receiver:false"), harness.alarmDriver.events)

    harness.alarmDriver.events.clear()
    val job = harness.repository.createJob(intervalDraft("first", everyMinutes = 15, anchorMillis = 10_000L))
    assertEquals(listOf("receiver:true", "alarm:inexact:10000"), harness.alarmDriver.events)

    harness.alarmDriver.events.clear()
    harness.repository.setEnabled(job.id, false)
    assertEquals(listOf("alarm:cancel", "receiver:false"), harness.alarmDriver.events)
  }

  @Test
  fun fallsBackToFreshSessionWhenBoundSessionIsArchivedOrDeleted() = runTest {
    val archived = hashSetOf("/s/archived.jsonl")
    val seenSessionPaths = CopyOnWriteArrayList<String>()
    var failNext = false
    val harness = createHarness(
      testScope = this,
      isSessionUsable = { path, _ -> path !in archived },
    ) { job, onSessionPath ->
      seenSessionPaths += job.sessionPath ?: "<fresh>"
      if (failNext) {
        JobExecutionResult(status = ScheduleRunStatus.Failed, sessionPath = null, error = "connect failed")
      } else {
        onSessionPath("/s/fresh-created.jsonl")
        JobExecutionResult(status = ScheduleRunStatus.Succeeded, sessionPath = "/s/fresh-created.jsonl")
      }
    }

    val boundJob = harness.repository.createJob(
      NewScheduledJob(
        name = "Bound",
        cwd = "/w/project",
        sessionPath = "/s/archived.jsonl",
        prompt = "Run check",
        spec = ScheduleSpec.Interval(15, anchorMillis = 10_000L),
        timezone = "UTC",
      ),
    )

    // 1. Archived bound session -> executor receives null (fresh chat) and run records newly created session path.
    assertEquals(RunNowOutcome.Started, harness.runner.runNow(boundJob.id))
    runCurrent()
    assertEquals(listOf("<fresh>"), seenSessionPaths)
    val firstRun = harness.repository.listRuns(boundJob.id).single()
    assertEquals("/s/fresh-created.jsonl", firstRun.sessionPath)
    assertEquals("/w/project", firstRun.cwd)

    // 2. If fresh session fails before creating a file, run MUST NOT fall back to recording the archived sessionPath.
    failNext = true
    assertEquals(RunNowOutcome.Started, harness.runner.runNow(boundJob.id))
    runCurrent()
    val failedRun = harness.repository.listRuns(boundJob.id).first()
    assertEquals(ScheduleRunStatus.Failed, failedRun.status)
    assertEquals(null, failedRun.sessionPath)

    // 3. Proactive deletion cleanup unbinds job.sessionPath in SQLite and updates jobs snapshot.
    assertEquals(1, harness.repository.clearSessionPaths(listOf("/s/archived.jsonl")))
    assertEquals(null, harness.repository.getJob(boundJob.id)?.sessionPath)
    assertEquals(null, harness.repository.jobs.value.first { it.id == boundJob.id }.sessionPath)
  }

  @Test
  fun listAndCancelForSessionOnlyTouchOwnedJobsAndCreatorSurvivesUpdate() = runTest {
    val harness = createHarness(this)
    harness.now = 5_000L
    fun draft(name: String, creator: String?, bound: String?) = NewScheduledJob(
      name = name,
      cwd = "/w/app",
      sessionPath = bound,
      creatorSessionPath = creator,
      prompt = "check",
      spec = ScheduleSpec.Interval(everyMinutes = 60, anchorMillis = 10_000L),
      timezone = "UTC",
    )
    val mineCreated = harness.repository.createJob(draft("mine-created", "/s/me.jsonl", null))
    val mineBound = harness.repository.createJob(draft("mine-bound", null, "/s/me.jsonl"))
    val other = harness.repository.createJob(draft("other", "/s/other.jsonl", "/s/other.jsonl"))
    assertEquals("/s/me.jsonl", store.getJob(mineCreated.id)?.creatorSessionPath)

    // An editor-style update carrying no creator must not strip ownership.
    harness.repository.updateJob(mineCreated.copy(name = "renamed", creatorSessionPath = null))
    assertEquals("/s/me.jsonl", store.getJob(mineCreated.id)?.creatorSessionPath)

    val owned = harness.repository.listJobsForSession("/s/me.jsonl").map { it.id }.toSet()
    assertEquals(setOf(mineCreated.id, mineBound.id), owned)

    // Cross-session cancel: refused, row survives; unknown id looks the same.
    assertNull(harness.repository.cancelJobForSession(other.id, "/s/me.jsonl"))
    assertNull(harness.repository.cancelJobForSession("no-such-id", "/s/me.jsonl"))
    assertTrue(store.getJob(other.id) != null)

    val cancelled = harness.repository.cancelJobForSession(mineBound.id, "/s/me.jsonl")
    assertEquals(mineBound.id, cancelled?.id)
    assertNull(store.getJob(mineBound.id))
  }

  private fun intervalDraft(
    name: String,
    everyMinutes: Int,
    anchorMillis: Long,
    overlap: OverlapPolicy = OverlapPolicy.Skip,
    maxRunSeconds: Int = ScheduleSpec.DEFAULT_MAX_RUN_SECONDS,
  ) = NewScheduledJob(
    name = name,
    cwd = "/w/app",
    prompt = "check",
    spec = ScheduleSpec.Interval(everyMinutes, anchorMillis),
    timezone = "UTC",
    overlapPolicy = overlap,
    maxRunSeconds = maxRunSeconds,
  )

  private fun createHarness(
    testScope: TestScope,
    maxConcurrentRuns: Int = ScheduleRunner.MAX_CONCURRENT_RUNS,
    isSessionUsable: (String, Long) -> Boolean = { _, _ -> true },
    executor: ScheduledJobExecutor = ScheduledJobExecutor { _, _ -> JobExecutionResult(ScheduleRunStatus.Succeeded) },
  ): Harness {
    val dispatcher = StandardTestDispatcher(testScope.testScheduler)
    val transitions = CopyOnWriteArrayList<KeepAliveMode>()
    val keepAlive = KeepAlive { mode, _ ->
      transitions += mode
      true
    }
    val alarmDriver = FakeAlarmDriver()
    val preferExact = MutableStateFlow(false)
    val clockBox = MutableClock()
    val repo = ScheduleRepository(
      store = store,
      alarmScheduler = AlarmScheduler(alarmDriver) { enabled -> alarmDriver.events += "receiver:$enabled" },
      preferExactAlarms = preferExact,
      scope = testScope.backgroundScope,
      ioDispatcher = dispatcher,
      clock = ScheduleClock(nowMillis = { clockBox.now }, systemZoneId = { "UTC" }),
    )
    val runner = ScheduleRunner(
      repository = repo,
      keepAlive = keepAlive,
      executor = executor,
      scope = testScope.backgroundScope,
      clock = { clockBox.now },
      maxConcurrentRuns = maxConcurrentRuns,
      isSessionUsable = isSessionUsable,
    )
    return Harness(repo, runner, keepAlive, transitions, alarmDriver, clockBox)
  }

  private class MutableClock(var now: Long = 0L)

  private class Harness(
    val repository: ScheduleRepository,
    val runner: ScheduleRunner,
    val keepAlive: KeepAlive,
    val modeTransitions: CopyOnWriteArrayList<KeepAliveMode>,
    val alarmDriver: FakeAlarmDriver,
    private val clockBox: MutableClock,
  ) {
    var now: Long
      get() = clockBox.now
      set(value) {
        clockBox.now = value
      }
  }

  private class FakeAlarmDriver : AlarmDriver {
    val events = CopyOnWriteArrayList<String>()
    var lastTriggerAt: Long? = null

    override fun canScheduleExactAlarms(): Boolean = false

    override fun scheduleInexact(triggerAtMillis: Long) {
      lastTriggerAt = triggerAtMillis
      events += "alarm:inexact:$triggerAtMillis"
    }

    override fun scheduleExact(triggerAtMillis: Long) {
      lastTriggerAt = triggerAtMillis
      events += "alarm:exact:$triggerAtMillis"
    }

    override fun cancel() {
      lastTriggerAt = null
      events += "alarm:cancel"
    }
  }
}
