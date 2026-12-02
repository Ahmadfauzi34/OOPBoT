package io.jeph.oopbot.schedule

import io.jeph.oopbot.core.model.ScheduleSpec
import io.jeph.oopbot.core.model.ScheduledJob
import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ScheduledPromptEnvelopeTest {
  private val fixedMillis = Instant.parse("2026-12-01T01:00:00Z").toEpochMilli()

  @Test
  fun formatsCronIntervalOnceAndRoundTripsCleanly() {
    val cronJob = ScheduledJob(
      id = "j1",
      name = "Morning [check]\nstatus",
      cwd = "/w/app",
      prompt = "Check git status\n\nSummarize open PRs.",
      spec = ScheduleSpec.Cron("0 8 * * *", "Asia/Jakarta"),
      timezone = "Asia/Jakarta",
      createdAt = 1L,
      updatedAt = 1L,
    )
    val wrapped = ScheduledPromptEnvelope.format(cronJob, fixedMillis)
    assertTrue(wrapped.startsWith("[Scheduled: Morning [check) status]\n"))
    assertTrue(wrapped.contains("- Trigger: cron (0 8 * * * · Asia/Jakarta)\n"))
    assertTrue(wrapped.contains("- Fired at: 2026-12-01T08:00:00+07:00\n"))
    assertTrue(wrapped.contains("Automated scheduled run (not live interactive user input)"))

    val parsed = ScheduledPromptEnvelope.parse(wrapped)
    assertEquals(
      ParsedScheduledPrompt(
        scheduleName = "Morning [check) status",
        prompt = "Check git status\n\nSummarize open PRs.",
      ),
      parsed,
    )

    val intervalWrapped = ScheduledPromptEnvelope.format(
      cronJob.copy(name = "Sync", spec = ScheduleSpec.Interval(30, fixedMillis), timezone = "UTC"),
      fixedMillis,
    )
    assertTrue(intervalWrapped.contains("- Trigger: interval (every 30m · UTC)\n"))
    assertEquals("Sync", ScheduledPromptEnvelope.parse(intervalWrapped)?.scheduleName)

    val onceWrapped = ScheduledPromptEnvelope.format(
      cronJob.copy(name = "Deploy", spec = ScheduleSpec.Once(fixedMillis), timezone = "UTC"),
      fixedMillis,
    )
    assertTrue(onceWrapped.contains("- Trigger: once (UTC)\n"))
    assertEquals("Deploy", ScheduledPromptEnvelope.parse(onceWrapped)?.scheduleName)
  }

  @Test
  fun leavesSlashCommandsUnwrappedAndIgnoresPlainUserMessages() {
    val slashJob = ScheduledJob(
      id = "j2",
      name = "Compact",
      cwd = "/w/app",
      prompt = "  /compact focus on errors",
      spec = ScheduleSpec.Once(fixedMillis),
      timezone = "UTC",
      createdAt = 1L,
      updatedAt = 1L,
    )
    assertEquals("  /compact focus on errors", ScheduledPromptEnvelope.format(slashJob, fixedMillis))
    assertNull(ScheduledPromptEnvelope.parse("Hello agent"))
    assertNull(ScheduledPromptEnvelope.parse("[Scheduled: spoofed]\nNot a real envelope"))
  }

  @Test
  fun displayTitleExtractsSingleLineHeaderAndPreservesPlainMessages() {
    val truncatedFirstMessage =
      "[Scheduled: Morning check]\n- Trigger: cron (0 8 * * * · UTC)\n- Fired at: 2026-12-01T08:00:00Z"
    assertEquals("[Scheduled: Morning check]", ScheduledPromptEnvelope.displayTitle(truncatedFirstMessage))
    assertEquals("Hello agent\nsecond line", ScheduledPromptEnvelope.displayTitle("Hello agent\nsecond line"))
    assertEquals("[Scheduled: ]", ScheduledPromptEnvelope.displayTitle("[Scheduled: ]"))
    assertEquals("[Scheduled: unclosed", ScheduledPromptEnvelope.displayTitle("[Scheduled: unclosed"))
  }
}
