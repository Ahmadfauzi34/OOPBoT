package io.jeph.oopbot.ui.schedules

import io.jeph.oopbot.schedule.MisfirePolicy
import io.jeph.oopbot.schedule.OverlapPolicy
import io.jeph.oopbot.schedule.ScheduleKind
import io.jeph.oopbot.schedule.ScheduleRunStatus
import io.jeph.oopbot.schedule.ScheduleSpec
import io.jeph.oopbot.schedule.ScheduledJob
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
}
