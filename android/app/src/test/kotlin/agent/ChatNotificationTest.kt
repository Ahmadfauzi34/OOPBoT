package app.oopbot.agent

import app.oopbot.core.model.ScheduleSpec
import app.oopbot.core.model.ScheduledJob
import app.oopbot.core.model.ScheduledPromptEnvelope
import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ChatNotificationTest {
  @Test
  fun unnamedChatsInOneFolderNeverShareATagOrTapTarget() {
    // Two new chats in one folder, neither named by engine yet: each keeps its process's own tag.
    assertEquals("unnamed-1", ChatNotification.tag(sessionFile = null, unnamedTag = "unnamed-1"))
    assertEquals("unnamed-2", ChatNotification.tag(sessionFile = null, unnamedTag = "unnamed-2"))
    assertEquals("/w/app/s1.jsonl", ChatNotification.tag(sessionFile = "/w/app/s1.jsonl", unnamedTag = "unnamed-1"))

    // The tap intent's data names the chat, so colliding request codes can't open the wrong one.
    assertNotEquals(ChatNotification.chatData("unnamed-1"), ChatNotification.chatData("unnamed-2"))
    assertNotEquals(ChatNotification.chatData("/w/a b.jsonl"), ChatNotification.chatData("/w/a+b.jsonl"))
    assertEquals(ChatNotification.chatData("/w/app/s1.jsonl"), ChatNotification.chatData("/w/app/s1.jsonl"))
  }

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
