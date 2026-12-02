package app.oopbot.agent

import app.oopbot.core.model.ScheduleSpec
import app.oopbot.core.model.ScheduledJob
import app.oopbot.core.model.ScheduledPromptEnvelope
import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ChatNotificationTest {
  @Test
  fun chatTitleStripsScheduledPromptEnvelopeMetadata() {
    val job = ScheduledJob(
      id = "job-1",
      name = "Morning Brief",
      cwd = "/w/app",
      prompt = "Summarize open pull requests",
      spec = ScheduleSpec.Cron("0 8 * * *", "UTC"),
      timezone = "UTC",
      createdAt = 1L,
      updatedAt = 1L,
    )
    val enveloped = ScheduledPromptEnvelope.format(job, Instant.parse("2026-12-01T08:00:00Z").toEpochMilli())

    assertEquals(
      "[Scheduled: Morning Brief]",
      ChatNotification.chatTitle(sessionName = null, firstUserText = enveloped),
    )
    assertEquals("Custom Name", ChatNotification.chatTitle(sessionName = "Custom Name", firstUserText = enveloped))
    assertEquals("Plain prompt", ChatNotification.chatTitle(sessionName = "  ", firstUserText = "Plain prompt"))
    assertNull(ChatNotification.chatTitle(sessionName = "  ", firstUserText = "  "))
  }
}
