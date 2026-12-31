package app.oopbot.data

import org.json.JSONArray
import org.json.JSONObject

/** Filter/distinct before cap, as on the wire; non-strings degrade by name. */
internal fun codesField(json: JSONObject, degraded: MutableSet<BackupReceiptField>): List<BackupReceiptCode> {
  val array = json.opt("codes") as? JSONArray
  if (array == null) degraded += BackupReceiptField.CODES
  return array?.let { codes ->
    (0 until codes.length()).asSequence()
      .map { index ->
        val entry = codes.opt(index)
        if (entry !is String) degraded += BackupReceiptField.CODES
        entry as? String
      }
      .filterNotNull()
      .distinct()
      .take(BackupReceiptStore.MAX_CODES)
      .map { BackupReceiptCode.fromWire(it) }
      .toList()
  }.orEmpty()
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
