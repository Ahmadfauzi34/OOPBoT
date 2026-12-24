package app.oopbot.core.model

/**
 * OOPBoT's own home in Termux, `~/.oopbot`: the pinned workspace the app seeds on first run (the engine
 * creates `workspace/`, `memori/` and the root `.md` files create-if-absent, never overwriting edits),
 * so a fresh chat works in [WORKSPACE] instead of littering Termux's home. The same folder is also the
 * engine's config dir (auth, sessions, engines, extensions already live there); nothing moves in or out
 * for this, and an existing last-opened workspace is never hijacked as the default.
 */
internal object OopbotHome {
  const val TERMUX_HOME = "/data/data/com.termux/files/home"
  const val ROOT = "$TERMUX_HOME/.oopbot"

  /** The pinned workspace's folder: chats opened from the OOPBoT entry run here, not in [ROOT]. */
  const val WORKSPACE = "$ROOT/workspace"

  /** Whether [cwd] is the pinned OOPBoT workspace (trailing slash or not). */
  fun isWorkspace(cwd: String): Boolean = sameFolder(cwd, WORKSPACE)

  /**
   * Where a chat with no workspace chosen starts: the last workspace opened, or [WORKSPACE] when there
   * is none yet (a fresh install), never Termux's home itself.
   */
  fun freshChatCwd(lastProjectCwd: String?): String = lastProjectCwd?.takeIf { it.isNotEmpty() } ?: WORKSPACE
}
