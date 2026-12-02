package io.jeph.oopbot.core.model

/** [cwd] without a trailing slash, so `~/app` and `~/app/` are one workspace. */
internal fun folderKey(cwd: String): String = cwd.trimEnd('/').ifEmpty { "/" }

internal fun sameFolder(a: String, b: String): Boolean = folderKey(a) == folderKey(b)
