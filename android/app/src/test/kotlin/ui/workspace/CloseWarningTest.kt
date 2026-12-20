package app.oopbot.ui.workspace

import app.oopbot.R
import app.oopbot.host.FileContent
import app.oopbot.workspace.FileTab
import app.oopbot.workspace.WorkspaceTab
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class CloseWarningTest {
  private fun fileTab() = FileTab(
    id = 1,
    cwd = "/work",
    path = "note.txt",
    read = { _, _, _ -> FileContent.Text("before", 6, "hash-before") },
  )

  @Test
  fun aCleanFileClosesWithoutAsking() = runBlocking {
    val file = fileTab()
    file.reload()
    assertNull(WorkspaceTab.File(file).closeWarning())
    file.startEdit()
    assertNull(WorkspaceTab.File(file).closeWarning())
  }

  @Test
  fun aDirtyFileAsksBeforeClosingFromAnyPath() = runBlocking {
    val file = fileTab()
    file.reload()
    file.startEdit()
    file.updateDraft("after")
    val warning = WorkspaceTab.File(file).closeWarning()
    assertEquals(R.string.file_discard_title, warning?.title)
    assertEquals(R.string.file_discard_note, warning?.text)
    assertEquals(R.string.file_discard, warning?.confirm)
    assertEquals("note.txt", warning?.textArg)
  }
}
