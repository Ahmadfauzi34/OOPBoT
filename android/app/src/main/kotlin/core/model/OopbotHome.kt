package app.oopbot.core.model

/**
 * OOPBoT's own home in Termux, `~/.oopbot`: the pinned workspace the app seeds on first run (the engine
 * creates `workspace/`, `memori/` and the root `.md` files create-if-absent, never overwriting edits),
 * so a fresh chat works in [WORKSPACE] instead of littering Termux's home. The same folder is also the
 * engine's config dir; its machine entries (auth, sessions, engines, extensions) live in the [SYSTEM]
 * folder inside it, hidden from the Explorer and closed to the agent. An existing last-opened workspace
 * is never hijacked as the default.
 */
internal object OopbotHome {
  const val TERMUX_HOME = "/data/data/com.termux/files/home"
  const val ROOT = "$TERMUX_HOME/.oopbot"

  /** The pinned workspace's folder: chats opened from the OOPBoT entry run here, not in [ROOT]. */
  const val WORKSPACE = "$ROOT/workspace"

  /** The machine folder: auth/settings/sessions/engines/extensions live here, not at the root. */
  const val SYSTEM = "$ROOT/system"

  /**
   * The current spelling of a stored session path. Paths persisted before the `system/` migration name
   * `~/.oopbot/sessions/…`; the file now lives at `~/.oopbot/system/sessions/…`. Translation happens
   * where a stored path is read or compared — the database is not rewritten wholesale — so schedule
   * ownership, archive marks, drafts, and caches keyed by the old spelling still meet the new one.
   * A path already in `system/`, or outside the home, passes through unchanged.
   */
  fun canonicalSessionPath(path: String): String =
    path.replace("/.oopbot/sessions/", "/.oopbot/system/sessions/")

  /** The pre-migration spelling of [path], for reading rows still keyed by it. */
  fun legacySessionPath(path: String): String =
    path.replace("/.oopbot/system/sessions/", "/.oopbot/sessions/")

  /** Whether [cwd] is the pinned OOPBoT workspace (trailing slash or not). */
  fun isWorkspace(cwd: String): Boolean = sameFolder(cwd, WORKSPACE)

  /**
   * Where a chat with no workspace chosen starts: the last workspace opened, or [WORKSPACE] when there
   * is none yet (a fresh install), never Termux's home itself.
   */
  fun freshChatCwd(lastProjectCwd: String?): String = lastProjectCwd?.takeIf { it.isNotEmpty() } ?: WORKSPACE
}
