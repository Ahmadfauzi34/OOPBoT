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
  fun pinnedWorkspaceRecognisedWithOrWithoutSlash() {
    assertTrue(OopbotHome.isWorkspace(OopbotHome.WORKSPACE))
    assertTrue(OopbotHome.isWorkspace(OopbotHome.WORKSPACE + "/"))
    assertFalse(OopbotHome.isWorkspace(OopbotHome.ROOT))
    assertFalse(OopbotHome.isWorkspace(OopbotHome.TERMUX_HOME))
  }
}
