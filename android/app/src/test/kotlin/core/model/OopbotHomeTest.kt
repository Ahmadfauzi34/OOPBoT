package app.oopbot.core.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class OopbotHomeTest {
  @Test
  fun freshChatStartsInOopbotWorkspaceNotTermuxHome() {
    assertEquals("/data/data/com.termux/files/home/.oopbot/workspace", OopbotHome.freshChatCwd(null))
    assertEquals(OopbotHome.WORKSPACE, OopbotHome.freshChatCwd(""))
  }

  @Test
  fun existingDefaultIsNotHijacked() {
    val mine = "/data/data/com.termux/files/home/project"
    assertEquals(mine, OopbotHome.freshChatCwd(mine))
  }

  @Test
  fun legacySessionPathCanonicalizesToSystem() {
    val legacy = "/data/data/com.termux/files/home/.oopbot/sessions/proj/chat.jsonl"
    val current = "/data/data/com.termux/files/home/.oopbot/system/sessions/proj/chat.jsonl"
    assertEquals(current, OopbotHome.canonicalSessionPath(legacy))
    assertEquals(current, OopbotHome.canonicalSessionPath(current))
    assertEquals(legacy, OopbotHome.legacySessionPath(current))
    val outside = "/data/data/com.termux/files/home/project/sessions/chat.jsonl"
    assertEquals(outside, OopbotHome.canonicalSessionPath(outside))
  }

  @Test
  fun scheduleOwnershipSurvivesSystemMigration() {
    val legacy = "/data/data/com.termux/files/home/.oopbot/sessions/proj/chat.jsonl"
    val current = "/data/data/com.termux/files/home/.oopbot/system/sessions/proj/chat.jsonl"
    val other = "/data/data/com.termux/files/home/.oopbot/system/sessions/proj/other.jsonl"
    fun job(creator: String?, bound: String?) = ScheduledJob(
      id = "j1",
      name = "job",
      cwd = "/data/data/com.termux/files/home/project",
      sessionPath = bound,
      creatorSessionPath = creator,
      prompt = "ping",
      spec = ScheduleSpec.Once(1_000L),
      timezone = "Asia/Jakarta",
      createdAt = 1L,
      updatedAt = 1L,
    )
    // Recorded before the migration, asked from the migrated chat:
    // list/cancel ownership holds for creator and bound alike.
    assertTrue(job(creator = legacy, bound = null).belongsToSession(current))
    assertTrue(job(creator = null, bound = legacy).belongsToSession(current))
    assertTrue(job(creator = current, bound = null).belongsToSession(legacy))
    assertFalse(job(creator = legacy, bound = null).belongsToSession(other))
    assertFalse(job(creator = null, bound = null).belongsToSession(current))
  }

  @Test
  fun pinnedWorkspaceRecognisedWithOrWithoutSlash() {
    assertTrue(OopbotHome.isWorkspace(OopbotHome.WORKSPACE))
    assertTrue(OopbotHome.isWorkspace(OopbotHome.WORKSPACE + "/"))
    assertFalse(OopbotHome.isWorkspace(OopbotHome.ROOT))
    assertFalse(OopbotHome.isWorkspace(OopbotHome.TERMUX_HOME))
  }
}
