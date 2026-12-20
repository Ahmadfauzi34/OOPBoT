package app.oopbot.workspace

import app.oopbot.host.FileContent
import app.oopbot.host.FileError
import app.oopbot.host.HostText
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class FileTabEditorTest {
  private var disk = "before"
  private var diskHash = "hash-before"
  private var reads = 0

  private fun tab() = FileTab(
    id = 1,
    cwd = "/work",
    path = "note.txt",
    read = { _, _, _ ->
      reads++
      FileContent.Text(disk, disk.length.toLong(), diskHash)
    },
    write = { _, _, _, content, baseHash, force ->
      if (!force && baseHash != diskHash) {
        throw FileError(HostText("This file changed since you opened it."), "files_conflict")
      }
      disk = content
      diskHash = "hash-$content"
      diskHash
    },
  )

  @Test
  fun editingTracksDirtyAndSaveCarriesTheReadHash() = runBlocking {
    val tab = tab()
    tab.reload()
    tab.startEdit()
    assertTrue(tab.editing)
    assertFalse(tab.dirty)
    tab.updateDraft("after")
    assertTrue(tab.dirty)
    assertEquals(SaveOutcome.Saved, tab.save())
    assertFalse(tab.editing)
    assertFalse(tab.dirty)
    assertEquals("after", disk)
    val shown = (tab.state.value as FileState.Loaded).content as FileContent.Text
    assertEquals("after", shown.text)
    assertEquals("hash-after", shown.hash)
  }

  @Test
  fun aChangedFileConflictsAndForceOverwrites() = runBlocking {
    val tab = tab()
    tab.reload()
    tab.startEdit()
    tab.updateDraft("mine")
    // The agent writes meanwhile: the hash the draft was read at is stale.
    disk = "agent"
    diskHash = "hash-agent"
    assertEquals(SaveOutcome.Conflict, tab.save())
    assertTrue(tab.editing)
    assertEquals("mine", tab.draft)
    assertEquals("agent", disk)
    assertEquals(SaveOutcome.Saved, tab.save(force = true))
    assertEquals("mine", disk)
  }

  @Test
  fun reloadNeverClobbersADirtyDraft() = runBlocking {
    val tab = tab()
    tab.reload()
    tab.startEdit()
    tab.updateDraft("mine")
    disk = "agent"
    diskHash = "hash-agent"
    val readsBefore = reads
    tab.reload()
    assertEquals(readsBefore, reads)
    assertEquals("mine", tab.draft)
    tab.discardEdit()
    assertFalse(tab.editing)
    tab.reload()
    val shown = (tab.state.value as FileState.Loaded).content as FileContent.Text
    assertEquals("agent", shown.text)
  }

  @Test
  fun binaryContentCannotBeEdited() = runBlocking {
    val tab = FileTab(2, "/work", "bin.dat", read = { _, _, _ -> FileContent.Binary(3) })
    tab.reload()
    tab.startEdit()
    assertFalse(tab.editing)
  }
}
