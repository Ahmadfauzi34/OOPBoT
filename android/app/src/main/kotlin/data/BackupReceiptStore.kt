package app.oopbot.data

import android.content.SharedPreferences
import org.json.JSONArray
import org.json.JSONObject

/** Which backup operation a receipt slot belongs to. */
internal enum class BackupReceiptKind(val key: String) {
  CREATE("lastCreateReceipt"),
  RESTORE("lastRestoreReceipt"),
}

/** Terminal outcome level shared machine to UI (D1): clean, finished with named notes, or failed. */
internal enum class BackupReceiptStatus { OK, WARNING, ERROR }

/** Credential-bound tri-state (D1): known, legacy backup without a bound, or bound unreadable. */
internal enum class BackupBoundState { KNOWN, UNKNOWN_LEGACY, UNREADABLE }

/** Named receipt notes. Unknown codes from a newer version degrade to [UNKNOWN_CODE], never free text. */
internal enum class BackupReceiptCode(val wire: String) {
  CREDENTIALS_SKIPPED("credentials_skipped"),
  BEST_EFFORT_FAILED("best_effort_failed"),
  STAGING_RETAINED("staging_retained"),
  ROLLBACK_INCOMPLETE("rollback_incomplete"),
  ENGINE_VERSION_SKEW("engine_version_skew"),
  ENGINE_VERSION_UNKNOWN("engine_version_unknown"),
  UNKNOWN_CODE("unknown-code"),
  ;

  companion object {
    fun fromWire(wire: String): BackupReceiptCode = entries.firstOrNull { it.wire == wire } ?: UNKNOWN_CODE
  }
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
  ) : BackupReceiptSlot {
    /** Warning/error stays prominent until acked or replaced; a clean success never is. */
    val prominent: Boolean get() = !acked && status != BackupReceiptStatus.OK
  }
}

/** Result of a synchronous slot write: failure is named, never silent. */
internal sealed interface BackupReceiptWrite {
  data class Written(val seq: Long) : BackupReceiptWrite

  data object Failed : BackupReceiptWrite
}

/**
 * Durable home for the last create/restore receipt (D2), two fixed slots in the app `oopbot`
 * SharedPreferences. Coded and versioned only: no free text, machine messages, or credential file
 * names; retained paths are bounded and control-stripped. Writes use `commit()` so a terminal
 * receipt survives the process death this store exists for. Not wired to UI yet (next PRs).
 */
internal class BackupReceiptStore(private val prefs: SharedPreferences) {
  fun read(kind: BackupReceiptKind): BackupReceiptSlot {
    val raw = prefs.getString(kind.key, null) ?: return BackupReceiptSlot.Absent
    val json = try {
      JSONObject(raw)
    } catch (_: Exception) {
      return BackupReceiptSlot.Unreadable
    }
    if ((json.opt("v") as? Number)?.toInt() != SCHEMA_VERSION) return BackupReceiptSlot.Unreadable
    val seq = (json.opt("seq") as? Number)?.toLong() ?: 0L
    if (json.optString("state") == STATE_RUNNING) {
      return BackupReceiptSlot.Running(seq, longField(json, "startedAt"), textField(json, "backupName"))
    }
    val status = BackupReceiptStatus.entries.firstOrNull { it.name == json.optString("status") }
      ?: return BackupReceiptSlot.Unreadable
    return BackupReceiptSlot.Terminal(
      seq = seq,
      status = status,
      codes = codesField(json),
      boundState = BackupBoundState.entries.firstOrNull { it.name == json.optString("boundState") },
      skipCount = (json.opt("skipCount") as? Number)?.toInt()?.coerceAtLeast(0),
      retainedPaths = pathsField(json),
      backupName = textField(json, "backupName"),
      engineVersion = textField(json, "engineVersion"),
      apkVersion = textField(json, "apkVersion"),
      finishedAt = longField(json, "finishedAt"),
      acked = json.optBoolean("acked", false),
    )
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
  fun writeTerminal(
    kind: BackupReceiptKind,
    status: BackupReceiptStatus,
    codes: List<BackupReceiptCode>,
    boundState: BackupBoundState?,
    skipCount: Int?,
    retainedPaths: List<String>,
    backupName: String?,
    engineVersion: String?,
    apkVersion: String?,
    finishedAt: Long,
  ): BackupReceiptWrite {
    val seq = nextSeq(kind)
    val json = JSONObject()
      .put("v", SCHEMA_VERSION)
      .put("state", STATE_TERMINAL)
      .put("seq", seq)
      .put("status", status.name)
      .put("codes", JSONArray(codes.map { it.wire }))
      .put("retainedPaths", JSONArray(retainedPaths.mapNotNull(::bounded).take(MAX_RETAINED_PATHS)))
      .put("finishedAt", finishedAt)
      .put("acked", false)
    boundState?.let { json.put("boundState", it.name) }
    skipCount?.let { json.put("skipCount", it.coerceAtLeast(0)) }
    bounded(backupName)?.let { json.put("backupName", it) }
    bounded(engineVersion)?.let { json.put("engineVersion", it) }
    bounded(apkVersion)?.let { json.put("apkVersion", it) }
    return write(kind, json, seq)
  }

  /** Marks the terminal receipt seen without deleting the record; no-op on absent/running/unreadable. */
  fun ack(kind: BackupReceiptKind): BackupReceiptWrite {
    val current = read(kind) as? BackupReceiptSlot.Terminal
      ?: return BackupReceiptWrite.Written(seqOf(kind))
    val raw = prefs.getString(kind.key, null) ?: return BackupReceiptWrite.Failed
    val json = try {
      JSONObject(raw).put("acked", true)
    } catch (_: Exception) {
      return BackupReceiptWrite.Failed
    }
    return write(kind, json, current.seq)
  }

  private fun seqOf(kind: BackupReceiptKind): Long = when (val slot = read(kind)) {
    is BackupReceiptSlot.Running -> slot.seq
    is BackupReceiptSlot.Terminal -> slot.seq
    else -> 0L
  }

  private fun nextSeq(kind: BackupReceiptKind): Long = seqOf(kind) + 1

  private fun write(kind: BackupReceiptKind, json: JSONObject, seq: Long): BackupReceiptWrite =
    if (prefs.edit().putString(kind.key, json.toString()).commit()) {
      BackupReceiptWrite.Written(seq)
    } else {
      BackupReceiptWrite.Failed
    }

  private fun longField(json: JSONObject, name: String): Long = (json.opt(name) as? Number)?.toLong() ?: 0L

  private fun textField(json: JSONObject, name: String): String? = bounded(json.opt(name) as? String)

  private fun codesField(json: JSONObject): List<BackupReceiptCode> {
    val array = json.optJSONArray("codes") ?: return emptyList()
    return (0 until array.length()).map { BackupReceiptCode.fromWire(array.optString(it)) }
  }

  private fun pathsField(json: JSONObject): List<String> {
    val array = json.optJSONArray("retainedPaths") ?: return emptyList()
    return (0 until array.length())
      .mapNotNull { bounded(array.opt(it) as? String) }
      .take(MAX_RETAINED_PATHS)
  }

  companion object {
    const val SCHEMA_VERSION = 1
    const val MAX_RETAINED_PATHS = 16
    const val MAX_TEXT_LENGTH = 256
    private const val STATE_RUNNING = "running"
    private const val STATE_TERMINAL = "terminal"

    /** Bounds stored text: control characters stripped, length capped, blank becomes absent. */
    internal fun bounded(value: String?): String? =
      value?.filterNot { it.isISOControl() }?.trim()?.take(MAX_TEXT_LENGTH)?.ifEmpty { null }
  }
}
