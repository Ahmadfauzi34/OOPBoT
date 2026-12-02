package io.jeph.oopbot.core.model

/** What the explorer orders each folder by; [descendingFirst] is the direction Paseo uses for it. */
internal enum class SortKey(val descendingFirst: Boolean) {
  Name(descendingFirst = false),
  Size(descendingFirst = true),
  Date(descendingFirst = true),
}

/** The explorer's order: by [key], [descending] or not. Folders always come before files, as in Paseo. */
internal data class ExplorerSort(val key: SortKey, val descending: Boolean) {
  /** The next key, in the direction Paseo sorts it: names A to Z, the largest and the newest first. */
  fun next(): ExplorerSort {
    val key = SortKey.entries[(key.ordinal + 1) % SortKey.entries.size]
    return ExplorerSort(key, key.descendingFirst)
  }

  fun reversed(): ExplorerSort = copy(descending = !descending)

  companion object {
    val Default = ExplorerSort(SortKey.Name, descending = false)
  }
}

/** The Explorer panel's tabs, Changes first as in Paseo. */
internal enum class ExplorerTab { Changes, Files }
