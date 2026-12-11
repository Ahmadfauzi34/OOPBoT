package app.oopbot.agent

import androidx.annotation.MainThread
import app.oopbot.core.model.InboxEntry
import app.oopbot.core.model.InboxReason
import app.oopbot.data.OopbotDatabase
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update

/**
 * Chats whose work ended or that wait on a dialog while they were off screen, newest first, one entry per chat. An
 * entry stays until its chat comes on screen in any pane or is archived, the user opens or clears it, or, for a dialog,
 * the dialog goes away. Takes nothing in while [enabled] is off and its pill stays hidden then, but what it holds
 * survives being switched off and on again; only [clear] empties it. Main thread only.
 */
internal class ChatInbox(private val db: OopbotDatabase? = null, private val strictMainThread: Boolean = false) {
  init {
    // The constructor loads every entry from the database; that read is main-thread work like the rest.
    checkMainThread("ChatInbox", strictMainThread)
  }

  private val entriesState = MutableStateFlow(db?.inbox?.loadAll().orEmpty())
  private val enabledState = MutableStateFlow(true)
  private var onScreen: Set<String> = emptySet()
  private var archived: Set<String> = emptySet()

  val entries: StateFlow<List<InboxEntry>> = entriesState.asStateFlow()

  /** Whether the inbox takes entries in and shows its pill; off keeps what it holds, hidden. */
  val enabled: StateFlow<Boolean> = enabledState.asStateFlow()

  @MainThread
  fun setEnabled(value: Boolean) {
    checkMainThread("ChatInbox", strictMainThread)
    enabledState.value = value
  }

  /** Adds [entry] in place of its chat's earlier one, unless the chat is on screen or archived. */
  @MainThread
  fun add(entry: InboxEntry) {
    checkMainThread("ChatInbox", strictMainThread)
    val path = entry.location.sessionPath
    if (!enabledState.value || path in onScreen || path in archived) return
    entriesState.update { entries -> listOf(entry) + entries.filterNot { it.location.sessionPath == path } }
    db?.inbox?.upsert(entry)
  }

  /** The dialog the chat in [sessionPath] waited on went away, so it no longer needs the user for it. */
  @MainThread
  fun dialogGone(sessionPath: String) {
    checkMainThread("ChatInbox", strictMainThread)
    if (entriesState.value.none { it.location.sessionPath == sessionPath && it.reason == InboxReason.Waiting }) return
    entriesState.update { entries ->
      entries.filterNot { it.location.sessionPath == sessionPath && it.reason == InboxReason.Waiting }
    }
    db?.inbox?.deleteWaiting(sessionPath)
  }

  /**
   * Names [asker] as the subagent whose question the chat in [sessionPath] waits on, once that's known after its entry
   * went in, keeping the entry's place and time.
   */
  @MainThread
  fun nameAsker(sessionPath: String, asker: String) {
    checkMainThread("ChatInbox", strictMainThread)
    if (entriesState.value.none { it.location.sessionPath == sessionPath && it.reason == InboxReason.Waiting }) return
    entriesState.update { entries ->
      entries.map { entry ->
        if (entry.location.sessionPath == sessionPath && entry.reason == InboxReason.Waiting) {
          entry.copy(asker = asker)
        } else {
          entry
        }
      }
    }
    db?.inbox?.updateAsker(sessionPath, asker)
  }

  /** Sets the session files of the chats the user sees, taking theirs out. */
  @MainThread
  fun setOnScreen(sessionPaths: Set<String>) {
    checkMainThread("ChatInbox", strictMainThread)
    onScreen = sessionPaths
    val dropped = entriesState.value.mapNotNull { it.location.sessionPath.takeIf { path -> path in sessionPaths } }
    if (dropped.isEmpty()) return
    entriesState.update { entries -> entries.filterNot { it.location.sessionPath in sessionPaths } }
    db?.inbox?.deletePaths(dropped)
  }

  /**
   * Sets the session files of the archived chats, taking theirs out. Archiving a running chat stops it, which ends its
   * work after it was archived, so this also keeps that out.
   */
  @MainThread
  fun setArchived(sessionPaths: Set<String>) {
    checkMainThread("ChatInbox", strictMainThread)
    archived = sessionPaths
    val dropped = entriesState.value.mapNotNull { it.location.sessionPath.takeIf { path -> path in sessionPaths } }
    if (dropped.isEmpty()) return
    entriesState.update { entries -> entries.filterNot { it.location.sessionPath in sessionPaths } }
    db?.inbox?.deletePaths(dropped)
  }

  @MainThread
  fun remove(sessionPath: String) {
    checkMainThread("ChatInbox", strictMainThread)
    if (entriesState.value.none { it.location.sessionPath == sessionPath }) return
    entriesState.update { entries -> entries.filterNot { it.location.sessionPath == sessionPath } }
    db?.inbox?.deletePaths(listOf(sessionPath))
  }

  @MainThread
  fun clear() {
    checkMainThread("ChatInbox", strictMainThread)
    if (entriesState.value.isEmpty()) return
    entriesState.value = emptyList()
    db?.inbox?.clear()
  }
}
