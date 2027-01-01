package app.oopbot.host

/** Single wire vocabulary; the data enum and the outcome seam both read these. */
internal object BackupReceiptWireCodes {
  const val CREDENTIALS_SKIPPED = "credentials_skipped"
  const val BEST_EFFORT_FAILED = "best_effort_failed"
  const val STAGING_RETAINED = "staging_retained"
  const val ROLLBACK_INCOMPLETE = "rollback_incomplete"
  const val ENGINE_VERSION_SKEW = "engine_version_skew"
  const val ENGINE_VERSION_UNKNOWN = "engine_version_unknown"
  const val REFRESH_FAILED = "refresh_failed"
  const val BOUND_UNREADABLE = "bound_unreadable"
  const val RETAINED_TRUNCATED = "retained_truncated"
  const val CODES_TRUNCATED = "codes_truncated"
  const val MIGRATION_INCOMPLETE = "migration_incomplete"
  const val PRE_STAGING_FAILED = "pre_staging_failed"
  const val RESTART_FAILED = "restart_failed"
  const val CORRUPT_CONFIG_SKIPPED = "corrupt_config_skipped"

  val KNOWN = setOf(
    CREDENTIALS_SKIPPED, BEST_EFFORT_FAILED, STAGING_RETAINED, ROLLBACK_INCOMPLETE,
    ENGINE_VERSION_SKEW, ENGINE_VERSION_UNKNOWN, REFRESH_FAILED, BOUND_UNREADABLE,
    RETAINED_TRUNCATED, CODES_TRUNCATED, MIGRATION_INCOMPLETE, PRE_STAGING_FAILED,
    RESTART_FAILED, CORRUPT_CONFIG_SKIPPED,
  )
}
