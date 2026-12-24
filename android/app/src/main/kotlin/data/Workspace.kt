package app.oopbot.data

import app.oopbot.core.model.OopbotHome
import app.oopbot.core.model.folderKey
import app.oopbot.host.SessionInfo

/** A sidebar workspace: a folder and its chats, newest first. */
internal data class Workspace(val cwd: String, val chats: List<SessionInfo>)

/**
 * The sidebar's workspaces: the pinned OOPBoT home workspace first, always, with its own chats; then
 * [added] folders without chats (newest added first, so a folder just added shows at the top), then
 * every other folder with chats, ordered by its newest chat. [sessions] arrive newest first. The
 * pinned entry is not stored in [added]: it exists from first install and cannot be removed.
 */
internal fun workspaces(sessions: List<SessionInfo>, added: List<String>): List<Workspace> {
  val withChats = sessions.groupBy { folderKey(it.cwd) }
  val pinned = Workspace(OopbotHome.WORKSPACE, withChats[OopbotHome.WORKSPACE].orEmpty())
  val empty = added.map(::folderKey).distinct()
    .filter { it !in withChats && !OopbotHome.isWorkspace(it) }
  val rest = withChats.filterKeys { !OopbotHome.isWorkspace(it) }
  return listOf(pinned) + empty.map { Workspace(it, emptyList()) } +
    rest.map { (cwd, chats) -> Workspace(cwd, chats) }
}
