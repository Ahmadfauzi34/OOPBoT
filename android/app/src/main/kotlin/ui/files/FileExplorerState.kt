package app.oopbot.ui.files

import android.content.Context
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import app.oopbot.core.model.ExplorerSort
import app.oopbot.data.ExplorerCache
import app.oopbot.data.FileTreeSnapshot
import app.oopbot.host.BatchResult
import app.oopbot.host.FileEntry
import app.oopbot.host.FileError
import app.oopbot.host.FilesRootKind
import app.oopbot.host.GitCommit
import app.oopbot.host.HostRejected
import app.oopbot.host.SearchHit
import app.oopbot.host.SearchMode
import app.oopbot.host.WorkspaceFolders
import app.oopbot.ui.components.SnackbarStackState
import app.oopbot.ui.git.ChangesPane
import app.oopbot.ui.git.GitWorkspace
import app.oopbot.ui.settings.copyToClipboard
import app.oopbot.ui.sidebar.FolderNames
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Where a tree's listing snapshot persists: the [cache] it is saved to, on [scope]. */
internal class TreePersistence(val cache: ExplorerCache, val scope: CoroutineScope)

/** The file the explorer highlights: its [path] in the tree of root [kind]. */
internal class ExplorerSelection(val path: String?, val kind: FilesRootKind = FilesRootKind.Workspace)

/** Creating a folder or file in an entry's folder, from its context menu. */
internal class CreateHereActions(val onNewFolderHere: (FileEntry) -> Unit, val onNewFileHere: (FileEntry) -> Unit)

/** What an entry's context menu asks for, and the full path its properties and copy-path show. */
internal class EntryActions(
  val createHere: CreateHereActions,
  val onRename: (entry: FileEntry, name: String) -> Unit,
  val onCopyPath: (FileEntry) -> Unit,
  val fullPath: (FileEntry) -> String,
  val batch: BatchActions = BatchActions(),
  val transfer: TransferActions = TransferActions(),
)

/** Leaving/entering Android: share, open with, or download a file; upload into a folder. */
internal class TransferActions(
  val onShare: (FileEntry) -> Unit = {},
  val onOpenWith: (FileEntry) -> Unit = {},
  val onDownload: (FileEntry) -> Unit = {},
  val onUploadHere: (FileEntry) -> Unit = {},
)

/** The batch actions on one entry: select it, cut/copy it, trash it, paste into it. */
internal class BatchActions(
  val onSelect: (FileEntry) -> Unit = {},
  val onCut: (FileEntry) -> Unit = {},
  val onCopy: (FileEntry) -> Unit = {},
  val onTrash: (FileEntry) -> Unit = {},
  val onPasteHere: (FileEntry) -> Unit = {},
  val canPaste: Boolean = false,
)

/** Creating an entry by name in a parent folder, from the name field the tree shows there. */
internal class CreateActions(
  val onCreateFolder: (parent: String, name: String) -> Unit,
  val onCreateFile: (parent: String, name: String) -> Unit,
)

/** What the tree's rows ask for: open or expand an entry, its context menu, create an entry, retry. */
internal class ExplorerTreeActions(
  val onToggle: (FileEntry) -> Unit,
  val onOpenFile: (path: String) -> Unit,
  val entry: EntryActions,
  val create: CreateActions,
  val onRetry: () -> Unit,
)

/** The tree's actions over [state], reporting failures through [report] on [scope]. */
internal fun treeActions(
  state: FileExplorerState,
  scope: CoroutineScope,
  report: (String?) -> Unit,
  onOpenFile: (path: String) -> Unit,
  context: Context,
  names: FolderNames,
  transfer: TransferActions = TransferActions(),
): ExplorerTreeActions {
  fun createHere(entry: FileEntry, folder: Boolean) {
    if (entry.isDirectory && entry.path !in state.expanded) {
      scope.launch { report(state.toggle(entry)) }
    }
    if (folder) state.creatingFolderIn = newFolderParent(entry) else state.creatingFileIn = newFolderParent(entry)
  }
  return ExplorerTreeActions(
    onToggle = { folder -> scope.launch { report(state.toggle(folder)) } },
    onOpenFile = onOpenFile,
    entry = EntryActions(
      createHere = CreateHereActions(
        onNewFolderHere = { entry -> createHere(entry, folder = true) },
        onNewFileHere = { entry -> createHere(entry, folder = false) },
      ),
      onRename = { entry, name -> scope.launch { report(state.rename(entry, name)) } },
      onCopyPath = { entry -> copyToClipboard(context, entry.name, fullPath(state, names, entry)) },
      fullPath = { entry -> fullPath(state, names, entry) },
      batch = BatchActions(
        onSelect = { entry -> state.toggleChecked(entry.path) },
        onCut = { entry -> state.clipboard = Clipboard(listOf(entry.path), copy = false) },
        onCopy = { entry -> state.clipboard = Clipboard(listOf(entry.path), copy = true) },
        onTrash = { entry -> scope.launch { report(state.trash(listOf(entry.path))) } },
        onPasteHere = { entry -> scope.launch { report(state.paste(newFolderParent(entry))) } },
        canPaste = state.clipboard != null,
      ),
      transfer = transfer,
    ),
    create = CreateActions(
      onCreateFolder = { parent, name -> scope.launch { report(state.createFolder(parent, name)) } },
      onCreateFile = { parent, name -> scope.launch { report(state.createFile(parent, name)) } },
    ),
    onRetry = { scope.launch { state.refresh() } },
  )
}

/** A batch's failures as one message, or null when every entry succeeded. */
private fun failuresOf(results: List<BatchResult>): String? = results.filter { !it.ok }
  .takeIf { it.isNotEmpty() }
  ?.joinToString("\n") { "${it.path}: ${it.error.orEmpty()}" }

/** Entries cut or copied in one root, waiting to paste into a folder of that same root. */
internal data class Clipboard(val paths: List<String>, val copy: Boolean)

/** The workspace's top folder, as the `files` host spells it. */
internal const val ROOT_FOLDER = "."

/** How often the open Files panel re-lists its expanded folders (tahap 5 segar otomatis). */
internal const val POLL_MILLIS = 5_000L

/** The lazy-list key of the new folder's name field, which can't clash with a path. */
internal const val NEW_FOLDER_KEY = "/new-folder"

/** One row of the explorer's tree: an entry at its [depth], or the name field of a folder being created. */
internal sealed interface ExplorerRow {
  data class Entry(val entry: FileEntry, val depth: Int) : ExplorerRow

  /** The name field of an entry being created in [parent] ([ROOT_FOLDER] at the top), indented to [depth]. */
  data class NewEntry(val parent: String, val depth: Int, val isDirectory: Boolean) : ExplorerRow
}

/** Where a new folder goes for [entry]: inside it when it's a folder, else beside it in its parent folder. */
internal fun newFolderParent(entry: FileEntry): String =
  if (entry.isDirectory) entry.path else entry.path.substringBeforeLast('/', ROOT_FOLDER)

/**
 * The visible tree, depth first as Paseo's `flattenExplorerTree` builds it: each listed folder's entries in [sort]'s
 * order, an expanded folder's entries right under it. Dot entries show only with [showHidden].
 */
internal fun explorerRows(
  directories: Map<String, List<FileEntry>>,
  expanded: Set<String>,
  showHidden: Boolean,
  sort: ExplorerSort,
): List<ExplorerRow.Entry> {
  val rows = mutableListOf<ExplorerRow.Entry>()
  fun addFolder(path: String, depth: Int) {
    for (entry in sortEntries(directories[path].orEmpty(), sort)) {
      if (!showHidden && entry.name.startsWith('.')) continue
      rows += ExplorerRow.Entry(entry, depth)
      if (entry.isDirectory && entry.path in expanded) addFolder(entry.path, depth + 1)
    }
  }
  addFolder(ROOT_FOLDER, 0)
  return rows
}

/**
 * Whether [rows] show an open folder. A folder in [expanded] needn't be: one inside a collapsed folder stays expanded
 * to open again with it, and a hidden dot folder isn't shown at all.
 */
internal fun showsExpandedFolder(rows: List<ExplorerRow.Entry>, expanded: Set<String>): Boolean =
  rows.any { it.entry.isDirectory && it.entry.path in expanded }

/** The row at the top of the explorer's list, by path, and how far it is scrolled past. */
internal data class ScrollAnchor(val path: String, val offset: Int)

/** A place in the explorer's list: a row's index and how far it is scrolled past. */
internal data class ListPosition(val index: Int, val offset: Int)

/**
 * Where [anchor] is in [rows], which may differ from the rows it was taken from since the files may have changed: its
 * own row, or when that's gone (deleted, renamed, or a dot entry now hidden) the row of its nearest folder still shown,
 * from that row's top; the top of the tree when none of them is.
 */
internal fun listPosition(rows: List<ExplorerRow.Entry>, anchor: ScrollAnchor): ListPosition {
  val indexes = rows.withIndex().associate { (index, row) -> row.entry.path to index }
  indexes[anchor.path]?.let { return ListPosition(it, anchor.offset) }
  var folder = anchor.path.substringBeforeLast('/', missingDelimiterValue = "")
  while (folder.isNotEmpty()) {
    indexes[folder]?.let { return ListPosition(it, 0) }
    folder = folder.substringBeforeLast('/', missingDelimiterValue = "")
  }
  return ListPosition(0, 0)
}

/**
 * The tree of every workspace the explorer has shown, by workspace folder. Saved with the activity's state, each keeps
 * its expanded folders and scroll position when the activity is recreated (a foldable folding or unfolding) or the
 * main screen leaves for another page, but not its listings, which are listed again as the explorer opens.
 */
internal class ExplorerTrees(private val files: WorkspaceFolders, private val persistence: TreePersistence? = null) {
  private val trees = HashMap<String, FileExplorerState>()

  operator fun get(root: String, kind: FilesRootKind = FilesRootKind.Workspace): FileExplorerState =
    trees.getOrPut(treeKey(root, kind)) { FileExplorerState(root, files, kind, persistence = persistence) }

  companion object {
    /** A tree's identity: home and shared are one tree each whatever workspace shows them, a workspace tree is its folder's. */
    private fun treeKey(root: String, kind: FilesRootKind): String = when (kind) {
      FilesRootKind.Home -> "\u0000home"
      FilesRootKind.Shared -> "\u0000shared"
      FilesRootKind.Workspace -> root
    }

    /**
     * Each workspace tree as `[root, expanded folders, top row's path or null, its offset or null]`, the shape saved
     * before roots existed; a home tree inserts its root kind after the root, which is how [restore] tells them apart.
     */
    fun saver(files: WorkspaceFolders) = Saver<ExplorerTrees, ArrayList<ArrayList<Any?>>>(
      save = { explorer ->
        explorer.trees.values.mapTo(ArrayList()) { tree ->
          val anchor = tree.scrollAnchor()
          if (tree.kind != FilesRootKind.Workspace) {
            arrayListOf(tree.root, tree.kind.name, ArrayList(tree.expanded), anchor?.path, anchor?.offset)
          } else {
            arrayListOf(tree.root, ArrayList(tree.expanded), anchor?.path, anchor?.offset)
          }
        }
      },
      restore = { saved ->
        ExplorerTrees(files).apply {
          for (tree in saved) {
            val root = tree[0] as String
            val kind = (tree[1] as? String)
              ?.let { name -> FilesRootKind.entries.firstOrNull { it.name == name } }
              ?: FilesRootKind.Workspace
            val at = if (tree[1] is String) 2 else 1
            trees[treeKey(root, kind)] = FileExplorerState(
              root = root,
              files = files,
              kind = kind,
              initiallyExpanded = (tree[at] as List<*>).mapTo(HashSet()) { it as String },
              savedAnchor = (tree[at + 1] as String?)?.let { ScrollAnchor(it, tree[at + 2] as Int) },
            )
          }
        }
      },
    )
  }
}

/**
 * One workspace's file tree: the folders listed so far, which are expanded, which are loading, why the top folder
 * couldn't be listed, and the list's scroll position. Folder listings come from [files]; failures other than the top
 * folder's are returned for the caller to show. A tree restored from saved state starts with [initiallyExpanded] and
 * nothing listed, and waits to scroll back to [savedAnchor] until its folders are listed again. Main-thread confined.
 */
@Stable
internal class FileExplorerState(
  val root: String,
  internal val files: WorkspaceFolders,
  val kind: FilesRootKind = FilesRootKind.Workspace,
  initiallyExpanded: Set<String> = emptySet(),
  savedAnchor: ScrollAnchor? = null,
  private val persistence: TreePersistence? = null,
) {
  var directories by mutableStateOf(emptyMap<String, List<FileEntry>>())
    private set
  var expanded by mutableStateOf(initiallyExpanded)
  var loading by mutableStateOf(emptySet<String>())
    private set

  /** Why the top folder couldn't be listed; the explorer shows it in place of the tree. */
  var failure by mutableStateOf<String?>(null)
    private set

  /** [failure]'s code when it was the connection to a remote workspace's host, such as `remote_not_connected`. */
  var failureCode by mutableStateOf<String?>(null)
    private set
  var refreshing by mutableStateOf(false)
    private set

  /** A refresh asked for while one was already listing; it runs as one more pass instead of being dropped. */
  private var refreshPending = false
  private var lastSyncedAt = 0L

  /** The cache snapshot's key: home's and shared's own, so no root reads another's snapshot. */
  private val cacheKey: String
    get() = when (kind) {
      FilesRootKind.Home -> "\u0000home"
      FilesRootKind.Shared -> "\u0000shared"
      FilesRootKind.Workspace -> root
    }

  init {
    persistence?.let { it.scope.launch { hydrateFromCache(it.cache) } }
  }

  /** The folder a new folder's name field creates in, or null while none is being created. */
  var creatingFolderIn by mutableStateOf<String?>(null)

  /** The folder a new file's name field creates in, or null while none is being created. */
  var creatingFileIn by mutableStateOf<String?>(null)

  /** Paths checked in multi-select; non-empty means the selection bar shows. */
  var checked by mutableStateOf(emptySet<String>())
    private set

  /** Cut/copied entries of this root waiting for a paste, or null. */
  var clipboard by mutableStateOf<Clipboard?>(null)

  /** The search field's text; non-blank shows [searchHits] in place of the tree. */
  var searchQuery by mutableStateOf("")

  var searchMode by mutableStateOf(SearchMode.Name)

  var searchHits by mutableStateOf(emptyList<SearchHit>())
    private set

  /** The engine stopped the search walk at a bound; more may match than [searchHits] shows. */
  var searchTruncated by mutableStateOf(false)
    private set

  var searching by mutableStateOf(false)
    private set

  /** Bumped per search, so a slow answer for an old query/root never lands over a newer one. */
  private var searchGeneration = 0

  fun toggleChecked(path: String) {
    checked = if (path in checked) checked - path else checked + path
  }

  fun clearChecked() {
    checked = emptySet()
  }

  /** The tree's list, kept with it so each workspace keeps its own scroll position. */
  val list = LazyListState()

  private var pendingAnchor by mutableStateOf(savedAnchor)

  /**
   * A [refresh] has finished listing every expanded folder, so the rows [restoreScroll] gets are the whole tree.
   * Observable, so the caller hears of it even when the listing leaves its rows as they were (an empty workspace).
   */
  var relisted by mutableStateOf(false)
    private set

  /** Restored with a scroll position that [restoreScroll] hasn't applied yet; the list stays hidden until it has. */
  val restoringScroll: Boolean get() = pendingAnchor != null

  /**
   * Scrolls the list back to where it was saved, as near as [rows], the tree as listed again, allow. Waits for a
   * [refresh] to finish: one cancelled part way, as closing the explorer does, leaves rows missing that the saved
   * position may be in.
   */
  fun restoreScroll(rows: List<ExplorerRow.Entry>) {
    if (!relisted) return
    val anchor = pendingAnchor ?: return
    pendingAnchor = null
    val position = listPosition(rows, anchor)
    list.requestScrollToItem(position.index, position.offset)
  }

  /** The row at the top of the list, or null at the very top, which stays the top whatever is added above. */
  fun scrollAnchor(): ScrollAnchor? {
    pendingAnchor?.let { return it }
    val first = list.firstVisibleItemIndex
    val offset = list.firstVisibleItemScrollOffset
    if (first == 0 && offset == 0) return null
    val item = list.layoutInfo.visibleItemsInfo.firstOrNull { it.index >= first && it.key != NEW_FOLDER_KEY }
    val path = item?.key as? String ?: return null
    return ScrollAnchor(path, if (item.index == first) offset else 0)
  }

  /**
   * Lists the top folder and every expanded one again, together, since the engine may have changed any of them. An expanded
   * folder that can't be listed any more (deleted or renamed) collapses; when the top folder itself can't be, the
   * whole tree goes, so its failure shows instead of files that may no longer be there. Only a `remote_*` code loses
   * the tree — and the files host never emits one: its codes (`files_gone`, `files_no_access`, ...) name a folder
   * problem, so a folder failure collapses instead. A connection that is gone arrives without a code, so it shows as
   * a root failure, or collapses the folder, like any other codeless failure; [lose] is kept for a `remote_*` code
   * should one ever arrive.
   */
  suspend fun refresh(force: Boolean = true) {
    // A refresh asked for mid-listing — a paste landing while the panel's
    // opening refresh is still fetching pre-paste listings — must not be
    // dropped, or the tree keeps the old position until a manual refresh.
    // It coalesces into one more pass after the current one.
    if (refreshing) {
      refreshPending = true
      return
    }
    val fresh = lastSyncedAt > 0L && (System.currentTimeMillis() - lastSyncedAt) < AUTO_REFRESH_COOLDOWN_MS
    if (!force && directories.isNotEmpty() && fresh) return
    refreshing = true
    try {
      do {
        refreshPending = false
        refreshOnce()
      } while (refreshPending)
    } finally {
      refreshing = false
      refreshPending = false
    }
  }

  private suspend fun refreshOnce() {
    val paths = listOf(ROOT_FOLDER) + expanded
    loading += paths
    val listed = try {
      coroutineScope {
        val pending = paths.map { async { it to fetch(it, merge = false) } }
        // Merged as each listing lands, root first: a stalled folder must not
        // hold back the folders that already listed, and merging here (not
        // inside concurrent fetches) keeps two finishes from overwriting
        // each other's listing.
        pending.map { deferred ->
          val (path, result) = deferred.await()
          result.second?.let { directories += path to it }
          path to result
        }.toMap()
      }
    } finally {
      loading -= paths.toSet()
    }
    if (listed[ROOT_FOLDER]?.second != null) {
      failure = null
      failureCode = null
    }
    val failures = listed.mapValues { it.value.first }
    val lost = failures.values.firstOrNull { it != null && isConnectionLoss(it) }
    if (lost != null) {
      lose(lost)
      return
    }
    val rootFailure = failures[ROOT_FOLDER]
    if (rootFailure != null) {
      failure = rootFailure.message
      failureCode = null
      expanded = emptySet()
      directories = emptyMap()
      pendingAnchor = null
      return
    }
    for ((path, error) in failures) if (error != null) collapse(path)
    relisted = true
    lastSyncedAt = System.currentTimeMillis()
    persistSnapshot()
  }

  /** Expands [folder], listing it again behind what was listed before; returns why it couldn't be listed. */
  suspend fun toggle(folder: FileEntry): String? {
    if (folder.path in expanded) {
      expanded -= folder.path
      persistSnapshot()
      return null
    }
    expanded += folder.path
    val failed = fetch(folder.path).first
    if (failed == null) {
      persistSnapshot()
      return null
    }
    if (isConnectionLoss(failed)) {
      lose(failed)
      return null
    }
    collapse(folder.path)
    return failed.message
  }

  /**
   * Collapses every folder, including ones inside a collapsed folder, which would otherwise open again with it. The
   * row at the top of the list stays there when it's still shown, and otherwise its top-level folder takes its place;
   * [showHidden] and [sort] lay the rows out as the explorer shows them.
   */
  fun collapseAll(showHidden: Boolean, sort: ExplorerSort) {
    val anchor = scrollAnchor()
    expanded = emptySet()
    persistSnapshot()
    if (anchor == null) return
    val position = listPosition(explorerRows(directories, expanded, showHidden, sort), anchor)
    list.requestScrollToItem(position.index, position.offset)
  }

  /** Creates folder [name] in [parent]; returns why it couldn't. */
  suspend fun createFolder(parent: String, name: String): String? {
    creatingFolderIn = null
    if (parent != ROOT_FOLDER) expanded += parent
    val failed = attempt { files.createFolder(root, kind, parent, name) } ?: fetch(parent).first
    return settle(failed)
  }

  /** Creates empty file [name] in [parent]; returns why it couldn't. */
  suspend fun createFile(parent: String, name: String): String? {
    creatingFileIn = null
    if (parent != ROOT_FOLDER) expanded += parent
    val failed = attempt { files.createFile(root, kind, parent, name) } ?: fetch(parent).first
    return settle(failed)
  }

  /**
   * Renames [entry] to [name] in its folder; returns why it couldn't. A renamed folder keeps its expanded
   * state and listings under the new path, so the tree doesn't collapse under the user.
   */
  suspend fun rename(entry: FileEntry, name: String): String? {
    if (name == entry.name) return null
    val parent = entry.path.substringBeforeLast('/', ROOT_FOLDER)
    var renamed: String? = null
    val failed = attempt { renamed = files.rename(root, kind, entry.path, name) } ?: run {
      remapPaths(entry.path, renamed ?: return@run null)
      fetch(parent).first
    }
    return settle(failed)
  }

  /** Moves [paths] to trash; returns the failures as one message, or null when all moved. */
  suspend fun trash(paths: List<String>): String? {
    var results: List<BatchResult> = emptyList()
    val failed = attempt { results = files.trash(root, kind, paths) }
    if (failed == null) {
      checked -= paths.toSet()
      refresh()
    }
    return settle(failed) ?: failuresOf(results)
  }

  /** Pastes the [clipboard] into [dest]; a cut clipboard clears once every entry moved. */
  suspend fun paste(dest: String): String? {
    val clip = clipboard ?: return null
    var results: List<BatchResult> = emptyList()
    val failed = attempt { results = files.transfer(root, kind, clip.paths, dest, clip.copy) }
    if (failed == null) {
      if (!clip.copy && results.all { it.ok }) clipboard = null
      if (dest != ROOT_FOLDER) expanded += dest
      refresh()
    }
    return settle(failed) ?: failuresOf(results)
  }

  /**
   * Runs the search for the current [searchQuery]/[searchMode] in this root. An answer that arrives after
   * the query, mode, or root moved on is dropped, never shown. Returns why it couldn't run.
   */
  suspend fun runSearch(): String? {
    val query = searchQuery.trim()
    val mode = searchMode
    val generation = ++searchGeneration
    if (query.isEmpty()) {
      searchHits = emptyList()
      searchTruncated = false
      searching = false
      return null
    }
    searching = true
    var hits = emptyList<SearchHit>()
    var truncated = false
    val failed = attempt {
      val results = files.search(root, kind, query, mode)
      hits = results.hits
      truncated = results.truncated
    }
    if (generation != searchGeneration) return null
    searching = false
    if (failed == null) {
      searchHits = hits
      searchTruncated = truncated
    }
    return settle(failed)
  }

  /** Clears the search, back to the tree; an in-flight answer is dropped by the generation bump. */
  fun clearSearch() {
    searchGeneration++
    searchQuery = ""
    searchHits = emptyList()
    searchTruncated = false
    searching = false
  }

  /** Expands every folder down to [path] (a search hit folder) and lists them, keeping the rest of the tree. */
  suspend fun expandTo(path: String) {
    val parts = path.split('/')
    expanded += parts.indices.map { parts.take(it + 1).joinToString("/") }
    refresh()
  }

  /** The trash entries of this root, or null with [error] set by the caller through [trashEntries]. */
  suspend fun trashEntries(): Pair<List<app.oopbot.host.TrashEntry>, String?> {
    var entries: List<app.oopbot.host.TrashEntry> = emptyList()
    val failed = attempt { entries = files.trashList(root, kind) }
    return entries to settle(failed)
  }

  /** Restores trash [ids] to their origins; failures as one message. */
  suspend fun restoreTrash(ids: List<String>): String? {
    var results: List<BatchResult> = emptyList()
    val failed = attempt { results = files.restore(root, kind, ids) }
    if (failed == null) refresh()
    return settle(failed) ?: failuresOf(results)
  }

  /** Permanently deletes trash [ids], or all when [all]; failures as one message. */
  suspend fun purgeTrash(ids: List<String>, all: Boolean): String? {
    var results: List<BatchResult> = emptyList()
    val failed = attempt { results = files.purge(root, kind, ids, all) }
    return settle(failed) ?: failuresOf(results)
  }

  private fun remapPaths(old: String, new: String) {
    fun remap(path: String) = when {
      path == old -> new
      path.startsWith("$old/") -> new + path.removePrefix(old)
      else -> path
    }
    expanded = expanded.mapTo(HashSet(), ::remap)
    directories = directories.entries.associate { (path, entries) -> remap(path) to entries }
  }

  internal fun settle(failed: Failure?): String? {
    if (failed == null) {
      persistSnapshot()
      return null
    }
    if (isConnectionLoss(failed)) {
      lose(failed)
      return null
    }
    return failed.message
  }

  /**
   * Whether [failed] means the connection to a remote workspace's host is gone, rather than something wrong with a
   * folder: only a `remote_*` code says so, the same prefix `GitHost` uses for a remote workspace's connection
   * failures. The files host's own codes (`files_gone`, `files_no_access`, ...) name a folder problem, and the
   * answer there is to collapse that folder, not to lose the tree.
   */
  private fun isConnectionLoss(failed: Failure): Boolean = failed.code?.startsWith(REMOTE_CODE_PREFIX) == true

  /**
   * The connection to a remote workspace's host is gone: the tree gives way to [failed], which offers Connect, until
   * it lists again. Expanded folders stay expanded, as they are still there, so the next [refresh] lists them too.
   */
  private fun lose(failed: Failure) {
    failure = failed.message
    failureCode = failed.code
    directories = emptyMap()
  }

  private fun collapse(path: String) {
    expanded -= path
    directories -= path
  }

  /**
   * Lists [path], merging its entries into the tree unless [merge] is false — a refresh merges its concurrent
   * listings once itself, so two fetches finishing together can't overwrite each other's listing.
   */
  private suspend fun fetch(path: String, merge: Boolean = true): Pair<Failure?, List<FileEntry>?> {
    loading += path
    try {
      var entries: List<FileEntry>? = null
      val failed = attempt { entries = files.list(root, kind, path) }
      if (merge && entries != null) {
        directories += path to entries
        if (path == ROOT_FOLDER) {
          failure = null
          failureCode = null
        }
      }
      return failed to entries
    } finally {
      loading -= path
    }
  }

  private suspend fun hydrateFromCache(store: ExplorerCache) {
    val snapshot = withContext(Dispatchers.IO) { store.loadFiles(cacheKey) } ?: return
    if (directories.isEmpty() && snapshot.directories.isNotEmpty()) {
      directories = snapshot.directories
      if (expanded.isEmpty() && snapshot.expanded.isNotEmpty()) {
        expanded = snapshot.expanded
      }
    }
  }

  private fun persistSnapshot() {
    val store = persistence?.cache ?: return
    val runner = persistence.scope
    if (directories.isEmpty()) return
    val snapshot = FileTreeSnapshot(directories = directories, expanded = expanded)
    runner.launch(Dispatchers.IO) { store.saveFiles(cacheKey, snapshot) }
  }

  internal suspend fun attempt(block: suspend () -> Unit): Failure? = try {
    block()
    null
  } catch (error: HostRejected) {
    Failure(error.error, code = null)
  } catch (error: FileError) {
    Failure(error.message, error.code)
  } catch (error: IOException) {
    Failure(error.message.orEmpty(), code = null)
  }

  /** Why a request failed: the host's message, and its machine code — a `remote_*` code when the connection to a
   * remote workspace's host is gone, one of the files host's codes (`files_gone`, ...) when a folder is at fault. */
  internal class Failure(val message: String, val code: String?)

  private companion object {
    const val AUTO_REFRESH_COOLDOWN_MS = 3_000L

    /** The prefix of a remote workspace's connection-failure codes, as in `GitHost`. */
    const val REMOTE_CODE_PREFIX = "remote_"
  }
}

@Composable
internal fun ExplorerOpenEffects(
  state: FileExplorerState?,
  repository: GitWorkspace?,
  filesShown: Boolean,
  isOpen: () -> Boolean,
  scope: CoroutineScope,
  detect: suspend () -> Unit,
) {
  // Launched in the panel's scope, so switching back to Changes mid-listing doesn't abort it.
  LaunchedEffect(state, filesShown) {
    if (!filesShown) return@LaunchedEffect
    snapshotFlow(isOpen)
      .distinctUntilChanged()
      .filter { it }
      .collect { scope.launch { state?.refresh(force = false) } }
  }
  // Segar otomatis: while Files is actually showing, re-list the expanded
  // folders every few seconds so a file the agent writes appears without a
  // manual refresh. Refresh only replaces listings — expanded folders,
  // scroll, selection, and any editor draft are untouched — and it stops
  // the moment the panel closes or Changes takes over.
  LaunchedEffect(state, filesShown) {
    if (!filesShown || state == null) return@LaunchedEffect
    snapshotFlow(isOpen).distinctUntilChanged().collectLatest { open ->
      if (!open) return@collectLatest
      while (true) {
        delay(POLL_MILLIS)
        state.refresh(force = false)
      }
    }
  }
  LaunchedEffect(repository) {
    snapshotFlow(isOpen)
      .distinctUntilChanged()
      .filter { it }
      .collect { detect() }
  }
}

@Composable
internal fun ExplorerChangesPane(
  workspace: GitWorkspace,
  isOpen: () -> Boolean,
  snackbar: SnackbarStackState,
  onDetect: suspend () -> Unit,
  onOpenCommit: (GitCommit) -> Unit,
  modifier: Modifier,
) {
  val open by remember { derivedStateOf(isOpen) }
  ChangesPane(
    workspace = workspace,
    open = open,
    snackbar = snackbar,
    onDetect = onDetect,
    onOpenCommit = onOpenCommit,
    modifier = modifier,
  )
}
