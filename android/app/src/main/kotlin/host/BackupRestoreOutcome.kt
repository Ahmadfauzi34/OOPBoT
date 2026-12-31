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

    /** The host sends the skipped credential names; the receipt records only how many string names. */
    private fun skipCount(value: Any?): Int? = when (value) {
      is JSONArray -> (0 until value.length()).count { value.opt(it) is String }
      is Number -> value.toLongExact()?.takeIf { it in 0..Int.MAX_VALUE.toLong() }?.toInt()
      else -> null
    }

    /** Integral JSON numbers only; overflow and fractions degrade to null, never wrap. */
    private fun Number.toLongExact(): Long? = when (this) {
      is Int, is Long, is Short, is Byte -> toLong()

      is Double -> takeIf {
        it.isFinite() && it % 1.0 == 0.0 &&
          it >= Long.MIN_VALUE.toDouble() && it <= Long.MAX_VALUE.toDouble()
      }?.toLong()

      else -> null
    }

    /** Filter before cap (formal #86): a valid code behind foreign entries is never lost. */
    private fun strings(array: JSONArray?): List<String> = array?.let { entries ->
      (0 until entries.length()).asSequence()
        .mapNotNull { entries.opt(it) as? String }
        .take(MAX_NOTES)
        .toList()
    }.orEmpty()

    private const val MAX_NOTES = 16
  }
}
