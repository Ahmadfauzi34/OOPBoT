package app.oopbot.data

import app.oopbot.host.BackupRestoreOutcome
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class BackupReceiptBatchATest {
  @Test
  fun wireNonArrayAndForeignCollapseAreNamed() {
    // A-04/A-17: present non-array codes/retained named; absent/null retained clean.
    val nonArray = BackupRestoreOutcome.from(
      JSONObject().put("receiptCodes", "best_effort_failed").put("retainedPaths", "/tmp/kept"),
    )
    assertEquals(listOf("retained_truncated", "codes_truncated"), nonArray.receiptCodes)
    assertTrue(nonArray.retainedPaths.isEmpty())
    val nullRetained = BackupRestoreOutcome.from(JSONObject().put("retainedPaths", JSONObject.NULL))
    assertTrue(nullRetained.receiptCodes.isEmpty())
    // A-06: more than one distinct foreign code collapsing is named.
    val foreign = BackupRestoreOutcome.from(
      JSONObject().put("receiptCodes", JSONArray(listOf("future_a", "future_b"))),
    )
    assertEquals(listOf("future_a", "future_b", "codes_truncated"), foreign.receiptCodes)
    val oneForeign = BackupRestoreOutcome.from(
      JSONObject().put("receiptCodes", JSONArray(listOf("future_a"))),
    )
    assertEquals(listOf("future_a"), oneForeign.receiptCodes)
  }

  @Test
  fun wireRetainedBlankOverlongControlDropNamed() {
    // A-16: blank/over-long/control retained entries drop named at the wire seam.
    val outcome = BackupRestoreOutcome.from(
      JSONObject().put(
        "retainedPaths",
        JSONArray().put("/tmp/kept").put("  ").put("/" + "a".repeat(300)).put("/tmp/a\u0001b"),
      ),
    )
    assertEquals(listOf("/tmp/kept", "/tmp/ab"), outcome.retainedPaths)
    assertEquals(listOf("retained_truncated"), outcome.receiptCodes)
  }

  @Test
  fun skipCountsDegradeInvalidNamesAndCounts() {
    // A-24/A-26: duplicate/blank/non-string/lossy names and Double/negative counts degrade.
    val names = BackupRestoreOutcome.from(
      JSONObject().put(
        "credentialsSkipped",
        JSONArray().put("auth.json").put("auth.json").put("").put(42).put("bad\uFFFDname"),
      ),
    )
    assertEquals(1, names.credentialsSkipped)
    assertTrue("SKIP_COUNT" in names.degradedFields)
    for (bad in listOf<Any>(-1, 2.5, 2.0, 3_000_000_000L, "2")) {
      val outcome = BackupRestoreOutcome.from(JSONObject().put("credentialsSkippedCount", bad))
      assertNull(outcome.credentialsSkipped)
      assertTrue("SKIP_COUNT" in outcome.degradedFields)
    }
    // Capped names with a whole count past the cap stay clean.
    val capped = BackupRestoreOutcome.from(
      JSONObject()
        .put("credentialsSkipped", JSONArray((0 until 16).map { "skip-$it" }))
        .put("credentialsSkippedCount", 20),
    )
    assertEquals(20, capped.credentialsSkipped)
    assertTrue(capped.degradedFields.isEmpty())
  }

  @Test
  fun corruptNonJsonLinksCountsReachReceipt() {
    // A-29/D-R1: corrupt coded WARNING, non-JSON/links counts without a code.
    val outcome = BackupRestoreOutcome.from(
      JSONObject()
        .put("corruptConfigSkipped", JSONArray(listOf("system/a.json", "system/b.json")))
        .put("nonJsonConfigSkipped", JSONArray(listOf("system/c.toml")))
        .put("skippedLinks", JSONArray(listOf("workspace/link"))),
    )
    assertEquals(2, outcome.corruptConfigSkipped)
    assertEquals(listOf("corrupt_config_skipped"), outcome.receiptCodes)
    val terminal = receiptTerminal(
      BackupReceiptStatus.OK,
      "backup-1.tar.gz",
      1_000L,
      wireCodes = outcome.receiptCodes,
      corruptConfigCount = outcome.corruptConfigSkipped,
      nonJsonConfigCount = outcome.nonJsonConfigSkipped,
      skippedLinksCount = outcome.skippedLinks,
      degradedFields = wireDegradedFields(outcome.degradedFields),
    )
    assertEquals(BackupReceiptStatus.WARNING, terminal.status)
    assertEquals(listOf(BackupReceiptCode.CORRUPT_CONFIG_SKIPPED), terminal.codes)
    assertEquals(1, terminal.nonJsonConfigCount)
    assertEquals(1, terminal.skippedLinksCount)
    // Counts survive the store round-trip.
    val prefs = InMemorySharedPreferences()
    val store = BackupReceiptStore(prefs)
    store.writeTerminal(BackupReceiptKind.RESTORE, terminal)
    val read = store.read(BackupReceiptKind.RESTORE) as BackupReceiptSlot.Terminal
    assertEquals(2, read.corruptConfigCount)
    assertEquals(1, read.nonJsonConfigCount)
    assertEquals(1, read.skippedLinksCount)
  }

  @Test
  fun readBackForeignCollapseOneUnknownDegraded() {
    // A-10: exactly 16 distinct foreign stored codes collapse to one UNKNOWN_CODE degraded.
    val foreign = (0 until 16).joinToString(",") { "\"future_$it\"" }
    val slot = BackupReceiptStore(
      InMemorySharedPreferences(
        mapOf(
          BackupReceiptKind.RESTORE.key to
            "{\"v\":1,\"state\":\"terminal\",\"seq\":1,\"status\":\"WARNING\"," +
            "\"codes\":[$foreign],\"finishedAt\":1}",
        ),
      ),
    ).read(BackupReceiptKind.RESTORE) as BackupReceiptSlot.Terminal
    assertEquals(listOf(BackupReceiptCode.UNKNOWN_CODE), slot.codes)
    assertTrue(BackupReceiptField.CODES in slot.degradedFields)
    assertTrue(slot.prominent)
  }

  @Test
  fun migrationCountInvalidDropsNamedNullClean() {
    // Formal #104: negative/wrong-typed migration count named; null/absent clean.
    val negative = BackupRestoreOutcome.from(JSONObject().put("migrationCount", -2))
    assertNull(negative.migrationCount)
    assertTrue("MIGRATION_COUNT" in negative.degradedFields)
    val nul = BackupRestoreOutcome.from(JSONObject().put("migrationCount", JSONObject.NULL))
    assertNull(nul.migrationCount)
    assertTrue(nul.degradedFields.isEmpty())
  }

  @Test
  fun minimalRetainedTailAndInvalidNamed() {
    // Formal #104 list seam: minimal retained tail/invalid entries drop named.
    val minimal = minimalCancelledTerminal(
      "backup-1.tar.gz",
      listOf("rollback_incomplete"),
      (0..16).map { "/tmp/kept-$it" } + listOf("  "),
      skipCount = 1,
      engineVersion = "0.5.49",
    )
    assertEquals(16, minimal.retainedPaths.size)
    assertTrue(BackupReceiptCode.RETAINED_TRUNCATED in minimal.codes)
    assertTrue(BackupReceiptField.RETAINED_PATHS in minimal.degradedFields)
  }
}
