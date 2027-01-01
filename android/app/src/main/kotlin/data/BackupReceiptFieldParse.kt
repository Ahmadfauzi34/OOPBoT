package app.oopbot.data

import org.json.JSONObject

/** Per-field stored-value parse: foreign or wrong-typed degrades by name. */
internal fun statusField(json: JSONObject, degraded: MutableSet<BackupReceiptField>): BackupReceiptStatus {
  val status = BackupReceiptStatus.entries.firstOrNull {
    it.name == json.opt("status")
  }
  if (status == null) degraded += BackupReceiptField.STATUS
  return status ?: BackupReceiptStatus.UNKNOWN
}

internal fun boundField(json: JSONObject, degraded: MutableSet<BackupReceiptField>): BackupBoundState? {
  val bound = BackupBoundState.entries.firstOrNull { it.name == json.opt("boundState") }
  if (bound == null && json.has("boundState") && !json.isNull("boundState")) {
    degraded += BackupReceiptField.BOUND_STATE
    return BackupBoundState.UNREADABLE
  }
  return bound
}

internal fun countField(
  json: JSONObject,
  name: String,
  field: BackupReceiptField,
  degraded: MutableSet<BackupReceiptField>,
): Int? {
  val value = json.opt(name)
  // KAMBUHAN-kelas permukaan store (audit #226): overflow degrades by name, never wraps to 0.
  val count = (value as? Number)?.takeIf { it.isIntegral() }?.toLong()
    ?.takeIf { it in 0..Int.MAX_VALUE.toLong() }?.toInt()
  if (count == null && json.has(name) && !json.isNull(name)) {
    degraded += field
  }
  return count
}

internal fun stampField(
  json: JSONObject,
  name: String,
  field: BackupReceiptField,
  degraded: MutableSet<BackupReceiptField>,
): Long {
  val stamp = longField(json, name)
  if (stamp == null || stamp < 0) degraded += field
  return (stamp ?: 0L).coerceAtLeast(0)
}

internal fun seqField(json: JSONObject, degraded: MutableSet<BackupReceiptField>): Long {
  val seq = longField(json, "seq")
  if (seq == null || seq < 0) degraded += BackupReceiptField.SEQ
  return (seq ?: 0L).coerceAtLeast(0)
}

/** Sequence recoverable from any parseable record, whatever its schema or other fields say. */
internal fun receiptSeqOf(json: JSONObject): Long = longField(json, "seq")?.coerceAtLeast(0) ?: 0L

private fun longField(json: JSONObject, name: String): Long? =
  (json.opt(name) as? Number)?.takeIf { it.isIntegral() }?.toLong()

private fun Number.isIntegral(): Boolean = this is Int || this is Long || this is Short || this is Byte

/** Read-path validation (audit #218 M1): injected free text degrades by name, never renders verbatim. */
internal fun validatedField(
  json: JSONObject,
  name: String,
  field: BackupReceiptField,
  degraded: MutableSet<BackupReceiptField>,
  validate: (String?) -> String?,
): String? {
  val value = json.opt(name)
  val valid = validate(value as? String)
  if (value != null && !json.isNull(name) && valid == null) degraded += field
  return valid
}

internal fun ackedField(json: JSONObject, degraded: MutableSet<BackupReceiptField>): Boolean {
  val value = json.opt("acked")
  if (value != null && value !is Boolean && !json.isNull("acked")) degraded += BackupReceiptField.ACKED
  return value == true
}

/** Every clean repair named: duplicate codes, negative counts/stamp, invalid text. */
internal fun cleanRepairs(receipt: BackupReceiptTerminal): Set<BackupReceiptField> {
  val repaired = mutableSetOf<BackupReceiptField>()
  if (receipt.codes.size != receipt.codes.distinct().size) repaired += BackupReceiptField.CODES
  if ((receipt.skipCount ?: 0) < 0) repaired += BackupReceiptField.SKIP_COUNT
  if ((receipt.migrationCount ?: 0) < 0) repaired += BackupReceiptField.MIGRATION_COUNT
  if ((receipt.corruptConfigCount ?: 0) < 0) repaired += BackupReceiptField.CORRUPT_CONFIG_COUNT
  if ((receipt.nonJsonConfigCount ?: 0) < 0) repaired += BackupReceiptField.NON_JSON_CONFIG_COUNT
  if ((receipt.skippedLinksCount ?: 0) < 0) repaired += BackupReceiptField.SKIPPED_LINKS_COUNT
  if (receipt.finishedAt < 0) repaired += BackupReceiptField.FINISHED_AT
  repaired += invalidTextField(receipt.backupName, ::validBackupName, BackupReceiptField.BACKUP_NAME)
  repaired += invalidTextField(receipt.engineVersion, ::validVersion, BackupReceiptField.ENGINE_VERSION)
  repaired += invalidTextField(receipt.apkVersion, ::validVersion, BackupReceiptField.APK_VERSION)
  return repaired
}
