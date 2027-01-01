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
internal data class BackupCreateOutcome(
  val info: BackupInfo,
  val credentialsSkipped: Int?,
  val receiptCodes: List<String> = emptyList(),
  val migrationCount: Int? = null,
)

internal data class BackupRestoreOutcome(
  val credentialsSkipped: Int?,
  val receiptCodes: List<String>,
  val retainedPaths: List<String>,
  val migrationCount: Int? = null,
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
      receiptCodes = codes(data.optJSONArray("receiptCodes"), emptyList()),
      migrationCount = countValue(data.opt("migrationCount")),
    )

    fun from(data: JSONObject): BackupRestoreOutcome {
      val (retained, retainedTruncated) = retainedPaths(data.optJSONArray("retainedPaths"))
      return BackupRestoreOutcome(
        credentialsSkipped = skipCount(data.opt("credentialsSkipped")),
        receiptCodes = codes(
          data.optJSONArray("receiptCodes"),
          if (retainedTruncated) listOf(BackupReceiptWireCodes.RETAINED_TRUNCATED) else emptyList(),
        ),
        retainedPaths = retained,
        migrationCount = countValue(data.opt("migrationCount")),
        landedWarning = (data.opt("landedWarning") as? String)?.takeIf { it.isNotBlank() },
      )
    }

    /** The host sends the skipped credential names; the receipt records only how many string names. */
    private fun skipCount(value: Any?): Int? = when (value) {
      is JSONArray -> (0 until value.length()).count { value.opt(it) is String }
      is Number -> value.toLongExact()?.takeIf { it in 0..Int.MAX_VALUE.toLong() }?.toInt()
      else -> null
    }

    /** Migration errors plus quarantined, count only; entry names never cross. */
    private fun countValue(value: Any?): Int? =
      (value as? Number)?.toLongExact()?.takeIf { it in 0..Int.MAX_VALUE.toLong() }?.toInt()

    /** Integral JSON numbers only; overflow and fractions degrade to null, never wrap. */
    private fun Number.toLongExact(): Long? = when (this) {
      is Int, is Long, is Short, is Byte -> toLong()

      is Double -> takeIf {
        it.isFinite() && it % 1.0 == 0.0 &&
          it >= Long.MIN_VALUE.toDouble() && it <= Long.MAX_VALUE.toDouble()
      }?.toLong()

      else -> null
    }

    // Distinct before cap; a cut tail or dropped entry is named, never silent.
    private fun retainedPaths(array: JSONArray?): Pair<List<String>, Boolean> {
      val raw = array?.let { entries -> (0 until entries.length()).map { entries.opt(it) } }.orEmpty()
      val all = raw.filterIsInstance<String>().distinct()
      return all.take(MAX_NOTES) to (all.size > MAX_NOTES || raw.size != all.size)
    }

    private fun codes(array: JSONArray?, forced: List<String>): List<String> {
      val raw = array?.let { entries -> (0 until entries.length()).map { entries.opt(it) } }.orEmpty()
      val all = (raw.filterIsInstance<String>().distinct() + forced).distinct()
      val (known, foreign) = all.partition { it in KNOWN_CODES }
      val kept = (known + foreign).take(MAX_NOTES)
      // Duplicates, non-strings, and a cut tail degrade by name, not as a clean fit.
      val degraded = raw.size != raw.filterIsInstance<String>().distinct().size || kept.size < all.size
      return if (degraded && BackupReceiptWireCodes.CODES_TRUNCATED !in kept) {
        kept.take(MAX_NOTES - 1) + BackupReceiptWireCodes.CODES_TRUNCATED
      } else {
        kept
      }
    }

    private const val MAX_NOTES = 16

    // One vocabulary definition; the data enum reads the same constants.
    internal val KNOWN_CODES = BackupReceiptWireCodes.KNOWN
  }
}
