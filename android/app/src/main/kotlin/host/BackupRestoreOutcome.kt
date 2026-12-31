package app.oopbot.host

import org.json.JSONArray
import org.json.JSONObject

/**
 * Coded notes a successful restore carries for its durable receipt: how many known credentials staging
 * skipped, note codes as wire strings (the data layer maps them to its enum; a foreign code degrades
 * there, never verbatim), and retained paths that still exist after a best-effort step failed. An older
 * engine sends none of these fields: empty/null, distinct from a present-but-foreign value, which
 * degrades per-field here (non-string entries dropped, wrong-typed skip count null) instead of crashing
 * or forwarding machine text.
 */
internal data class BackupRestoreOutcome(
  val credentialsSkipped: Int?,
  val receiptCodes: List<String>,
  val retainedPaths: List<String>,
) {
  companion object {
    fun from(data: JSONObject): BackupRestoreOutcome = BackupRestoreOutcome(
      credentialsSkipped = skipCount(data.opt("credentialsSkipped")),
      receiptCodes = strings(data.optJSONArray("receiptCodes")),
      retainedPaths = strings(data.optJSONArray("retainedPaths")),
    )

    /** The host sends the skipped credential names; the receipt records only how many. */
    private fun skipCount(value: Any?): Int? = when (value) {
      is JSONArray -> value.length()
      is Number -> value.takeIf { it is Int || it is Long }?.toInt()?.takeIf { it >= 0 }
      else -> null
    }

    private fun strings(array: JSONArray?): List<String> = array?.let { entries ->
      (0 until minOf(entries.length(), MAX_NOTES)).mapNotNull { entries.opt(it) as? String }
    }.orEmpty()

    private const val MAX_NOTES = 16
  }
}
