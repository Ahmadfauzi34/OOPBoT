package app.oopbot.data

import android.content.SharedPreferences
import org.json.JSONArray
import org.json.JSONObject

/** Which backup operation a receipt slot belongs to. */
internal enum class BackupReceiptKind(val key: String) {
  CREATE("lastCreateReceipt"),
  RESTORE("lastRestoreReceipt"),
}

/** Terminal level machine→UI (D1); [UNKNOWN] = foreign status, degraded prominent, fields survive. */
internal enum class BackupReceiptStatus { OK, WARNING, ERROR, UNKNOWN }

/** Credential-bound tri-state (D1): known, legacy backup without a bound, or bound unreadable. */
internal enum class BackupBoundState { KNOWN, UNKNOWN_LEGACY, UNREADABLE }

/** A receipt field that was present but foreign or wrong-typed, degraded by name (D1/D2 per-field). */
internal enum class BackupReceiptField {
  STATE,
  STATUS,
  CODES,
  BOUND_STATE,
  SKIP_COUNT,
  FINISHED_AT,
  SEQ,
  RETAINED_PATHS,
  BACKUP_NAME,
  ENGINE_VERSION,
  APK_VERSION,
  ACKED,
  DEGRADED_FIELDS,
  MIGRATION_COUNT,
  CORRUPT_CONFIG_COUNT,
  NON_JSON_CONFIG_COUNT,
  SKIPPED_LINKS_COUNT,
}

/** What one receipt slot holds. Absent, unreadable, running-unknown, and terminal are distinct states. */
internal sealed interface BackupReceiptSlot {
  data object Absent : BackupReceiptSlot

  data object Unreadable : BackupReceiptSlot

  /** An operation started (seq [seq]) and no terminal receipt replaced it: outcome unknown, not the old receipt. */
  data class Running(val seq: Long, val startedAt: Long, val backupName: String?) : BackupReceiptSlot

  data class Terminal(
    val seq: Long,
    val status: BackupReceiptStatus,
    val codes: List<BackupReceiptCode>,
    val boundState: BackupBoundState?,
    val skipCount: Int?,
    val retainedPaths: List<String>,
    val backupName: String?,
    val engineVersion: String?,
    val apkVersion: String?,
    val finishedAt: Long,
    val acked: Boolean,
    val migrationCount: Int? = null,
    val corruptConfigCount: Int? = null,
    val nonJsonConfigCount: Int? = null,
    val skippedLinksCount: Int? = null,
    /** Fields degraded by name; empty only when every present field was readable as written. */
    val degradedFields: Set<BackupReceiptField> = emptySet(),
  ) : BackupReceiptSlot {
    /** Warning/error/unknown or any degraded field stays prominent until acked or replaced. */
    val prominent: Boolean get() = !acked && (status != BackupReceiptStatus.OK || degradedFields.isNotEmpty())
  }
}

/** Result of a synchronous slot write: failure is named, never silent. */
internal sealed interface BackupReceiptWrite {
  data class Written(val seq: Long) : BackupReceiptWrite

  data object Failed : BackupReceiptWrite
}

/** Coded terminal receipt content (D1/D2); the parameter object wiring passes whole. */
internal data class BackupReceiptTerminal(
  val status: BackupReceiptStatus,
  val codes: List<BackupReceiptCode>,
  val boundState: BackupBoundState?,
  val skipCount: Int?,
  val retainedPaths: List<String>,
  val backupName: String?,
  val engineVersion: String?,
  val apkVersion: String?,
  val finishedAt: Long,
  val degradedFields: Set<BackupReceiptField> = emptySet(),
  val migrationCount: Int? = null,
  val corruptConfigCount: Int? = null,
  val nonJsonConfigCount: Int? = null,
  val skippedLinksCount: Int? = null,
)

/**
 * Durable home for the last create/restore receipt (D2), two fixed slots in the app `oopbot`
 * SharedPreferences. Coded and versioned only: no machine messages; retained paths and version
 * strings are validated on write (wiring) and on read (parse), so injected free text never renders.
 * Writes use `commit()` so a terminal receipt survives the process death this store exists for.
 * Degradation is per-field: foreign or wrong-typed fields are named in
 * [BackupReceiptSlot.Terminal.degradedFields] while readable fields survive; only unparseable JSON
 * or a schema version that is not exactly integer 1 is `Unreadable`. The sequence is recovered
 * from any parseable record even when other fields are foreign, so it never moves backwards;
 * unparseable JSON (or a non-String stored value) cannot yield its sequence — that is the stated
 * bound of the monotonic claim.
 */
internal class BackupReceiptStore(private val prefs: SharedPreferences) {
  fun read(kind: BackupReceiptKind): BackupReceiptSlot = when (val raw = rawString(kind)) {
    is Raw.Absent -> BackupReceiptSlot.Absent
    is Raw.WrongType -> BackupReceiptSlot.Unreadable
    is Raw.Text -> parse(raw.value)
  }

  /** Marks [kind] running before the operation starts, replacing the old receipt with unknown-outcome. */
  fun markRunning(kind: BackupReceiptKind, startedAt: Long, backupName: String?): BackupReceiptWrite {
    val seq = nextSeq(kind)
    val json = JSONObject()
      .put("v", SCHEMA_VERSION)
      .put("state", STATE_RUNNING)
      .put("seq", seq)
      .put("startedAt", startedAt)
    bounded(backupName)?.let { json.put("backupName", it) }
    return write(kind, json, seq)
  }

  /** Writes a terminal receipt, replacing the slot whole; seq rises even for identical content. */
  fun writeTerminal(kind: BackupReceiptKind, receipt: BackupReceiptTerminal): BackupReceiptWrite {
    val seq = nextSeq(kind)
    val json = JSONObject()
      .put("v", SCHEMA_VERSION)
      .put("state", STATE_TERMINAL)
      .put("seq", seq)
      .put("status", receipt.status.name)
      .put("codes", JSONArray(receipt.codes.take(MAX_CODES).map { it.wire }))
      .put("retainedPaths", JSONArray(receipt.retainedPaths.mapNotNull(::boundedReceiptPath).take(MAX_RETAINED_PATHS)))
      .put("finishedAt", receipt.finishedAt)
      .put("acked", false)
    receipt.boundState?.let { json.put("boundState", it.name) }
    if (receipt.degradedFields.isNotEmpty()) {
      json.put("degradedFields", JSONArray(receipt.degradedFields.map { it.name }))
    }
    receipt.skipCount?.let { json.put("skipCount", it.coerceAtLeast(0)) }
    receipt.migrationCount?.let { json.put("migrationCount", it.coerceAtLeast(0)) }
    receipt.corruptConfigCount?.let { json.put("corruptConfigCount", it.coerceAtLeast(0)) }
    receipt.nonJsonConfigCount?.let { json.put("nonJsonConfigCount", it.coerceAtLeast(0)) }
    receipt.skippedLinksCount?.let { json.put("skippedLinksCount", it.coerceAtLeast(0)) }
    bounded(receipt.backupName)?.let { json.put("backupName", it) }
    bounded(receipt.engineVersion)?.let { json.put("engineVersion", it) }
    bounded(receipt.apkVersion)?.let { json.put("apkVersion", it) }
    return write(kind, json, seq)
  }

  /** Marks terminal seen without deleting; ack absent/running/unreadable is [BackupReceiptWrite.Failed]. */
  fun ack(kind: BackupReceiptKind): BackupReceiptWrite = when (val current = read(kind)) {
    is BackupReceiptSlot.Terminal -> ackTerminal(kind, current.seq)
    else -> BackupReceiptWrite.Failed
  }

  private fun ackTerminal(kind: BackupReceiptKind, seq: Long): BackupReceiptWrite {
    val raw = (rawString(kind) as? Raw.Text)?.value
    val json = raw?.let { jsonOrNull(it)?.put("acked", true) }
    return if (json == null) BackupReceiptWrite.Failed else write(kind, json, seq)
  }

  private sealed interface Raw {
    data object Absent : Raw

    data object WrongType : Raw

    data class Text(val value: String) : Raw
  }

  /** Android `getString` throws [ClassCastException] on a non-String stored value: that is corrupt, not a crash. */
  private fun rawString(kind: BackupReceiptKind): Raw = try {
    prefs.getString(kind.key, null)?.let { Raw.Text(it) } ?: Raw.Absent
  } catch (_: ClassCastException) {
    Raw.WrongType
  }

  private fun parse(raw: String): BackupReceiptSlot {
    val json = jsonOrNull(raw)
    return if (json == null || !isSchemaV1(json)) BackupReceiptSlot.Unreadable else slotOf(json)
  }

  /** Schema version is exactly integer 1; 1.9 or "1" is a foreign record, not v1. */
  private fun isSchemaV1(json: JSONObject): Boolean {
    val version = json.opt("v")
    return (version is Int || version is Long) && (version as Number).toLong() == SCHEMA_VERSION.toLong()
  }

  private fun slotOf(json: JSONObject): BackupReceiptSlot = if (json.opt("state") == STATE_RUNNING) {
    val name = validBackupName(textField(json, "backupName"))
    BackupReceiptSlot.Running(seqOf(json), longField(json, "startedAt") ?: 0L, name)
  } else {
    terminalOf(json)
  }

  private fun terminalOf(json: JSONObject): BackupReceiptSlot.Terminal {
    val degraded = mutableSetOf<BackupReceiptField>()
    if (json.opt("state") != STATE_TERMINAL) degraded += BackupReceiptField.STATE
    val status = statusField(json, degraded)
    val stored = storedDegradedFields(json, degraded)
    val codes = codesField(json, degraded)
    val boundState = boundField(json, degraded)
    // Stored marker without the coded bound drops; a parse-added one is genuine degradation.
    val markerValid =
      boundState == BackupBoundState.UNREADABLE && BackupReceiptCode.BOUND_UNREADABLE in codes
    degraded += if (markerValid) stored else stored - BackupReceiptField.BOUND_STATE
    return BackupReceiptSlot.Terminal(
      seq = seqField(json, degraded),
      status = status,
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

  private fun statusField(json: JSONObject, degraded: MutableSet<BackupReceiptField>): BackupReceiptStatus {
    val status = BackupReceiptStatus.entries.firstOrNull {
      it.name == json.opt("status")
    }
    if (status == null) degraded += BackupReceiptField.STATUS
    return status ?: BackupReceiptStatus.UNKNOWN
  }

  private fun boundField(json: JSONObject, degraded: MutableSet<BackupReceiptField>): BackupBoundState? {
    val bound = BackupBoundState.entries.firstOrNull { it.name == json.opt("boundState") }
    if (bound == null && json.has("boundState") && !json.isNull("boundState")) {
      degraded += BackupReceiptField.BOUND_STATE
      return BackupBoundState.UNREADABLE
    }
    return bound
  }

  private fun countField(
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

  private fun stampField(
    json: JSONObject,
    name: String,
    field: BackupReceiptField,
    degraded: MutableSet<BackupReceiptField>,
  ): Long {
    val stamp = longField(json, name)
    if (stamp == null) degraded += field
    return stamp ?: 0L
  }

  private fun seqField(json: JSONObject, degraded: MutableSet<BackupReceiptField>): Long {
    val seq = longField(json, "seq")
    if (seq == null || seq < 0) degraded += BackupReceiptField.SEQ
    return (seq ?: 0L).coerceAtLeast(0)
  }

  /** Sequence recoverable from any parseable record, whatever its schema or other fields say. */
  private fun seqOf(json: JSONObject): Long = longField(json, "seq")?.coerceAtLeast(0) ?: 0L

  private fun nextSeq(kind: BackupReceiptKind): Long {
    val raw = (rawString(kind) as? Raw.Text)?.value
    val recovered = raw?.let { jsonOrNull(it)?.let(::seqOf) } ?: 0L
    // Saturate at Long.MAX: the sequence never wraps negative.
    return if (recovered == Long.MAX_VALUE) Long.MAX_VALUE else recovered + 1
  }

  private fun write(kind: BackupReceiptKind, json: JSONObject, seq: Long): BackupReceiptWrite =
    if (prefs.edit().putString(kind.key, json.toString()).commit()) {
      BackupReceiptWrite.Written(seq)
    } else {
      BackupReceiptWrite.Failed
    }

  private fun longField(json: JSONObject, name: String): Long? =
    (json.opt(name) as? Number)?.takeIf { it.isIntegral() }?.toLong()

  private fun Number.isIntegral(): Boolean = this is Int || this is Long || this is Short || this is Byte

  private fun textField(json: JSONObject, name: String): String? = bounded(json.opt(name) as? String)

  /** Read-path validation (audit #218 M1): injected free text degrades by name, never renders verbatim. */
  private fun validatedField(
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

  private fun ackedField(json: JSONObject, degraded: MutableSet<BackupReceiptField>): Boolean {
    val value = json.opt("acked")
    if (value != null && value !is Boolean && !json.isNull("acked")) degraded += BackupReceiptField.ACKED
    return value == true
  }

  companion object {
    const val SCHEMA_VERSION = 1
    const val MAX_RETAINED_PATHS = 16
    const val MAX_CODES = 16
    const val MAX_TEXT_LENGTH = 256
    private const val STATE_RUNNING = "running"
    private const val STATE_TERMINAL = "terminal"

    /** Bounds stored text: control characters stripped, length capped, blank becomes absent. */
    internal fun bounded(value: String?): String? = cleanedReceiptText(value)?.take(MAX_TEXT_LENGTH)
  }
}

/** Top-level so the store class stays within detekt's TooManyFunctions budget. */
private fun jsonOrNull(raw: String): JSONObject? = try {
  JSONObject(raw)
} catch (_: Exception) {
  null
}
