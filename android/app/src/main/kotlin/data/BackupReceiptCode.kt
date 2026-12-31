package app.oopbot.data

/**
 * Named receipt notes. Unknown codes from a newer version degrade to [UNKNOWN_CODE], never free text.
 * Its own seam so the store file stays under the size gate (LOC boundary).
 */
internal enum class BackupReceiptCode(val wire: String) {
  CREDENTIALS_SKIPPED("credentials_skipped"),
  BEST_EFFORT_FAILED("best_effort_failed"),
  STAGING_RETAINED("staging_retained"),
  ROLLBACK_INCOMPLETE("rollback_incomplete"),
  ENGINE_VERSION_SKEW("engine_version_skew"),
  ENGINE_VERSION_UNKNOWN("engine_version_unknown"),
  REFRESH_FAILED("refresh_failed"),
  BOUND_UNREADABLE("bound_unreadable"),
  RETAINED_TRUNCATED("retained_truncated"),
  CODES_TRUNCATED("codes_truncated"),
  UNKNOWN_CODE("unknown-code"),
  ;

  companion object {
    fun fromWire(wire: String): BackupReceiptCode = entries.firstOrNull { it.wire == wire } ?: UNKNOWN_CODE
  }
}
