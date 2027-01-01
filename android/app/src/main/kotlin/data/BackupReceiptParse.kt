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
  return (0 until array.length()).mapNotNull { index ->
    val field = BackupReceiptField.entries.firstOrNull { it.name == array.opt(index) }
    if (field == null) degraded += BackupReceiptField.DEGRADED_FIELDS
    field
  }.toSet()
}

/** Wire degraded names map to fields; an unknown name degrades as DEGRADED_FIELDS. */
internal fun wireDegradedFields(names: Set<String>): Set<BackupReceiptField> = names.map { name ->
  BackupReceiptField.entries.firstOrNull { it.name == name } ?: BackupReceiptField.DEGRADED_FIELDS
}.toSet()
