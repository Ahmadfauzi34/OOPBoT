package app.oopbot.host

import org.json.JSONArray
import org.json.JSONObject

/**
 * Coded notes a backup operation carries for its durable receipt: skip counts (names never
 * cross), note codes as wire strings, retained paths still existing, and degraded field names
 * for every drop/collapse/cut this seam sees. An older engine sends none of these fields:
 * empty/null clean, distinct from a present-but-foreign value, which degrades by name here
 * instead of crashing or forwarding machine text.
 */
internal data class BackupCreateOutcome(
  val info: BackupInfo,
  val credentialsSkipped: Int?,
  val receiptCodes: List<String> = emptyList(),
  val migrationCount: Int? = null,
  val corruptConfigSkipped: Int? = null,
  val nonJsonConfigSkipped: Int? = null,
  val skippedLinks: Int? = null,
  val degradedFields: Set<String> = emptySet(),
)

internal data class BackupRestoreOutcome(
  val credentialsSkipped: Int?,
  val receiptCodes: List<String>,
  val retainedPaths: List<String>,
  val migrationCount: Int? = null,
  /** Machine landed-warning for the outcome only; never enters the receipt. */
  val landedWarning: String? = null,
  val corruptConfigSkipped: Int? = null,
  val nonJsonConfigSkipped: Int? = null,
  val skippedLinks: Int? = null,
  val degradedFields: Set<String> = emptySet(),
) {
  companion object {
    /** Create success data: the new backup plus its skip counts, same seam as restore. */
    fun createFrom(data: JSONObject): BackupCreateOutcome {
      val degraded = mutableSetOf<String>()
      val corrupt = countList(
        data,
        "corruptConfigExcluded",
        "corruptConfigSkippedCount",
        "CORRUPT_CONFIG_COUNT",
        degraded,
      )
      return BackupCreateOutcome(
        info = BackupInfo.from(data.getJSONObject("backup")),
        credentialsSkipped = countList(
          data,
          "skippedCredentials",
          "skippedCredentialsCount",
          "SKIP_COUNT",
          degraded,
        ),
        receiptCodes = codes(data, corrupt),
        migrationCount = countValue(data, "migrationCount", "MIGRATION_COUNT", degraded),
        corruptConfigSkipped = corrupt,
        nonJsonConfigSkipped = countList(
          data,
          "nonJsonConfigExcluded",
          "nonJsonConfigSkippedCount",
          "NON_JSON_CONFIG_COUNT",
          degraded,
        ),
        skippedLinks = countList(
          data,
          "skippedLinks",
          "skippedLinksCount",
          "SKIPPED_LINKS_COUNT",
          degraded,
        ),
        degradedFields = degraded,
      )
    }

    fun from(data: JSONObject): BackupRestoreOutcome {
      val degraded = mutableSetOf<String>()
      val (retained, retainedTruncated) = retainedPaths(data)
      val corrupt = countList(
        data,
        "corruptConfigSkipped",
        "corruptConfigSkippedCount",
        "CORRUPT_CONFIG_COUNT",
        degraded,
      )
      val forced = listOfNotNull(
        BackupReceiptWireCodes.RETAINED_TRUNCATED.takeIf { retainedTruncated },
      )
      return BackupRestoreOutcome(
        credentialsSkipped = countList(
          data,
          "credentialsSkipped",
          "credentialsSkippedCount",
          "SKIP_COUNT",
          degraded,
        ),
        receiptCodes = codes(data, corrupt, forced),
        retainedPaths = retained,
        migrationCount = countValue(data, "migrationCount", "MIGRATION_COUNT", degraded),
        landedWarning = (data.opt("landedWarning") as? String)?.takeIf { it.isNotBlank() },
        corruptConfigSkipped = corrupt,
        nonJsonConfigSkipped = countList(
          data,
          "nonJsonConfigSkipped",
          "nonJsonConfigSkippedCount",
          "NON_JSON_CONFIG_COUNT",
          degraded,
        ),
        skippedLinks = countList(
          data,
          "skippedLinks",
          "skippedLinksCount",
          "SKIPPED_LINKS_COUNT",
          degraded,
        ),
        degradedFields = degraded,
      )
    }

    // Count from the count field when present, else distinct valid names; every
    // invalid, duplicate, blank, over-long, or lossy name degrades by field name.
    private fun countList(
      data: JSONObject,
      arrayField: String,
      countField: String,
      degradedName: String,
      degraded: MutableSet<String>,
    ): Int? {
      var arrayCount: Int? = null
      var arraySize = 0
      if (data.has(arrayField) && !data.isNull(arrayField)) {
        val raw = data.opt(arrayField)
        val array = raw as? JSONArray
        if (raw is Number) {
          // Older engines sent the count itself in the list field.
          arrayCount = countValue(data, arrayField, degradedName, degraded)
        } else if (array == null) {
          degraded += degradedName
        } else {
          arraySize = array.length()
          val names = (0 until arraySize).map { array.opt(it) }
          val valid = names.filterIsInstance<String>()
            .filter { it.isNotBlank() && it.length <= MAX_TEXT && '\uFFFD' !in it }
          if (valid.size != names.size || valid.distinct().size != valid.size) degraded += degradedName
          arrayCount = valid.distinct().size
        }
      }
      val count = countValue(data, countField, degradedName, degraded)
      if (count != null && arrayCount != null &&
        (count < arrayCount || (count > arrayCount && arraySize < MAX_NOTES))
      ) {
        degraded += degradedName
      }
      return listOfNotNull(count, arrayCount).maxOrNull()
    }

    // Present invalid count degrades by name; absent/null stays clean (older engine).
    private fun countValue(data: JSONObject, field: String, degradedName: String, degraded: MutableSet<String>): Int? {
      if (!data.has(field) || data.isNull(field)) return null
      val value = data.opt(field)
      val count = (value as? Number)
        ?.takeIf { it is Int || it is Long || it is Short || it is Byte }
        ?.toLong()?.takeIf { it in 0..Int.MAX_VALUE.toLong() }?.toInt()
      if (count == null) degraded += degradedName
      return count
    }

    // Distinct before cap; a cut tail or dropped entry is named, never silent.
    private fun retainedPaths(data: JSONObject): Pair<List<String>, Boolean> {
      if (!data.has("retainedPaths") || data.isNull("retainedPaths")) return emptyList<String>() to false
      val array = data.opt("retainedPaths") as? JSONArray
        ?: return emptyList<String>() to true
      val raw = (0 until array.length()).map { array.opt(it) }
      val cleaned = raw.filterIsInstance<String>().mapNotNull { value ->
        value.filterNot { it.isISOControl() }.trim()
          .takeIf { it.isNotEmpty() && it.length <= MAX_TEXT }
      }
      val all = cleaned.distinct()
      val dropped = raw.size != all.size ||
        raw.filterIsInstance<String>().any { it.filterNot { c -> c.isISOControl() }.trim() != it }
      return all.take(MAX_NOTES) to (all.size > MAX_NOTES || dropped)
    }

    private fun codes(data: JSONObject, corrupt: Int?, forced: List<String> = emptyList()): List<String> {
      val present = data.has("receiptCodes")
      val array = data.opt("receiptCodes") as? JSONArray
      val raw = array?.let { entries -> (0 until entries.length()).map { entries.opt(it) } }.orEmpty()
      val strings = raw.filterIsInstance<String>().distinct()
      val extra = forced + listOfNotNull(
        BackupReceiptWireCodes.CORRUPT_CONFIG_SKIPPED.takeIf { (corrupt ?: 0) > 0 },
      )
      val all = (strings + extra).distinct()
      val (known, foreign) = all.partition { it in KNOWN_CODES }
      val kept = (known + foreign).take(MAX_NOTES)
      // Non-array, duplicates, non-strings, foreign collapse, and a cut tail degrade by name.
      val degraded = (present && array == null) ||
        raw.size != strings.size || kept.size < all.size || foreign.size > 1
      return if (degraded && BackupReceiptWireCodes.CODES_TRUNCATED !in kept) {
        kept.take(MAX_NOTES - 1) + BackupReceiptWireCodes.CODES_TRUNCATED
      } else {
        kept
      }
    }

    private const val MAX_NOTES = 16
    private const val MAX_TEXT = 256

    // One vocabulary definition; the data enum reads the same constants.
    internal val KNOWN_CODES = BackupReceiptWireCodes.KNOWN
  }
}
