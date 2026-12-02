package io.jeph.oopbot.ui.schedules

import androidx.compose.runtime.saveable.SaverScope
import io.jeph.oopbot.core.model.MisfirePolicy
import io.jeph.oopbot.core.model.OverlapPolicy
import io.jeph.oopbot.core.model.ScheduleKind
import io.jeph.oopbot.core.model.ScheduleRunStatus
import io.jeph.oopbot.core.model.ScheduleSpec
import io.jeph.oopbot.core.model.ScheduledJob
import java.time.Instant
import java.time.ZoneId
import java.time.ZonedDateTime
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ScheduleDraftTest {
  private val utc = ZoneId.of("UTC")
  private val baseNow = ZonedDateTime.of(2026, 5, 10, 6, 30, 0, 0, utc).toInstant().toEpochMilli()

  @Test
  fun validatesRequiredFieldsAndScheduleSpecs() {
    val base = ScheduleDraft.empty(defaultCwd = "/w/app", nowMillis = baseNow).copy(
      name = "Morning check",
      prompt = "Summarize status",
    )
    assertNull(base.validate(baseNow, utc))
    assertEquals(ScheduleDraftError.NameBlank, base.copy(name = "  ").validate(baseNow, utc))
    assertEquals(ScheduleDraftError.CwdBlank, base.copy(cwd = "").validate(baseNow, utc))
    assertEquals(ScheduleDraftError.PromptBlank, base.copy(prompt = "\n").validate(baseNow, utc))

    assertEquals(
      ScheduleDraftError.IntervalOutOfBounds,
      base.copy(kind = ScheduleKind.Interval, intervalMinutesText = "4").validate(baseNow, utc),
    )
    assertEquals(
      ScheduleDraftError.IntervalOutOfBounds,
      base.copy(kind = ScheduleKind.Interval, intervalMinutesText = "525601").validate(baseNow, utc),
    )
    assertNull(base.copy(kind = ScheduleKind.Interval, intervalMinutesText = "5").validate(baseNow, utc))

    val invalidCron = base.copy(kind = ScheduleKind.Cron, cronExpression = "bad cron").validate(baseNow, utc)
    assertTrue(invalidCron is ScheduleDraftError.CronInvalid)
    val impossibleDate = base.copy(kind = ScheduleKind.Cron, cronExpression = "0 0 31 2 *").validate(baseNow, utc)
    assertTrue(impossibleDate is ScheduleDraftError.CronInvalid)
    assertNull(base.copy(kind = ScheduleKind.Cron, cronExpression = "0 8 * * 1-5").validate(baseNow, utc))

    assertEquals(
      ScheduleDraftError.OnceInPast,
      base.copy(kind = ScheduleKind.Once, onceTriggerAtMillis = baseNow).validate(baseNow, utc),
    )
    assertNull(
      base.copy(kind = ScheduleKind.Once, onceTriggerAtMillis = baseNow + 60_000L).validate(baseNow, utc),
    )
  }

  @Test
  fun previewCronProducesThreeChronologicalTriggers() {
    val preview = ScheduleDraft.previewCron("0 8 * * *", baseNow, utc, count = 3)
    assertTrue(preview is CronPreviewState.Valid)
    val upcoming = (preview as CronPreviewState.Valid).upcomingMillis
    assertEquals(3, upcoming.size)
    assertEquals(ZonedDateTime.of(2026, 5, 10, 8, 0, 0, 0, utc).toInstant().toEpochMilli(), upcoming[0])
    assertEquals(ZonedDateTime.of(2026, 5, 11, 8, 0, 0, 0, utc).toInstant().toEpochMilli(), upcoming[1])
    assertEquals(ZonedDateTime.of(2026, 5, 12, 8, 0, 0, 0, utc).toInstant().toEpochMilli(), upcoming[2])
  }

  @Test
  fun applyToPreservesEngineAnchorWhenUnchangedAndResetsAnchorWhenIntervalChanges() {
    val existing = ScheduledJob(
      id = "job-1",
      name = "Check repo",
      cwd = "/w/app",
      sessionPath = null,
      prompt = "Check git status",
      engine = "custom-engine",
      spec = ScheduleSpec.Interval(everyMinutes = 30, anchorMillis = 123_456L),
      timezone = "UTC",
      enabled = true,
      overlapPolicy = OverlapPolicy.Skip,
      misfirePolicy = MisfirePolicy.Skip,
      maxRunSeconds = 900,
      nextRunAt = baseNow + 10_000L,
      lastRunAt = baseNow - 5_000L,
      lastStatus = ScheduleRunStatus.Succeeded,
      createdAt = 100L,
      updatedAt = 200L,
    )

    // Editing only name/prompt without changing everyMinutes keeps anchorMillis and existing.engine.
    val draft = ScheduleDraft.fromJob(existing, nowMillis = baseNow, latestRunSessionPath = "/s/last.jsonl")
    assertFalse(draft.reuseSession)
    assertEquals("/s/last.jsonl", draft.reusableSessionPath)

    val editedSameInterval = draft
      .copy(name = "Check repo v2", reuseSession = true)
      .applyTo(existing, nowMillis = baseNow + 99_000L, zoneId = utc)
    assertEquals("Check repo v2", editedSameInterval.name)
    assertEquals("custom-engine", editedSameInterval.engine)
    assertEquals("/s/last.jsonl", editedSameInterval.sessionPath)
    assertEquals(ScheduleSpec.Interval(everyMinutes = 30, anchorMillis = 123_456L), editedSameInterval.spec)

    // Changing everyMinutes resets anchorMillis to nowMillis while still preserving engine.
    val newNow = baseNow + 120_000L
    val editedNewInterval = draft
      .copy(intervalMinutesText = "60")
      .applyTo(existing, nowMillis = newNow, zoneId = utc)
    assertEquals("custom-engine", editedNewInterval.engine)
    assertNull(editedNewInterval.sessionPath)
    assertEquals(ScheduleSpec.Interval(everyMinutes = 60, anchorMillis = newNow), editedNewInterval.spec)
  }

  @Test
  fun tomorrowMorningMillisTargetsNextCalendarDayAtEight() {
    val tomorrow = ScheduleDraft.tomorrowMorningMillis(baseNow, utc)
    val zdt = Instant.ofEpochMilli(tomorrow).atZone(utc)
    assertEquals(2026, zdt.year)
    assertEquals(5, zdt.monthValue)
    assertEquals(11, zdt.dayOfMonth)
    assertEquals(8, zdt.hour)
    assertEquals(0, zdt.minute)
  }

  @Test
  fun disabledPastOnceJobCanBeEditedAndAutoEnablesWhenRescheduledToFuture() {
    val completedOnce = ScheduledJob(
      id = "once-1",
      name = "One-off",
      cwd = "/w/app",
      prompt = "Check logs",
      spec = ScheduleSpec.Once(triggerAtMillis = baseNow - 60_000L),
      timezone = "UTC",
      enabled = false,
      createdAt = 100L,
      updatedAt = 200L,
    )
    val draft = ScheduleDraft.fromJob(completedOnce, nowMillis = baseNow)
    assertFalse(draft.enabled)
    // Editing name/prompt while paused must NOT be blocked by OnceInPast.
    assertNull(draft.copy(name = "One-off renamed").validate(baseNow, utc))
    // Enabling without moving trigger into the future IS blocked by OnceInPast.
    assertEquals(ScheduleDraftError.OnceInPast, draft.copy(enabled = true).validate(baseNow, utc))

    // Picking a future time on a disabled past Once job automatically re-enables it.
    val rescheduled = draft.withOnceTrigger(baseNow + 900_000L, baseNow)
    assertTrue(rescheduled.enabled)
    assertNull(rescheduled.validate(baseNow, utc))
    val applied = rescheduled.applyTo(completedOnce, baseNow, utc)
    assertTrue(applied.enabled)
    assertEquals(ScheduleSpec.Once(baseNow + 900_000L), applied.spec)
  }

  @Test
  fun cronZonePreservesValidJobTimezoneAndFallsBackCleanlyOnInvalidTimezone() {
    val tokyo = ZoneId.of("Asia/Tokyo")
    val cronJob = ScheduledJob(
      id = "cron-1",
      name = "Tokyo morning",
      cwd = "/w/app",
      prompt = "Daily check",
      spec = ScheduleSpec.Cron("0 8 * * *", "Asia/Tokyo"),
      timezone = "Asia/Tokyo",
      createdAt = 100L,
      updatedAt = 200L,
    )
    val draft = ScheduleDraft.fromJob(cronJob, nowMillis = baseNow)
    assertEquals(tokyo, draft.effectiveCronZone(utc))
    val updated = draft.applyTo(cronJob, baseNow, utc)
    assertEquals("Asia/Tokyo", updated.timezone)
    assertEquals(ScheduleSpec.Cron("0 8 * * *", "Asia/Tokyo"), updated.spec)

    // Invalid stored timezone falls back to system zone for both spec and persisted timezone field.
    val corruptedJob = cronJob.copy(
      spec = ScheduleSpec.Cron("0 8 * * *", "Invalid/Zone"),
      timezone = "Invalid/Zone",
    )
    val recoveredDraft = ScheduleDraft.fromJob(corruptedJob, nowMillis = baseNow)
    assertEquals(utc, recoveredDraft.effectiveCronZone(utc))
    val recovered = recoveredDraft.applyTo(corruptedJob, baseNow, utc)
    assertEquals("UTC", recovered.timezone)
    assertEquals(ScheduleSpec.Cron("0 8 * * *", "UTC"), recovered.spec)
  }

  @Test
  fun saverRoundTripsFullScheduleDraftState() {
    val original = ScheduleDraft(
      name = "Nightly audit",
      cwd = "/w/repo",
      prompt = "Run tests and report",
      kind = ScheduleKind.Cron,
      intervalMinutesText = "45",
      cronExpression = "15 2 * * 1-5",
      cronZoneId = "Asia/Jakarta",
      onceTriggerAtMillis = baseNow + 3_600_000L,
      reuseSession = true,
      reusableSessionPath = "/s/existing.jsonl",
      sessionCwd = "/w/repo",
      overlapPolicy = OverlapPolicy.Queue,
      misfirePolicy = MisfirePolicy.RunOnce,
      maxRunSeconds = 1800,
      enabled = false,
    )
    val scope = SaverScope { true }
    val saved = with(ScheduleDraft.Saver) { scope.save(original) }
    val restored = ScheduleDraft.Saver.restore(requireNotNull(saved))
    assertEquals(original, restored)
  }

  @Test
  fun changingWorkspaceDisablesCrossWorkspaceSessionReuseAndResetsCronZoneOnDemand() {
    val existing = ScheduledJob(
      id = "job-reuse",
      name = "Repo check",
      cwd = "/w/alpha",
      sessionPath = "/s/alpha.jsonl",
      prompt = "Check tests",
      spec = ScheduleSpec.Cron("0 8 * * *", "UTC"),
      timezone = "UTC",
      createdAt = 100L,
      updatedAt = 200L,
    )
    val draft = ScheduleDraft.fromJob(existing, nowMillis = baseNow)
    assertTrue(draft.canReuseSession)
    assertTrue(draft.copy(cwd = "/w/alpha/").canReuseSession)

    val moved = draft.copy(cwd = "/w/beta")
    assertFalse(moved.canReuseSession)
    val appliedMoved = moved.applyTo(existing, baseNow, utc)
    assertEquals("/w/beta", appliedMoved.cwd)
    assertNull(appliedMoved.sessionPath)

    // Returning cwd back to original workspace restores reuse eligibility without losing session path mid-edit.
    assertTrue(moved.copy(cwd = "/w/alpha").canReuseSession)

    val jakarta = ZoneId.of("Asia/Jakarta")
    val resetZone = draft.withDeviceCronZone(jakarta)
    assertEquals(jakarta, resetZone.effectiveCronZone(jakarta))
    assertEquals("Asia/Jakarta", resetZone.applyTo(existing, baseNow, jakarta).timezone)
  }

  @Test
  fun resolveReusableSessionSkipsCrossWorkspaceSessions() {
    val sessionCwds = mapOf(
      "/s/old-alpha.jsonl" to "/w/alpha",
      "/s/beta.jsonl" to "/w/beta/",
    )
    assertNull(
      ScheduleDraft.resolveReusableSession(
        jobCwd = "/w/beta",
        runSessionPaths = listOf("/s/old-alpha.jsonl"),
        sessionCwdByPath = sessionCwds,
      ),
    )
    assertEquals(
      "/s/beta.jsonl",
      ScheduleDraft.resolveReusableSession(
        jobCwd = "/w/beta",
        runSessionPaths = listOf("/s/old-alpha.jsonl", "/s/beta.jsonl"),
        sessionCwdByPath = sessionCwds,
      ),
    )
    assertEquals(
      "/s/unindexed.jsonl",
      ScheduleDraft.resolveReusableSession(
        jobCwd = "/w/beta",
        runSessionPaths = listOf("/s/old-alpha.jsonl", "/s/unindexed.jsonl"),
        sessionCwdByPath = sessionCwds,
      ),
    )
  }
}
