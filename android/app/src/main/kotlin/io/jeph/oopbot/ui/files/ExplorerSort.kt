package io.jeph.oopbot.ui.files

import io.jeph.oopbot.core.model.ExplorerSort
import io.jeph.oopbot.core.model.SortKey
import io.jeph.oopbot.host.FileEntry

/**
 * [entries] as the host lists them (folders first, names in natural order: `f2` before `f10`) in [sort]'s order,
 * folders still first. Equal sizes or dates keep name order. Under [SortKey.Size] folders go by name, since a folder's
 * own size says nothing about what's in it.
 */
internal fun sortEntries(entries: List<FileEntry>, sort: ExplorerSort): List<FileEntry> {
  val (folders, files) = entries.partition { it.isDirectory }
  val folderSort = if (sort.key == SortKey.Size) ExplorerSort.Default else sort
  return ordered(folders, folderSort) + ordered(files, sort)
}

private fun ordered(entries: List<FileEntry>, sort: ExplorerSort): List<FileEntry> = when (sort.key) {
  SortKey.Name -> if (sort.descending) entries.asReversed() else entries
  SortKey.Size -> if (sort.descending) entries.sortedByDescending { it.size } else entries.sortedBy { it.size }
  SortKey.Date -> if (sort.descending) entries.sortedByDescending { it.modified } else entries.sortedBy { it.modified }
}
