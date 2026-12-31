package app.oopbot.host

import org.json.JSONArray
import org.json.JSONObject

/**
 * Coded notes a backup operation carries for its durable receipt: how many known credentials were
 * skipped, note codes as wire strings (the data layer maps them to its enum; a foreign code degrades
 * there, never verbatim), and retained paths that still exist after a best-effort/rollback/cleanup
 * step failed. An older engine sends none of these fields: empty/null, distinct from a
 * present-but-foreign value, which degrades per-field here (non-string entries dropped, wrong-typed
 * skip count null) instead of crashing or forwarding machine text. A created backup's outcome
 * carries the new backup plus its skipped count; an older engine records null, not zero.
 */
internal data class BackupCreateOutcome(val info: BackupInfo, val credentialsSkipped: Int?)

internal data class BackupRestoreOutcome(
  val credentialsSkipped: Int?,
  val receiptCodes: List<String>,
  val retainedPaths: List<String>,
  /**
   * Machine message when the restore landed but preserve put-back or cleanup then failed (formal
   * #90 candidates): the outcome reads Failed with it, while the receipt stays coded WARNING and
   * never carries this text. Absent on a clean landing and from an older engine; a blank or
   * wrong-typed value degrades to null.
   */
  val landedWarning: String? = null,
) {
  companion object {
    /** Create success data: the new backup plus its skipped-credential count, same seam as restore. */
    fun createFrom(data: JSONObject): BackupCreateOutcome = BackupCreateOutcome(
      info = BackupInfo.from(data.getJSONObject("backup")),
      credentialsSkipped = skipCount(data.opt("skippedCredentials")),
    )

    fun from(data: JSONObject): BackupRestoreOutcome = BackupRestoreOutcome(
      credentialsSkipped = skipCount(data.opt("credentialsSkipped")),
      receiptCodes = strings(data.optJSONArray("receiptCodes")),
      retainedPaths = strings(data.optJSONArray("retainedPaths")),
      landedWarning = (data.opt("landedWarning") as? String)?.takeIf { it.isNotBlank() },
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

    /**
     * Filter and distinct before cap (formal #86, audit #226): a valid code behind non-string or
     * repeated foreign entries is never lost. Bound: 16 distinct foreign strings still fill the cap
     * and bury a later specific code; those foreign codes degrade to UNKNOWN_CODE downstream, so the
     * receipt still reads WARNING, just without naming the buried code.
     */
    private fun strings(array: JSONArray?): List<String> = array?.let { entries ->
      (0 until entries.length()).asSequence()
        .mapNotNull { entries.opt(it) as? String }
        .distinct()
        .take(MAX_NOTES)
        .toList()
    }.orEmpty()

    private const val MAX_NOTES = 16
  }
}
