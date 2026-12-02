package app.oopbot.ui.schedules

import app.oopbot.core.model.ChatLocation
import app.oopbot.core.model.ScheduleRun
import app.oopbot.core.model.ScheduleRunStatus
import java.time.ZoneId
import java.time.ZonedDateTime
import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ScheduleFormatTest {
  private val utc = ZoneId.of("UTC")

  @Test
  fun classifiesIntervalsIntoMinutesHoursAndDays() {
    assertEquals(IntervalDisplay.Minutes(15), ScheduleFormat.classifyInterval(15))
    assertEquals(IntervalDisplay.Minutes(90), ScheduleFormat.classifyInterval(90))
    assertEquals(IntervalDisplay.SingleHour, ScheduleFormat.classifyInterval(60))
    assertEquals(IntervalDisplay.Hours(6), ScheduleFormat.classifyInterval(360))
    assertEquals(IntervalDisplay.Daily, ScheduleFormat.classifyInterval(1440))
    assertEquals(IntervalDisplay.Days(3), ScheduleFormat.classifyInterval(4320))
  }

  @Test
  fun classifiesCommonCronExpressionsAndFallsBackToCustom() {
    assertEquals(CronDisplay.Hourly, ScheduleFormat.classifyCron("@hourly"))
    assertEquals(CronDisplay.Hourly, ScheduleFormat.classifyCron("0 * * * *"))
    assertEquals(CronDisplay.DailyAt(0, 0), ScheduleFormat.classifyCron("@daily"))
    assertEquals(CronDisplay.DailyAt(8, 30), ScheduleFormat.classifyCron("30 8 * * *"))
    assertEquals(CronDisplay.WeekdaysAt(9, 0), ScheduleFormat.classifyCron("0 9 * * 1-5"))
    assertEquals(CronDisplay.Custom("*/15 * * * *"), ScheduleFormat.classifyCron("*/15 * * * *"))
    assertEquals(CronDisplay.Custom("0 9 * * 1"), ScheduleFormat.classifyCron("0 9 * * 1"))
  }

  @Test
  fun classifiesRunDurationSafely() {
    assertNull(ScheduleFormat.classifyDuration(startedAt = 1_000L, finishedAt = null))
    assertEquals(RunDurationDisplay.Seconds(0), ScheduleFormat.classifyDuration(1_000L, 500L))
    assertEquals(RunDurationDisplay.Seconds(42), ScheduleFormat.classifyDuration(1_000L, 43_000L))
    assertEquals(RunDurationDisplay.MinutesSeconds(2, 5), ScheduleFormat.classifyDuration(1_000L, 126_000L))
  }

  @Test
  fun formatsTimestampsAndDateClockByCalendarRelation() {
    val now = ZonedDateTime.of(2026, 5, 10, 8, 0, 0, 0, utc).toInstant().toEpochMilli()
    val sameDay = ZonedDateTime.of(2026, 5, 10, 14, 5, 0, 0, utc).toInstant().toEpochMilli()
    val sameYear = ZonedDateTime.of(2026, 6, 3, 9, 15, 0, 0, utc).toInstant().toEpochMilli()
    val nextYear = ZonedDateTime.of(2027, 1, 2, 7, 45, 0, 0, utc).toInstant().toEpochMilli()

    assertEquals("14:05", ScheduleFormat.formatTimestamp(sameDay, now, utc, Locale.US))
    assertEquals("Jun 3, 09:15", ScheduleFormat.formatTimestamp(sameYear, now, utc, Locale.US))
    assertEquals("Jan 2, 2027 07:45", ScheduleFormat.formatTimestamp(nextYear, now, utc, Locale.US))
    assertEquals("Jun 3, 2026", ScheduleFormat.formatDate(sameYear, utc, Locale.US))
    assertEquals("09:15", ScheduleFormat.formatClock(sameYear, utc, Locale.US))
  }

  @Test
  fun appendsNonLocalCronTimezoneSuffixOnlyWhenDifferentFromDisplayZone() {
    val jakarta = ZoneId.of("Asia/Jakarta")
    assertEquals("Daily at 08:00 (UTC)", ScheduleFormat.formatCronZoneSuffix("Daily at 08:00", "UTC", jakarta))
    assertEquals("Daily at 08:00", ScheduleFormat.formatCronZoneSuffix("Daily at 08:00", "Asia/Jakarta", jakarta))
    assertEquals("Daily at 08:00", ScheduleFormat.formatCronZoneSuffix("Daily at 08:00", "", jakarta))
  }

  @Test
  fun resolvesHistoricalRunChatLocationPreferringRunCwdThenSessionIndexThenJobCwd() {
    val noSession = ScheduleRun(1L, "j", 10L, 20L, ScheduleRunStatus.Failed, sessionPath = null, cwd = "/w/old")
    assertNull(resolveRunChatLocation(noSession, fallbackJobCwd = "/w/new"))

    val withRunCwd = ScheduleRun(2L, "j", 10L, 20L, ScheduleRunStatus.Succeeded, "/s/1.jsonl", cwd = "/w/old")
    assertEquals(
      ChatLocation("/w/old", "/s/1.jsonl"),
      resolveRunChatLocation(withRunCwd, fallbackJobCwd = "/w/new") { "/w/indexed" },
    )

    val legacyRun = ScheduleRun(3L, "j", 10L, 20L, ScheduleRunStatus.Succeeded, "/s/2.jsonl", cwd = null)
    assertEquals(
      ChatLocation("/w/indexed", "/s/2.jsonl"),
      resolveRunChatLocation(legacyRun, fallbackJobCwd = "/w/new") { "/w/indexed" },
    )
    assertEquals(
      ChatLocation("/w/new", "/s/2.jsonl"),
      resolveRunChatLocation(legacyRun, fallbackJobCwd = "/w/new") { null },
    )
  }
}
