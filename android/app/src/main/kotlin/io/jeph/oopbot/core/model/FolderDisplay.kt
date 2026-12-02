package io.jeph.oopbot.core.model

/**
 * Narrow display-name contract for workspace folders so non-UI domains (such as notifications) can name a project
 * folder without importing `ui/sidebar/FolderNames`.
 */
internal fun interface FolderDisplay {
  /** The workspace's short display name (its folder segment, or `~` for home). */
  fun name(cwd: String): String
}
