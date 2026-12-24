package app.oopbot.data

import app.oopbot.core.model.OopbotHome
import app.oopbot.core.model.folderKey
import app.oopbot.core.model.sameFolder
import app.oopbot.host.SessionInfo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class WorkspacesTest {
  private fun session(path: String, cwd: String) = SessionInfo(
    path = path,
    id = path,
    cwd = cwd,
    cwdExists = true,
    name = null,
    created = 0,
    modified = 0,
    messageCount = 0,
    firstMessage = "",
  )

  private fun summary(list: List<Workspace>) = list.map { it.cwd to it.chats.map(SessionInfo::path) }

  @Test
  fun emptyAddedFoldersComeFirstNewestAddedFirst() {
    val sessions = listOf(session("a2", "/w/a"), session("b1", "/w/b"), session("a1", "/w/a"))
    val result = workspaces(sessions, added = listOf("/w/new", "/w/older", "/w/b"))
    assertEquals(
      listOf(
        OopbotHome.WORKSPACE to emptyList(),
        "/w/new" to emptyList(),
        "/w/older" to emptyList(),
        "/w/a" to listOf("a2", "a1"),
        "/w/b" to listOf("b1"),
      ),
      summary(result),
    )
  }

  @Test
  fun trailingSlashesAreTheSameFolder() {
    val result = workspaces(listOf(session("x", "/w/a/")), added = listOf("/w/a", "/w/c/", "/w/c"))
    assertEquals(
      listOf(OopbotHome.WORKSPACE to emptyList(), "/w/c" to emptyList(), "/w/a" to listOf("x")),
      summary(result),
    )
    assertTrue(sameFolder("/w/a/", "/w/a"))
    assertEquals("/", folderKey("/"))
  }

  @Test
  fun oopbotHomeIsPinnedFirstWithItsChatsAndNeverDuplicated() {
    val sessions = listOf(session("a1", "/w/a"), session("h1", OopbotHome.WORKSPACE + "/"))
    val result = workspaces(sessions, added = listOf(OopbotHome.WORKSPACE, "/w/new"))
    assertEquals(
      listOf(
        OopbotHome.WORKSPACE to listOf("h1"),
        "/w/new" to emptyList(),
        "/w/a" to listOf("a1"),
      ),
      summary(result),
    )
  }

  @Test
  fun oopbotHomeShowsEvenWithNoChatsOrAddedFolders() {
    assertEquals(listOf(OopbotHome.WORKSPACE to emptyList<String>()), summary(workspaces(emptyList(), emptyList())))
  }
}
