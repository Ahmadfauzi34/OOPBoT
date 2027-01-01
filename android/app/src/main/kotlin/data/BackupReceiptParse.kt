package app.oopbot.data

import org.json.JSONArray
import org.json.JSONObject

/** Known codes win the cap; a cut or collapsed tail degrades by name. */
internal fun codesField(json: JSONObject, degraded: MutableSet<BackupReceiptField>): List<BackupReceiptCode> {
  val array = json.opt("codes") as? JSONArray
  // Absent codes (old record) read clean; a present non-array value degrades.
  if (array == null && json.has("codes")) degraded += BackupReceiptField.CODES
  val raw = array?.let { codes -> (0 until codes.length()).map { codes.opt(it) } }.orEmpty()
  if (raw.any { it !is String }) degraded += BackupReceiptField.CODES
  val strings = raw.filterIsInstance<String>().distinct()
  // Duplicate stored codes collapse named, like every other list repair.
  if (strings.size != raw.filterIsInstance<String>().size) degraded += BackupReceiptField.CODES
  val known = BackupReceiptCode.entries.filter { it != BackupReceiptCode.UNKNOWN_CODE }.map { it.wire }.toSet()
  val (knownCodes, foreign) = strings.partition { it in known }
  // Foreign codes collapse to one UNKNOWN_CODE, degraded when more than one distinct.
  if (foreign.size > 1) degraded += BackupReceiptField.CODES
  val collapsed = knownCodes + if (foreign.isEmpty()) emptyList() else listOf(foreign.first())
  val kept = collapsed.take(BackupReceiptStore.MAX_CODES)
  if (raw.size != strings.size || kept.size < collapsed.size) degraded += BackupReceiptField.CODES
  return kept.map { BackupReceiptCode.fromWire(it) }
}

/** Degraded markers recorded at write time; a malformed list degrades by name. */
internal fun storedDegradedFields(
  json: JSONObject,
  degraded: MutableSet<BackupReceiptField>,
): Set<BackupReceiptField> {
  if (!json.has("degradedFields") || json.isNull("degradedFields")) return emptySet()
  val array = json.opt("degradedFields") as? JSONArray
  if (array == null) {
    degraded += BackupReceiptField.DEGRADED_FIELDS
    return emptySet()
  }
  val fields = (0 until array.length()).mapNotNull { index ->
    val field = BackupReceiptField.entries.firstOrNull { it.name == array.opt(index) }
    if (field == null) degraded += BackupReceiptField.DEGRADED_FIELDS
    field
  }
  // Duplicate stored markers collapse named, not silently.
  if (fields.size != fields.toSet().size) degraded += BackupReceiptField.DEGRADED_FIELDS
  return fields.toSet()
}

/** Wire degraded names map to fields; an unknown name degrades as DEGRADED_FIELDS. */
internal fun wireDegradedFields(names: Set<String>): Set<BackupReceiptField> = names.map { name ->
  BackupReceiptField.entries.firstOrNull { it.name == name } ?: BackupReceiptField.DEGRADED_FIELDS
}.toSet()

/** Stored slot parse seam; per-field degradation named, readable fields survive. */
internal fun receiptSlotOf(json: JSONObject): BackupReceiptSlot = if (json.opt("state") == "running") {
  val degraded = mutableSetOf<BackupReceiptField>()
  val name = validatedField(json, "backupName", BackupReceiptField.BACKUP_NAME, degraded, ::validBackupName)
  BackupReceiptSlot.Running(
    receiptSeqOf(json),
    stampField(json, "startedAt", BackupReceiptField.STARTED_AT, degraded),
    name,
    degraded,
  )
} else {
  terminalOf(json)
}

private fun terminalOf(json: JSONObject): BackupReceiptSlot.Terminal {
  val degraded = mutableSetOf<BackupReceiptField>()
  if (json.opt("state") != "terminal") degraded += BackupReceiptField.STATE
  val status = statusField(json, degraded)
  val stored = storedDegradedFields(json, degraded)
  val codes = codesField(json, degraded)
  val boundState = boundField(json, degraded)
  // Stored marker without the coded bound drops named; a parse-added one is genuine.
  val markerValid =
    boundState == BackupBoundState.UNREADABLE && BackupReceiptCode.BOUND_UNREADABLE in codes
  degraded += if (markerValid) {
    stored
  } else {
    stored - BackupReceiptField.BOUND_STATE +
      if (BackupReceiptField.BOUND_STATE in stored) {
        setOf(BackupReceiptField.DEGRADED_FIELDS)
      } else {
        emptySet()
      }
  }
  return BackupReceiptSlot.Terminal(
    seq = seqField(json, degraded),
    // Read-back OK with codes rises WARNING, same as recorder clean.
    status = if (status == BackupReceiptStatus.OK && codes.isNotEmpty()) {
      BackupReceiptStatus.WARNING
    } else {
      status
    },
    codes = codes,
    boundState = boundState,
    skipCount = countField(json, "skipCount", BackupReceiptField.SKIP_COUNT, degraded),
    migrationCount = countField(json, "migrationCount", BackupReceiptField.MIGRATION_COUNT, degraded),
    corruptConfigCount = countField(json, "corruptConfigCount", BackupReceiptField.CORRUPT_CONFIG_COUNT, degraded),
    nonJsonConfigCount = countField(json, "nonJsonConfigCount", BackupReceiptField.NON_JSON_CONFIG_COUNT, degraded),
    skippedLinksCount = countField(json, "skippedLinksCount", BackupReceiptField.SKIPPED_LINKS_COUNT, degraded),
    retainedPaths = receiptPathsField(json, degraded),
    backupName = validatedField(json, "backupName", BackupReceiptField.BACKUP_NAME, degraded, ::validBackupName),
    engineVersion = validatedField(json, "engineVersion", BackupReceiptField.ENGINE_VERSION, degraded) {
      validVersion(it)
    },
    apkVersion = validatedField(json, "apkVersion", BackupReceiptField.APK_VERSION, degraded, ::validVersion),
    finishedAt = stampField(json, "finishedAt", BackupReceiptField.FINISHED_AT, degraded),
    acked = ackedField(json, degraded),
    degradedFields = degraded,
  )
}
