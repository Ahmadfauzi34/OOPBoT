package app.oopbot.schedule

import app.oopbot.core.model.MisfirePolicy
import app.oopbot.core.model.OverlapPolicy
import app.oopbot.core.model.ScheduleSpec
import java.time.ZoneId
import java.time.ZonedDateTime
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ScheduleProposalParserTest {
  private val utc = ZoneId.of("UTC")
  private val jakarta = ZoneId.of("Asia/Jakarta")
  private val baseNow = ZonedDateTime.of(2026, 12, 1, 8, 0, 0, 0, utc).toInstant().toEpochMilli()
  private val processCwd = "/data/data/com.termux/files/home/app"
  private val otherWorkspace = "/data/data/com.termux/files/home/other"

  @Test
  fun parsesValidCronAndIntervalProposalsWithDeferredAnchor() {
    val cronJson = JSONObject()
      .put("name", "Morning check")
      .put("prompt", "Check git status")
      .put("kind", "cron")
      .put("expression", "0 8 * * 1-5")
      .put("timezone", "Asia/Jakarta")
      .put("overlapPolicy", "queue")
      .put("misfirePolicy", "run_once")
      .put("maxRunMinutes", 30)

    val cronRes = ScheduleProposalParser.parse(cronJson, processCwd, listOf(processCwd), baseNow, utc)
    val cron = (cronRes as ScheduleProposalParseResult.Valid).proposal
    assertEquals("Morning check", cron.name)
    assertEquals(processCwd, cron.cwd)
    assertEquals("Asia/Jakarta", cron.timezone)
    assertEquals(ParsedScheduleSpec.Cron("0 8 * * 1-5", "Asia/Jakarta"), cron.spec)
    assertEquals(OverlapPolicy.Queue, cron.overlapPolicy)
    assertEquals(MisfirePolicy.RunOnce, cron.misfirePolicy)
    assertEquals(1800, cron.maxRunSeconds)

    val intervalJson = JSONObject()
      .put("name", "Hourly sync")
      .put("prompt", "Sync logs")
      .put("kind", "interval")
      .put("everyMinutes", 60)
      .put("cwd", ".")
    val intervalRes = ScheduleProposalParser.parse(intervalJson, processCwd, emptyList(), baseNow, jakarta)
    val interval = (intervalRes as ScheduleProposalParseResult.Valid).proposal
    assertEquals(ParsedScheduleSpec.Interval(60), interval.spec)

    val approvalNow = baseNow + 120_000L
    val built = interval.toNewScheduledJob(approvalNow, activeSessionFile = null) as ScheduleJobBuildResult.Ready
    assertEquals(ScheduleSpec.Interval(everyMinutes = 60, anchorMillis = approvalNow), built.draft.spec)
  }

  @Test
  fun parsesOnceIsoInEffectiveZoneAndRejectsExpiryAtApprovalTime() {
    val onceJson = JSONObject()
      .put("name", "Deploy reminder")
      .put("prompt", "Check release")
      .put("kind", "once")
      .put("triggerAt", "2026-12-01T16:30:00")
      .put("timezone", "Asia/Jakarta")
    val onceRes = ScheduleProposalParser.parse(onceJson, processCwd, emptyList(), baseNow, utc)
    val once = (onceRes as ScheduleProposalParseResult.Valid).proposal
    val expectedMillis = ZonedDateTime.of(2026, 12, 1, 16, 30, 0, 0, jakarta).toInstant().toEpochMilli()
    assertEquals(ParsedScheduleSpec.Once(expectedMillis), once.spec)

    assertTrue(once.toNewScheduledJob(expectedMillis - 1_000L, null) is ScheduleJobBuildResult.Ready)
    assertTrue(once.toNewScheduledJob(expectedMillis, null) is ScheduleJobBuildResult.Invalid)
  }

  @Test
  fun enforcesWorkspaceAndReuseSessionGuardrails() {
    val otherJson = JSONObject()
      .put("name", "Other repo")
      .put("prompt", "Check tests")
      .put("kind", "interval")
      .put("everyMinutes", 15)
      .put("cwd", "$otherWorkspace/")
      .put("reuseSession", false)
    val otherOk = ScheduleProposalParser.parse(otherJson, processCwd, listOf(otherWorkspace), baseNow, utc)
    assertEquals(otherWorkspace, (otherOk as ScheduleProposalParseResult.Valid).proposal.cwd)

    val unknown = ScheduleProposalParser.parse(
      otherJson.put("cwd", "/tmp/unregistered"),
      processCwd,
      listOf(otherWorkspace),
      baseNow,
      utc,
    )
    assertTrue(unknown is ScheduleProposalParseResult.Invalid)

    val crossReuse = ScheduleProposalParser.parse(
      otherJson.put("cwd", otherWorkspace).put("reuseSession", true),
      processCwd,
      listOf(processCwd, otherWorkspace),
      baseNow,
      utc,
    )
    assertTrue(crossReuse is ScheduleProposalParseResult.Invalid)
    assertTrue((crossReuse as ScheduleProposalParseResult.Invalid).error.contains("reuseSession"))

    val sameReuseRes = ScheduleProposalParser.parse(
      otherJson.put("cwd", "$processCwd/").put("reuseSession", true),
      processCwd,
      emptyList(),
      baseNow,
      utc,
    )
    val sameReuse = (sameReuseRes as ScheduleProposalParseResult.Valid).proposal
    assertTrue(sameReuse.toNewScheduledJob(baseNow, activeSessionFile = null) is ScheduleJobBuildResult.Invalid)
    val ready = sameReuse.toNewScheduledJob(baseNow, activeSessionFile = "/s/active.jsonl")
    assertEquals("/s/active.jsonl", (ready as ScheduleJobBuildResult.Ready).draft.sessionPath)
  }

  @Test
  fun rejectsInvalidCronTimezonePastOnceAndBadBounds() {
    val badCron = JSONObject()
      .put("name", "Bad cron")
      .put("prompt", "Hi")
      .put("kind", "cron")
      .put("expression", "0 0 31 2 *")
    val badCronRes = ScheduleProposalParser.parse(badCron, processCwd, emptyList(), baseNow, utc)
    assertTrue(badCronRes is ScheduleProposalParseResult.Invalid)

    val badTz = badCron.put("expression", "0 8 * * *").put("timezone", "Mars/Olympus")
    val badTzRes = ScheduleProposalParser.parse(badTz, processCwd, emptyList(), baseNow, utc)
    assertTrue(badTzRes is ScheduleProposalParseResult.Invalid)

    val pastOnce = JSONObject()
      .put("name", "Past")
      .put("prompt", "Hi")
      .put("kind", "once")
      .put("triggerAt", "2026-12-01T07:59:00Z")
    val pastOnceRes = ScheduleProposalParser.parse(pastOnce, processCwd, emptyList(), baseNow, utc)
    assertTrue(pastOnceRes is ScheduleProposalParseResult.Invalid)

    val badMaxRun = JSONObject()
      .put("name", "Too long")
      .put("prompt", "Hi")
      .put("kind", "interval")
      .put("everyMinutes", 15)
      .put("maxRunMinutes", 90)
    val badMaxRunRes = ScheduleProposalParser.parse(badMaxRun, processCwd, emptyList(), baseNow, utc)
    assertTrue(badMaxRunRes is ScheduleProposalParseResult.Invalid)

    assertNull(ScheduleProposalParser.parseIsoTriggerMillis("not-a-date", utc))
  }

  @Test
  fun parsesTargetChatCurrentAndNewAndRejectsConflicts() {
    val currentJson = JSONObject()
      .put("name", "Continue here")
      .put("prompt", "Check build")
      .put("kind", "interval")
      .put("everyMinutes", 15)
      .put("targetChat", "current")
    val currentRes = ScheduleProposalParser.parse(currentJson, processCwd, emptyList(), baseNow, utc)
    val current = (currentRes as ScheduleProposalParseResult.Valid).proposal
    assertTrue(current.reuseSession)
    val bound = current.toNewScheduledJob(baseNow, activeSessionFile = "/s/creator.jsonl")
    assertEquals("/s/creator.jsonl", (bound as ScheduleJobBuildResult.Ready).draft.sessionPath)

    val newJson = JSONObject()
      .put("name", "Fresh chat")
      .put("prompt", "Check logs")
      .put("kind", "interval")
      .put("everyMinutes", 15)
      .put("targetChat", "new")
    val freshRes = ScheduleProposalParser.parse(newJson, processCwd, emptyList(), baseNow, utc)
    val fresh = (freshRes as ScheduleProposalParseResult.Valid).proposal
    assertFalse(fresh.reuseSession)
    val unbound = fresh.toNewScheduledJob(baseNow, activeSessionFile = "/s/creator.jsonl")
    assertNull((unbound as ScheduleJobBuildResult.Ready).draft.sessionPath)
    // Fresh-chat runs still record the creating chat, so it can list/cancel its own schedule.
    assertEquals("/s/creator.jsonl", unbound.draft.creatorSessionPath)

    for (invalid in listOf("unknown", "", "   ")) {
      val badTarget = ScheduleProposalParser.parse(
        newJson.put("targetChat", invalid),
        processCwd,
        emptyList(),
        baseNow,
        utc,
      )
      assertTrue(badTarget is ScheduleProposalParseResult.Invalid)
    }

    val conflict = ScheduleProposalParser.parse(
      currentJson.put("reuseSession", false),
      processCwd,
      emptyList(),
      baseNow,
      utc,
    )
    assertTrue(conflict is ScheduleProposalParseResult.Invalid)
  }
}
