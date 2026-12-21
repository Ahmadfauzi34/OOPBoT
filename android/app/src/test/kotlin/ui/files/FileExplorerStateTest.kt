package app.oopbot.ui.files

import androidx.compose.runtime.saveable.SaverScope
import app.oopbot.core.model.ExplorerSort
import app.oopbot.host.BatchResult
import app.oopbot.host.FileChunk
import app.oopbot.host.FileEntry
import app.oopbot.host.FileError
import app.oopbot.host.FilesRootKind
import app.oopbot.host.FilesSearch
import app.oopbot.host.HostText
import app.oopbot.host.SearchHit
import app.oopbot.host.SearchMode
import app.oopbot.host.SearchResults
import app.oopbot.host.TrashEntry
import app.oopbot.host.UploadPart
import app.oopbot.host.WorkspaceFolders
import java.io.ByteArrayInputStream
import java.io.InputStream
import kotlin.io.path.createTempDirectory
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.yield
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class FileExplorerStateTest {
  private fun folder(path: String) =
    FileEntry(path.substringAfterLast('/'), path, isDirectory = true, size = 0, modified = 0)

  private fun file(path: String) =
    FileEntry(path.substringAfterLast('/'), path, isDirectory = false, size = 0, modified = 0)

  /**
   * A workspace whose folders are [folders]; listing any other path fails as the host does for a missing one, with
   * the host's `files_gone` code, as the real `FileHost` sends it — a codeless failure would take a different path
   * through the state. [createFailure] fails creating a folder the same way.
   */
  private class Folders(var folders: Map<String, List<FileEntry>>) :
    WorkspaceFolders,
    FilesSearch {
    var stalled = emptySet<String>()
    var createFailure: FileError? = null

    /** When set, the next listing captures its result, then waits for the gate before returning it. */
    var listGate: CompletableDeferred<Unit>? = null
    var listCalls = 0

    override suspend fun list(root: String, kind: FilesRootKind, path: String): List<FileEntry> {
      if (path in stalled) awaitCancellation()
      listCalls++
      val entries = folders[path]
      listGate?.let { gate ->
        listGate = null
        gate.await()
      }
      return entries ?: throw FileError(HostText("This file or folder no longer exists."), "files_gone")
    }

    var created: Triple<FilesRootKind, String, String>? = null

    override suspend fun createFolder(root: String, kind: FilesRootKind, parent: String, name: String): String {
      created = Triple(kind, parent, name)
      createFailure?.let { throw it }
      return if (parent == ROOT_FOLDER) name else "$parent/$name"
    }

    var createdFile: Triple<FilesRootKind, String, String>? = null

    override suspend fun createFile(root: String, kind: FilesRootKind, parent: String, name: String): String {
      createdFile = Triple(kind, parent, name)
      createFailure?.let { throw it }
      return if (parent == ROOT_FOLDER) name else "$parent/$name"
    }

    var renamed: Triple<FilesRootKind, String, String>? = null

    override suspend fun rename(root: String, kind: FilesRootKind, path: String, name: String): String {
      renamed = Triple(kind, path, name)
      createFailure?.let { throw it }
      val parent = path.substringBeforeLast('/', ROOT_FOLDER)
      return if (parent == ROOT_FOLDER) name else "$parent/$name"
    }

    var trashed: List<String>? = null
    var batchFailure: String? = null

    override suspend fun trash(root: String, kind: FilesRootKind, paths: List<String>): List<BatchResult> {
      trashed = paths
      return paths.map { BatchResult(it, ok = it != batchFailure, error = "nope".takeIf { _ -> it == batchFailure }) }
    }

    override suspend fun trashList(root: String, kind: FilesRootKind): List<TrashEntry> = emptyList()

    override suspend fun restore(root: String, kind: FilesRootKind, ids: List<String>): List<BatchResult> =
      ids.map { BatchResult(it, ok = true) }

    override suspend fun purge(root: String, kind: FilesRootKind, ids: List<String>, all: Boolean) =
      ids.map { BatchResult(it, ok = true) }

    var transferred: Triple<List<String>, String, Boolean>? = null
    var onTransfer: (() -> Unit)? = null

    override suspend fun transfer(
      root: String,
      kind: FilesRootKind,
      paths: List<String>,
      dest: String,
      copy: Boolean,
    ): List<BatchResult> {
      transferred = Triple(paths, dest, copy)
      onTransfer?.invoke()
      return paths.map { BatchResult(it, ok = it != batchFailure, error = "nope".takeIf { _ -> it == batchFailure }) }
    }

    var chunkSource = ByteArray(0)
    val uploaded = mutableListOf<ByteArray>()
    val uploadFinals = mutableListOf<Boolean>()
    var uploadAborted = false
    var uploadFailure: FileError? = null

    /** When set, a non-abort chunk waits here; the abort yields first, as a real request suspends. */
    var uploadGate: CompletableDeferred<Unit>? = null

    /** When set, only the final chunk waits here: the bar already reads 100%. */
    var uploadFinalGate: CompletableDeferred<Unit>? = null
    val uploadFinalReached = CompletableDeferred<Unit>()

    override suspend fun readChunk(root: String, kind: FilesRootKind, path: String, offset: Long): FileChunk {
      val slice = chunkSource.drop(offset.toInt()).take(4).toByteArray()
      return FileChunk(slice, offset, chunkSource.size.toLong(), offset + slice.size >= chunkSource.size)
    }

    override suspend fun uploadChunk(root: String, kind: FilesRootKind, part: UploadPart): Long {
      if (part.abort) {
        yield()
        uploadAborted = true
        return 0
      }
      uploadGate?.await()
      if (part.final) {
        uploadFinalReached.complete(Unit)
        uploadFinalGate?.await()
      }
      uploadFailure?.let { throw it }
      uploaded += part.bytes
      uploadFinals += part.final
      return part.offset + part.bytes.size
    }

    var searchHits = emptyList<SearchHit>()
    var searchTruncated = false
    var searchGate: CompletableDeferred<Unit>? = null
    var searched: Triple<FilesRootKind, String, SearchMode>? = null
    var searchCalls = 0

    override suspend fun search(root: String, kind: FilesRootKind, query: String, mode: SearchMode): SearchResults {
      searched = Triple(kind, query, mode)
      searchCalls++
      val hits = searchHits
      searchGate?.await()
      return SearchResults(hits, searchTruncated)
    }
  }

  private val workspace = mapOf(
    ROOT_FOLDER to listOf(folder("src"), folder("docs"), file(".env"), file("README.md")),
    "src" to listOf(folder("src/main"), file("src/.cache"), file("src/app.ts")),
    "src/main" to listOf(file("src/main/index.ts"), file("src/main/util.ts")),
    "docs" to listOf(file("docs/guide.md")),
  )

  private fun restored(folders: Folders, expanded: Set<String>, anchor: ScrollAnchor?) =
    FileExplorerState("/work", folders, initiallyExpanded = expanded, savedAnchor = anchor)

  /** Lists [state] again as the explorer does on opening, then scrolls it back; returns its rows. */
  private fun reopen(state: FileExplorerState, showHidden: Boolean = true): List<String> {
    runBlocking { state.refresh() }
    val rows = explorerRows(state.directories, state.expanded, showHidden, ExplorerSort.Default)
    state.restoreScroll(rows)
    return rows.map { it.entry.path }
  }

  private fun FileExplorerState.position() = ListPosition(list.firstVisibleItemIndex, list.firstVisibleItemScrollOffset)

  @Test
  fun aRestoredTreeReopensItsFoldersScrolledBackToItsTopRow() {
    val state = restored(Folders(workspace), setOf("src", "src/main"), ScrollAnchor("src/main/util.ts", 12))
    assertTrue(state.restoringScroll)

    val rows = reopen(state)

    assertEquals(setOf("src", "src/main"), state.expanded)
    assertEquals(ListPosition(rows.indexOf("src/main/util.ts"), 12), state.position())
    assertFalse(state.restoringScroll)
  }

  @Test
  fun closingTheExplorerBeforeItsFoldersAreListedKeepsTheSavedPositionForNextTime() {
    val folders = Folders(workspace).apply { stalled = setOf("src/main") }
    val state = restored(folders, setOf("src", "src/main"), ScrollAnchor("src/main/util.ts", 12))
    runBlocking {
      val refresh = launch { state.refresh() }
      while (ROOT_FOLDER !in state.directories) yield()
      refresh.cancelAndJoin()
    }
    state.restoreScroll(explorerRows(state.directories, state.expanded, showHidden = true, ExplorerSort.Default))

    assertTrue(state.restoringScroll)

    folders.stalled = emptySet()
    val rows = reopen(state)

    assertEquals(ListPosition(rows.indexOf("src/main/util.ts"), 12), state.position())
  }

  @Test
  fun anExpandedFolderDeletedSinceSavingCollapsesAndTheListScrollsToItsNearestFolder() {
    val folders = Folders(workspace - "src/main" + ("src" to listOf(file("src/app.ts"))))
    val state = restored(folders, setOf("src", "src/main"), ScrollAnchor("src/main/util.ts", 12))

    val rows = reopen(state)

    assertEquals(setOf("src"), state.expanded)
    assertEquals(ListPosition(rows.indexOf("src"), 0), state.position())
    // The deleted folder's `files_gone` must not lose the tree: the top folder still lists, with no failure.
    assertNull(state.failure)
    assertTrue(ROOT_FOLDER in state.directories)
  }

  @Test
  fun expandingAGoneFolderWithAHostErrorCodeReportsItAndKeepsTheTree() {
    val state = restored(Folders(workspace), setOf("src"), anchor = null)
    reopen(state)

    val reported = runBlocking { state.toggle(folder("old")) }

    assertEquals("This file or folder no longer exists.", reported)
    assertNull(state.failure)
    assertEquals(setOf("src"), state.expanded)
    assertEquals(setOf(ROOT_FOLDER, "src"), state.directories.keys)
  }

  @Test
  fun aCreateFolderRefusedWithAHostErrorCodeReportsItAndKeepsTheTree() {
    val folders = Folders(workspace).apply {
      createFailure = FileError(HostText("A file or folder named x already exists."), "files_name_taken")
    }
    val state = restored(folders, setOf("src"), anchor = null)
    reopen(state)

    val reported = runBlocking { state.createFolder(ROOT_FOLDER, "x") }

    assertEquals("A file or folder named x already exists.", reported)
    assertNull(state.failure)
    assertEquals(setOf("src"), state.expanded)
    assertEquals(setOf(ROOT_FOLDER, "src"), state.directories.keys)
  }

  @Test
  fun aCreateFolderRefusedWithAConnectionLossCodeLosesTheTree() {
    val folders = Folders(workspace).apply {
      createFailure = FileError(HostText("devbox isn't connected."), "remote_not_connected")
    }
    val state = restored(folders, setOf("src"), anchor = null)
    reopen(state)

    val reported = runBlocking { state.createFolder(ROOT_FOLDER, "x") }

    assertNull(reported)
    assertEquals("devbox isn't connected.", state.failure)
    assertEquals("remote_not_connected", state.failureCode)
    assertEquals(emptyMap<String, List<FileEntry>>(), state.directories)
    assertEquals(setOf("src"), state.expanded)
  }

  @Test
  fun newFolderParentIsTheFolderItselfOrTheFilesParent() {
    assertEquals("src", newFolderParent(folder("src")))
    assertEquals("src/main", newFolderParent(folder("src/main")))
    assertEquals("src", newFolderParent(file("src/app.ts")))
    assertEquals(ROOT_FOLDER, newFolderParent(file("README.md")))
  }

  @Test
  fun creatingAFolderInContextPassesParentAndKindAndExpandsIt() {
    val folders = Folders(workspace)
    val state = FileExplorerState("/work", folders, FilesRootKind.Home)
    reopen(state)

    val reported = runBlocking { state.createFolder("src", "new") }

    assertNull(reported)
    assertEquals(Triple(FilesRootKind.Home, "src", "new"), folders.created)
    assertTrue("src" in state.expanded)
  }

  @Test
  fun creatingAFileInContextPassesParentAndKindAndExpandsIt() {
    val folders = Folders(workspace)
    val state = FileExplorerState("/work", folders, FilesRootKind.Home)
    reopen(state)

    val reported = runBlocking { state.createFile("src", "new.txt") }

    assertNull(reported)
    assertEquals(Triple(FilesRootKind.Home, "src", "new.txt"), folders.createdFile)
    assertTrue("src" in state.expanded)
  }

  @Test
  fun renamingAFolderKeepsItExpandedUnderTheNewPath() {
    val folders = Folders(workspace)
    val state = restored(folders, setOf("src", "src/main"), anchor = null)
    reopen(state)

    val reported = runBlocking { state.rename(folder("src"), "source") }

    assertNull(reported)
    assertEquals(Triple(FilesRootKind.Workspace, "src", "source"), folders.renamed)
    assertEquals(setOf("source", "source/main"), state.expanded)
    assertTrue("source/main" in state.directories.keys)
  }

  @Test
  fun renamingToTheSameNameAsksNothingOfTheHost() {
    val folders = Folders(workspace)
    val state = restored(folders, setOf("src"), anchor = null)
    reopen(state)

    assertNull(runBlocking { state.rename(file("README.md"), "README.md") })
    assertNull(folders.renamed)
  }

  @Test
  fun propertiesSizeReadsAsAPersonReadsIt() {
    assertEquals("0 B", formatSize(0))
    assertEquals("512 B", formatSize(512))
    assertEquals("1.0 KB", formatSize(1024))
    assertEquals("1.5 MB", formatSize(1536 * 1024))
    assertEquals("a.bin — 42% (420 B of 1000 B)", transferProgressLabel(TransferProgress("a.bin", 420, 1000)))
    assertEquals("a.bin — 100% (4.0 KB of 2.0 KB)", transferProgressLabel(TransferProgress("a.bin", 4096, 2048)))
    assertEquals("a.bin — 512 B", transferProgressLabel(TransferProgress("a.bin", 512, 0)))
  }

  @Test
  fun homeAndWorkspaceTreesAreSeparateStates() {
    val trees = ExplorerTrees(Folders(workspace))
    val workspaceTree = trees["/work", FilesRootKind.Workspace]
    val homeTree = trees["/work", FilesRootKind.Home]
    assertTrue(workspaceTree !== homeTree)
    assertTrue(homeTree === trees["/other", FilesRootKind.Home])
    assertEquals(FilesRootKind.Home, homeTree.kind)
  }

  @Test
  fun aHomeTreeSavesAndRestoresWithItsRootKind() {
    val saver = ExplorerTrees.saver(Folders(workspace))
    val saved = arrayListOf(
      arrayListOf<Any?>("/work", "Home", arrayListOf("src"), "src/app.ts", 12),
    )

    val trees = saver.restore(saved)!!

    assertEquals(FilesRootKind.Home, trees["/work", FilesRootKind.Home].kind)
    assertEquals(setOf("src"), trees["/work", FilesRootKind.Home].expanded)
    assertEquals(saved.toSet(), with(saver) { SaverScope { true }.save(trees) }!!.toSet())
  }

  @Test
  fun anExpandedFolderNowAFileCollapses() {
    val folders = Folders(workspace - "docs" + (ROOT_FOLDER to listOf(folder("src"), file("docs"))))
    val state = restored(folders, setOf("docs"), anchor = null)

    reopen(state)

    assertEquals(emptySet<String>(), state.expanded)
  }

  @Test
  fun filesAddedAboveTheTopRowKeepItAtTheTop() {
    val added = listOf(folder("assets"), folder("build")) + workspace.getValue(ROOT_FOLDER)
    val state = restored(Folders(workspace + (ROOT_FOLDER to added)), setOf("docs"), ScrollAnchor("docs/guide.md", 4))

    val rows = reopen(state)

    assertEquals(ListPosition(rows.indexOf("docs/guide.md"), 4), state.position())
  }

  @Test
  fun aTopRowNowHiddenFallsBackToItsFolder() {
    val state = restored(Folders(workspace), setOf("src"), ScrollAnchor("src/.cache", 7))

    val rows = reopen(state, showHidden = false)

    assertEquals(ListPosition(rows.indexOf("src"), 0), state.position())
  }

  @Test
  fun aTopRowWithNoFolderLeftGoesToTheTop() {
    val state = restored(Folders(workspace), setOf("old", "old/deep"), ScrollAnchor("old/deep/notes.md", 30))

    reopen(state)

    assertEquals(emptySet<String>(), state.expanded)
    assertEquals(ListPosition(0, 0), state.position())
  }

  @Test
  fun aWorkspaceFolderGoneDropsTheRestoredTreeForItsFailure() {
    val state = restored(Folders(emptyMap()), setOf("src"), ScrollAnchor("src/app.ts", 3))

    runBlocking { state.refresh() }

    assertEquals("This file or folder no longer exists.", state.failure)
    assertEquals(emptySet<String>(), state.expanded)
    assertFalse(state.restoringScroll)
  }

  /** [workspace] on a remote host whose connection is up while [connected]; down, every listing fails as the host's. */
  private inner class RemoteFolders : WorkspaceFolders {
    var connected = false

    override suspend fun list(root: String, kind: FilesRootKind, path: String): List<FileEntry> {
      if (!connected) throw FileError(HostText("devbox isn't connected."), "remote_not_connected")
      return workspace.getValue(path)
    }

    override suspend fun createFolder(root: String, kind: FilesRootKind, parent: String, name: String) = error("unused")

    override suspend fun createFile(root: String, kind: FilesRootKind, parent: String, name: String) = error("unused")

    override suspend fun rename(root: String, kind: FilesRootKind, path: String, name: String) = error("unused")

    override suspend fun trash(root: String, kind: FilesRootKind, paths: List<String>) = error("unused")

    override suspend fun trashList(root: String, kind: FilesRootKind) = error("unused")

    override suspend fun restore(root: String, kind: FilesRootKind, ids: List<String>) = error("unused")

    override suspend fun purge(root: String, kind: FilesRootKind, ids: List<String>, all: Boolean): List<BatchResult> =
      error("unused")

    override suspend fun transfer(
      root: String,
      kind: FilesRootKind,
      paths: List<String>,
      dest: String,
      copy: Boolean,
    ) = error("unused")

    override suspend fun readChunk(root: String, kind: FilesRootKind, path: String, offset: Long) = error("unused")

    override suspend fun uploadChunk(root: String, kind: FilesRootKind, part: UploadPart) = error("unused")
  }

  @Test
  fun aLostConnectionKeepsItsCodeUntilTheFolderListsAgain() {
    val remote = RemoteFolders()
    val state = FileExplorerState("/work", remote)

    runBlocking { state.refresh() }
    assertEquals("devbox isn't connected.", state.failure)
    assertEquals("remote_not_connected", state.failureCode)

    remote.connected = true
    runBlocking { state.refresh() }
    assertNull(state.failure)
    assertNull(state.failureCode)
  }

  /** [workspace] where listing [remotePath] fails with a remote code while the rest lists fine. */
  private inner class PartialRemoteFolders(val remotePath: String) : WorkspaceFolders {
    override suspend fun list(root: String, kind: FilesRootKind, path: String): List<FileEntry> {
      if (path == remotePath) throw FileError(HostText("devbox isn't connected."), "remote_not_connected")
      return workspace.getValue(path)
    }

    override suspend fun createFolder(root: String, kind: FilesRootKind, parent: String, name: String) = error("unused")

    override suspend fun createFile(root: String, kind: FilesRootKind, parent: String, name: String) = error("unused")

    override suspend fun rename(root: String, kind: FilesRootKind, path: String, name: String) = error("unused")

    override suspend fun trash(root: String, kind: FilesRootKind, paths: List<String>) = error("unused")

    override suspend fun trashList(root: String, kind: FilesRootKind) = error("unused")

    override suspend fun restore(root: String, kind: FilesRootKind, ids: List<String>) = error("unused")

    override suspend fun purge(root: String, kind: FilesRootKind, ids: List<String>, all: Boolean): List<BatchResult> =
      error("unused")

    override suspend fun transfer(
      root: String,
      kind: FilesRootKind,
      paths: List<String>,
      dest: String,
      copy: Boolean,
    ) = error("unused")

    override suspend fun readChunk(root: String, kind: FilesRootKind, path: String, offset: Long) = error("unused")

    override suspend fun uploadChunk(root: String, kind: FilesRootKind, part: UploadPart) = error("unused")
  }

  @Test
  fun anExpandedFolderFailingWithAConnectionLossCodeLosesTheTree() {
    val state = FileExplorerState("/work", PartialRemoteFolders("src"), initiallyExpanded = setOf("src"))

    runBlocking { state.refresh() }

    assertEquals("devbox isn't connected.", state.failure)
    assertEquals("remote_not_connected", state.failureCode)
    assertEquals(emptyMap<String, List<FileEntry>>(), state.directories)
    assertEquals(setOf("src"), state.expanded)
  }

  @Test
  fun aConnectionLostWhileExpandingShowsInPlaceOfTheTreeAndKeepsTheFolderOpen() {
    val remote = RemoteFolders().apply { connected = true }
    val state = FileExplorerState("/work", remote)
    runBlocking { state.refresh() }

    remote.connected = false
    val reported = runBlocking { state.toggle(folder("src")) }

    assertNull(reported)
    assertEquals("remote_not_connected", state.failureCode)
    assertEquals(emptyMap<String, List<FileEntry>>(), state.directories)
    assertEquals(setOf("src"), state.expanded)

    remote.connected = true
    runBlocking { state.refresh() }
    assertNull(state.failureCode)
    assertEquals(setOf(ROOT_FOLDER, "src"), state.directories.keys)
  }

  @Test
  fun eachWorkspacesTreeSavesAndRestoresItsExpandedFoldersAndTopRow() {
    val saver = ExplorerTrees.saver(Folders(workspace))
    val saved = arrayListOf(
      arrayListOf<Any?>("/work", arrayListOf("src"), "src/app.ts", 12),
      arrayListOf<Any?>("/other", arrayListOf<String>(), null, null),
    )

    val trees = saver.restore(saved)!!

    assertEquals(setOf("src"), trees["/work"].expanded)
    assertEquals(ScrollAnchor("src/app.ts", 12), trees["/work"].scrollAnchor())
    assertEquals(emptySet<String>(), trees["/other"].expanded)
    assertNull(trees["/other"].scrollAnchor())
    assertEquals(saved.toSet(), with(saver) { SaverScope { true }.save(trees) }!!.toSet())
  }

  @Test
  fun collapsingAllAlsoClosesFoldersInsideACollapsedOneSoTheyDontReopenWithIt() {
    val state = restored(Folders(workspace), setOf("src", "src/main", "docs"), anchor = null)
    reopen(state)
    val src = workspace.getValue(ROOT_FOLDER).first { it.path == "src" }
    runBlocking { state.toggle(src) }

    state.collapseAll(showHidden = true, ExplorerSort.Default)
    runBlocking { state.toggle(src) }

    assertEquals(setOf("src"), state.expanded)
    assertEquals(
      listOf("src", "src/main", "src/.cache", "src/app.ts", "docs", ".env", "README.md"),
      explorerRows(state.directories, state.expanded, showHidden = true, ExplorerSort.Default).map { it.entry.path },
    )
  }

  @Test
  fun onlyAnOpenFolderTheTreeShowsCountsAsExpanded() {
    val directories = workspace + (ROOT_FOLDER to workspace.getValue(ROOT_FOLDER) + folder(".git"))
    fun shows(expanded: Set<String>, showHidden: Boolean) =
      showsExpandedFolder(explorerRows(directories, expanded, showHidden, ExplorerSort.Default), expanded)

    assertTrue(shows(setOf("src"), showHidden = true))
    assertFalse(shows(setOf("src/main"), showHidden = true))
    assertFalse(shows(setOf(".git"), showHidden = false))
    assertTrue(shows(setOf(".git"), showHidden = true))
    assertFalse(shows(emptySet(), showHidden = true))
  }

  @Test
  fun checkingTogglesAndTrashReportsBatchFailuresPerEntry() {
    val folders = Folders(workspace)
    val state = FileExplorerState("/work", folders)
    runBlocking { state.refresh() }
    state.toggleChecked("README.md")
    state.toggleChecked("docs")
    state.toggleChecked("docs")
    assertEquals(setOf("README.md"), state.checked)
    folders.batchFailure = "README.md"
    val reported = runBlocking { state.trash(listOf("README.md", "docs")) }
    assertEquals(listOf("README.md", "docs"), folders.trashed)
    assertEquals("README.md: nope", reported)
  }

  @Test
  fun cutPasteClearsClipboardOnlyWhenEveryEntryMoved() {
    val folders = Folders(workspace)
    val state = FileExplorerState("/work", folders)
    runBlocking { state.refresh() }
    state.clipboard = Clipboard(listOf("README.md"), copy = false)
    folders.batchFailure = "README.md"
    assertEquals("README.md: nope", runBlocking { state.paste("docs") })
    assertEquals(Triple(listOf("README.md"), "docs", false), folders.transferred)
    assertTrue(state.clipboard != null)
    folders.batchFailure = null
    assertNull(runBlocking { state.paste("docs") })
    assertNull(state.clipboard)
  }

  @Test
  fun pasteRelistsSourceAndDestination() {
    val folders = Folders(workspace)
    val state = FileExplorerState("/work", folders, initiallyExpanded = setOf("docs"))
    runBlocking { state.refresh() }
    folders.onTransfer = {
      folders.folders = workspace + mapOf(
        ROOT_FOLDER to workspace.getValue(ROOT_FOLDER).filter { it.path != "README.md" },
        "docs" to workspace.getValue("docs") + file("docs/README.md"),
      )
    }
    state.clipboard = Clipboard(listOf("README.md"), copy = false)

    assertNull(runBlocking { state.paste("docs") })

    assertTrue(state.directories.getValue(ROOT_FOLDER).none { it.path == "README.md" })
    assertTrue(state.directories.getValue("docs").any { it.path == "docs/README.md" })
    assertNull(state.clipboard)
  }

  @Test
  fun aRefreshAskedForMidListingRunsAsOneMorePass() {
    val folders = Folders(workspace)
    val state = FileExplorerState("/work", folders)
    val gate = CompletableDeferred<Unit>()
    folders.listGate = gate
    runBlocking {
      withTimeout(10_000) {
        val first = launch { state.refresh() }
        while (folders.listCalls == 0) yield()
        // The paste lands while the first pass still holds pre-paste listings.
        folders.folders = workspace + (ROOT_FOLDER to workspace.getValue(ROOT_FOLDER).filter { it.path != "README.md" })
        state.refresh()
        gate.complete(Unit)
        first.join()
      }
    }
    assertTrue(state.directories.getValue(ROOT_FOLDER).none { it.path == "README.md" })
  }

  @Test
  fun downloadStreamsEveryChunkInOrder() {
    val folders = Folders(workspace)
    folders.chunkSource = "abcdefghij".toByteArray()
    val state = FileExplorerState("/work", folders)
    val written = mutableListOf<Byte>()
    val progress = mutableListOf<Long>()
    val failed = runBlocking {
      state.download(file("README.md"), { written += it.toList() }) { done, _ -> progress += done }
    }
    assertNull(failed)
    assertEquals("abcdefghij", String(written.toByteArray()))
    assertEquals(listOf(4L, 8L, 10L), progress)
  }

  @Test
  fun uploadSendsChunksThenFinalAndRefusesOversizeBeforeMoving() {
    val folders = Folders(workspace)
    val state = FileExplorerState("/work", folders)
    val chunks = ArrayDeque(listOf("abc".toByteArray(), "de".toByteArray()))
    val failed = runBlocking { state.upload("docs", "up.txt", 5, read = { chunks.removeFirstOrNull() }) }
    assertNull(failed)
    assertEquals("abcde", folders.uploaded.fold("") { acc, bytes -> acc + String(bytes) })
    assertEquals(listOf(false, true), folders.uploadFinals)

    val oversize = runBlocking {
      state.upload("docs", "huge.bin", 33L * 1024 * 1024, read = { "x".toByteArray() })
    }
    assertTrue(oversize!!.contains("32 MiB"))
  }

  @Test
  fun aFailedUploadAbortsTheEngineTemp() {
    val folders = Folders(workspace)
    folders.uploadFailure = FileError(HostText("nope"), "files_name_taken")
    val state = FileExplorerState("/work", folders)
    val failed = runBlocking { state.upload("docs", "up.txt", 3, read = { "abc".toByteArray() }) }
    assertEquals("nope", failed)
    assertTrue(folders.uploadAborted)
  }

  @Test
  fun aCancelledUploadStillAbortsTheEngineTemp() {
    val folders = Folders(workspace)
    folders.uploadGate = CompletableDeferred()
    val state = FileExplorerState("/work", folders)
    runBlocking {
      val uploading = launch { state.upload("docs", "up.txt", 3, read = { "abc".toByteArray() }) }
      yield()
      uploading.cancelAndJoin()
    }
    assertTrue(folders.uploadAborted)
  }

  @Test
  fun uploadEndsWhenReadAnswersEofWithAnEmptyChunk() {
    // The device hang: InputStream.readNBytes answers EOF with an empty array,
    // never null, so a lookahead waiting for null sent empty non-final chunks
    // at 100% forever and the file never landed. Empty must read as the end.
    val folders = Folders(workspace)
    val state = FileExplorerState("/work", folders)
    val chunks = ArrayDeque(listOf("abc".toByteArray(), "de".toByteArray()))
    val failed = runBlocking {
      state.upload("docs", "up.txt", 5, read = { chunks.removeFirstOrNull() ?: ByteArray(0) })
    }
    assertNull(failed)
    assertEquals("abcde", folders.uploaded.fold("") { acc, bytes -> acc + String(bytes) })
    assertEquals(listOf(false, true), folders.uploadFinals)

    // An empty source is one empty final chunk, not an endless wait either.
    val empty = Folders(workspace)
    val emptyFailed = runBlocking {
      FileExplorerState("/work", empty).upload("docs", "empty.txt", 0, read = { ByteArray(0) })
    }
    assertNull(emptyFailed)
    assertEquals(listOf(true), empty.uploadFinals)
    assertEquals(0, empty.uploaded.single().size)
  }

  @Test
  fun cancellingWhileTheFinalChunkWaitsStillAbortsTheEngineTemp() {
    val folders = Folders(workspace)
    folders.uploadFinalGate = CompletableDeferred()
    val state = FileExplorerState("/work", folders)
    val chunks = ArrayDeque(listOf("abc".toByteArray(), "de".toByteArray()))
    runBlocking {
      val uploading = launch {
        state.upload("docs", "up.txt", 5, read = { chunks.removeFirstOrNull() ?: ByteArray(0) })
      }
      // Deterministic: cancel exactly when the final chunk is waiting.
      folders.uploadFinalReached.await()
      uploading.cancelAndJoin()
    }
    assertTrue(folders.uploadAborted)
    assertEquals(listOf(false), folders.uploadFinals)
  }

  @Test
  fun uploadChunkReaderFillsShortReadsAndEndsWithNull() {
    // readNBytes is API 33+ and minSdk is 29: the fill loop must behave the
    // same on a stream that returns one byte at a time.
    val trickle = object : InputStream() {
      private val bytes = "abcde".toByteArray()
      private var at = 0
      override fun read(): Int = if (at < bytes.size) bytes[at++].toInt() else -1
      override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
        if (at >= bytes.size) return -1
        buffer[offset] = bytes[at++]
        return 1
      }
    }
    assertEquals("abc", String(readUploadChunk(trickle, 3)!!))
    assertEquals("de", String(readUploadChunk(trickle, 3)!!))
    assertNull(readUploadChunk(trickle, 3))
    assertNull(readUploadChunk(ByteArrayInputStream(ByteArray(0))))
  }

  @Test
  fun uploadNamesAreSanitizedBeforeTheyLand() {
    assertEquals("a_b_c.txt", sanitizeUploadName("a/b\\c.txt"))
    assertEquals("upload", sanitizeUploadName(".."))
    assertEquals("upload", sanitizeUploadName("  "))
    assertEquals("spaced name.txt", sanitizeUploadName(" spaced name.txt "))
  }

  @Test
  fun anUnknownSizeUploadStopsAtTheCapClientSide() {
    val folders = Folders(workspace)
    val state = FileExplorerState("/work", folders)
    val chunk = ByteArray(512 * 1024)
    val failed = runBlocking { state.upload("docs", "huge.bin", 0, read = { chunk }) }
    assertTrue(failed!!.contains("32 MiB"))
    assertTrue(folders.uploadAborted)
    assertTrue(folders.uploadFinals.none { it })
  }

  @Test
  fun aNewTransferShowsItsFirstProgressEvenInsideTheLastOnesThrottleWindow() {
    val transfer = runBlocking { FileTransfer(FileExplorerState("/work", Folders(workspace)), this) {} }
    var now = 1_000L
    transfer.progressClock = { now }
    transfer.showProgress("a.bin", 50, 100)
    assertEquals(50L, transfer.progress?.done)
    now += 10
    transfer.showProgress("a.bin", 60, 100)
    assertEquals(50L, transfer.progress?.done)
    transfer.clearProgress()
    assertNull(transfer.progress)
    // Still inside the old window: without the reset this first update of
    // the next transfer would be throttled away.
    now += 10
    transfer.showProgress("b.bin", 10, 100)
    assertEquals("b.bin", transfer.progress?.name)
    assertEquals(10L, transfer.progress?.done)
  }

  @Test
  fun aDiscardedShareCopyLeavesNothingBehind() {
    val cache = createTempDirectory().toFile()
    try {
      val file = shareCacheFile(cache, "parsial.txt")
      file.writeText("half")
      discardShareCache(file)
      assertFalse(file.exists())
      assertFalse(file.parentFile.exists())
    } finally {
      cache.deleteRecursively()
    }
  }

  @Test
  fun eachShareGetsItsOwnCacheFileAndOldSharesAreSwept() {
    val cache = createTempDirectory().toFile()
    try {
      val now = 1_000_000_000_000L
      val first = shareCacheFile(cache, "catatan.txt", now)
      first.writeText("a")
      val second = shareCacheFile(cache, "catatan.txt", now + 1)
      assertTrue(first.path != second.path)
      assertEquals("a", first.readText())
      val stale = shareCacheFile(cache, "lama.txt", now - 25L * 60 * 60 * 1000)
      stale.writeText("old")
      stale.parentFile.setLastModified(now - 25L * 60 * 60 * 1000)
      shareCacheFile(cache, "baru.txt", now + 2)
      assertFalse(stale.exists())
      assertTrue(first.exists())
    } finally {
      cache.deleteRecursively()
    }
  }

  @Test
  fun sharedTreeIsItsOwnTreeAndSavesWithItsKind() {
    val folders = Folders(workspace)
    val trees = ExplorerTrees(folders)
    val shared = trees["/work", FilesRootKind.Shared]
    assertTrue(shared === trees["/elsewhere", FilesRootKind.Shared])
    assertTrue(shared !== trees["/work", FilesRootKind.Home])
    val saver = ExplorerTrees.saver(folders)
    val saved = with(saver) { SaverScope { true }.save(trees) }!!
    val restored = saver.restore(saved)!!
    assertEquals(FilesRootKind.Shared, restored["/work", FilesRootKind.Shared].kind)
  }

  @Test
  fun searchRunsInTheActiveRootAndMode() {
    val folders = Folders(workspace)
    folders.searchHits = listOf(SearchHit("app.ts", "src/app.ts", isDirectory = false))
    folders.searchTruncated = true
    val state = FileExplorerState("/work", folders, FilesRootKind.Home)
    state.searchQuery = " app "
    state.searchMode = SearchMode.Content

    assertNull(runBlocking { state.runSearch() })

    assertEquals(Triple(FilesRootKind.Home, "app", SearchMode.Content), folders.searched)
    assertEquals(listOf("src/app.ts"), state.searchHits.map { it.path })
    assertTrue(state.searchTruncated)
    assertFalse(state.searching)
  }

  @Test
  fun aStaleSearchAnswerNeverLandsOverANewerQuery() {
    val folders = Folders(workspace)
    val gate = CompletableDeferred<Unit>()
    folders.searchGate = gate
    folders.searchHits = listOf(SearchHit("old.txt", "old.txt", isDirectory = false))
    val state = FileExplorerState("/work", folders)
    state.searchQuery = "old"
    runBlocking {
      withTimeout(10_000) {
        val first = launch { state.runSearch() }
        while (folders.searched == null) yield()
        // The query moved on while the first search was still walking.
        folders.searchGate = null
        folders.searchHits = listOf(SearchHit("new.txt", "new.txt", isDirectory = false))
        state.searchQuery = "new"
        state.runSearch()
        gate.complete(Unit)
        first.join()
      }
    }
    assertEquals(listOf("new.txt"), state.searchHits.map { it.path })
  }

  @Test
  fun queriesTypedDuringASearchCoalesceIntoOnePendingRun() {
    val folders = Folders(workspace)
    val gate = CompletableDeferred<Unit>()
    folders.searchGate = gate
    val state = FileExplorerState("/work", folders)
    state.searchQuery = "one"
    runBlocking {
      withTimeout(10_000) {
        val first = launch { state.runSearch() }
        while (folders.searched == null) yield()
        // Three more queries while the first walk is in flight: none of
        // them queues another engine search; only the latest runs after.
        for (query in listOf("two", "three", "four")) {
          state.searchQuery = query
          state.runSearch()
        }
        assertEquals(1, folders.searchCalls)
        folders.searchGate = null
        folders.searchHits = listOf(SearchHit("four.txt", "four.txt", isDirectory = false))
        gate.complete(Unit)
        first.join()
      }
    }
    assertEquals(2, folders.searchCalls)
    assertEquals("four", folders.searched?.second)
    assertEquals(listOf("four.txt"), state.searchHits.map { it.path })
    assertFalse(state.searching)
  }

  @Test
  fun expandingToASearchFolderOpensEveryFolderDownToIt() {
    val state = FileExplorerState("/work", Folders(workspace))
    runBlocking { state.refresh() }

    runBlocking { state.expandTo("src/main") }

    assertEquals(setOf("src", "src/main"), state.expanded)
    assertTrue(state.directories.containsKey("src/main"))
  }

  @Test
  fun aPollRefreshShowsAnAgentWrittenFileAndKeepsState() {
    val folders = Folders(workspace)
    val state = FileExplorerState("/work", folders, initiallyExpanded = setOf("src"))
    runBlocking { state.refresh() }
    state.toggleChecked("src/app.ts")
    state.clipboard = Clipboard(listOf("README.md"), copy = true)
    // The agent writes into the expanded folder while the panel is open.
    folders.folders = workspace + ("src" to workspace.getValue("src") + file("src/agent.txt"))

    runBlocking { state.refresh() }

    assertTrue(state.directories.getValue("src").any { it.path == "src/agent.txt" })
    assertEquals(setOf("src"), state.expanded)
    assertEquals(setOf("src/app.ts"), state.checked)
    assertEquals(listOf("README.md"), state.clipboard?.paths)
  }
}
