package app.oopbot.data

import app.oopbot.host.BackupReceiptWireCodes

/**
 * Named receipt notes. Unknown codes from a newer version degrade to [UNKNOWN_CODE], never free text.
 * Its own seam so the store file stays under the size gate (LOC boundary).
 */
internal enum class BackupReceiptCode(val wire: String) {
  CREDENTIALS_SKIPPED(BackupReceiptWireCodes.CREDENTIALS_SKIPPED),
  BEST_EFFORT_FAILED(BackupReceiptWireCodes.BEST_EFFORT_FAILED),
  STAGING_RETAINED(BackupReceiptWireCodes.STAGING_RETAINED),
  ROLLBACK_INCOMPLETE(BackupReceiptWireCodes.ROLLBACK_INCOMPLETE),
  ENGINE_VERSION_SKEW(BackupReceiptWireCodes.ENGINE_VERSION_SKEW),
  ENGINE_VERSION_UNKNOWN(BackupReceiptWireCodes.ENGINE_VERSION_UNKNOWN),
  REFRESH_FAILED(BackupReceiptWireCodes.REFRESH_FAILED),
  BOUND_UNREADABLE(BackupReceiptWireCodes.BOUND_UNREADABLE),
  RETAINED_TRUNCATED(BackupReceiptWireCodes.RETAINED_TRUNCATED),
  CODES_TRUNCATED(BackupReceiptWireCodes.CODES_TRUNCATED),
  MIGRATION_INCOMPLETE(BackupReceiptWireCodes.MIGRATION_INCOMPLETE),
  PRE_STAGING_FAILED(BackupReceiptWireCodes.PRE_STAGING_FAILED),
  RESTART_FAILED(BackupReceiptWireCodes.RESTART_FAILED),
  CORRUPT_CONFIG_SKIPPED(BackupReceiptWireCodes.CORRUPT_CONFIG_SKIPPED),
  UNKNOWN_CODE("unknown-code"),
  ;

  companion object {
    fun fromWire(wire: String): BackupReceiptCode = entries.firstOrNull { it.wire == wire } ?: UNKNOWN_CODE
  }
}
