package app.oopbot.host

import org.json.JSONObject

/**
 * Serving-engine version against the APK pin (D3), classified from the hello of the channel that served the
 * operation: [MATCH], [SKEW_OLDER]/[SKEW_NEWER] with the direction named, or [UNKNOWN] when the reported
 * version is absent, empty, wrong-typed, or outside the plain release pattern — never a match, never verbatim.
 * This is the serving engine only; a backup's creator version ([BackupInfo.oopbotVersion]) is a separate fact
 * and the bound caption keeps reading it, never this state.
 */
internal enum class EngineVersionState { MATCH, SKEW_OLDER, SKEW_NEWER, UNKNOWN }

internal data class EngineVersionReport(
  val state: EngineVersionState,
  /** The validated reported version; null only for [EngineVersionState.UNKNOWN]. */
  val reported: String?,
  val expected: String,
) {
  val isMatch: Boolean get() = state == EngineVersionState.MATCH

  companion object {
    fun classify(reportedRaw: Any?, expected: String): EngineVersionReport {
      val reported = validatedVersion(reportedRaw)
      if (reported == null) return EngineVersionReport(EngineVersionState.UNKNOWN, null, expected)
      if (reported == expected) return EngineVersionReport(EngineVersionState.MATCH, reported, expected)
      val direction = compareVersions(reported, expected)
      val state = if (direction < 0) EngineVersionState.SKEW_OLDER else EngineVersionState.SKEW_NEWER
      return EngineVersionReport(state, reported, expected)
    }

    fun fromHello(hello: JSONObject, expected: String): EngineVersionReport =
      classify(hello.opt("oopbotVersion"), expected)

    /** A plain-pattern version string, trimmed and capped; anything else is not recorded verbatim. */
    fun validatedVersion(raw: Any?): String? = (raw as? String)?.trim()?.takeIf { plainVersion(it) }

    /** Plain release pattern, capped like receipt text; anything else is unknown, not skew verbatim. */
    private fun plainVersion(version: String): Boolean = version.length <= 256 && VERSION_PATTERN.matches(version)

    /** Core triple first; a release outranks its own prerelease suffix, suffixes compare lexically. */
    private fun compareVersions(left: String, right: String): Int {
      val leftCore = core(left)
      val rightCore = core(right)
      for (index in 0..2) {
        if (leftCore[index] != rightCore[index]) return leftCore[index].compareTo(rightCore[index])
      }
      val leftSuffix = suffix(left)
      val rightSuffix = suffix(right)
      return when {
        leftSuffix == rightSuffix -> left.compareTo(right)
        leftSuffix == null -> 1
        rightSuffix == null -> -1
        else -> leftSuffix.compareTo(rightSuffix)
      }
    }

    private fun core(version: String): List<Long> =
      version.substringBefore('-').substringBefore('+').split('.').map { it.toLongOrNull() ?: 0L }.let {
        it +
          List(3 - it.size) { 0L }
      }

    private fun suffix(version: String): String? =
      version.substringAfter('-', "").substringBefore('+').takeIf { it.isNotEmpty() }

    private val VERSION_PATTERN = Regex("""\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?""")
  }
}
