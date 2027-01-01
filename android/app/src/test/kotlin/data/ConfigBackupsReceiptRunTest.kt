package app.oopbot.data

import android.content.SharedPreferences
import app.oopbot.host.BackupCredentialsBoundState
import app.oopbot.host.BackupInfo
import app.oopbot.host.BackupRestoreOutcome
import app.oopbot.host.EngineVersionReport
import app.oopbot.host.EngineVersionState
import app.oopbot.host.HostRejected
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Audit #240 grid: cancellation, Throwable, refused marker, and throwing store cells. */
class ConfigBackupsReceiptRunTest {
  private val match = EngineVersionReport(EngineVersionState.MATCH, "0.5.49", "0.5.49")
  private val older = EngineVersionReport(EngineVersionState.SKEW_OLDER, "0.5.48", "0.5.49")

  private fun info() = BackupInfo(
    name = "backup-1.tar.gz",
    size = 42,
    createdAt = 1_000L,
    oopbotVersion = "0.5.49",
    error = null,
    credentialsBoundState = BackupCredentialsBoundState.KNOWN,
  )

  @Test
  fun accountRefreshCancellationKeepsCollectedEmptyNamesGeneric() = runBlocking {
    // Audit #240 L1/L2: later-producer cancellation keeps earlier failures, coded in state.
    val setErrors = mutableListOf<String?>()
    val collected = try {
      collectAccountRefreshFailures(
        auth = { throw IllegalStateException("auth dead") },
        engines = { throw CancellationException("cancelled") },
        setError = { setErrors += it.joined },
      )
      null
    } catch (cancelled: RefreshCancelledException) {
      cancelled.collected
    }
    assertEquals("auth dead; refresh failed", collected)
    assertEquals(listOf("auth dead; refresh failed"), setErrors)
    // Empty-collected cancellation names the generic; no stale error survives (D-R3).
    setErrors.clear()
    val empty = try {
      collectAccountRefreshFailures(
        auth = {},
        engines = { throw CancellationException("cancelled") },
        setError = { setErrors += it.joined },
      )
      null
    } catch (cancelled: RefreshCancelledException) {
      cancelled.collected
    }
    assertEquals("refresh failed", empty)
    assertEquals(listOf("refresh failed"), setErrors)
  }

  @Test
  fun restoreRefreshCancellationKeepsAccountsFailure() = runBlocking {
    // Audit #240 L1: sessions cancellation after accounts failure keeps both, coded terminal.
    var cancelledFailure: String? = null
    var rethrown = false
    try {
      collectRestoreRefreshFailures(
        accounts = { "auth dead" },
        sessions = { throw CancellationException("cancelled") },
        onCancelled = { cancelledFailure = it },
      )
    } catch (_: CancellationException) {
      rethrown = true
    }
    assertTrue(rethrown)
    assertEquals("auth dead; refresh failed", cancelledFailure)
    // Accounts cancellation carries its collected failures; sessions never runs.
    cancelledFailure = null
    var sessionsRan = false
    try {
      collectRestoreRefreshFailures(
        accounts = { throw RefreshCancelledException("auth dead; refresh failed") },
        sessions = { sessionsRan = true },
        onCancelled = { cancelledFailure = it },
      )
    } catch (_: CancellationException) {
      rethrown = true
    }
    assertFalse(sessionsRan)
    assertEquals("auth dead; refresh failed", cancelledFailure)
    // Nothing collected: the generic name still codes the terminal.
    cancelledFailure = null
    try {
      collectRestoreRefreshFailures(
        accounts = { null },
        sessions = { throw CancellationException("cancelled") },
        onCancelled = { cancelledFailure = it },
      )
    } catch (_: CancellationException) {
      rethrown = true
    }
    assertEquals("refresh failed", cancelledFailure)
  }

  @Test
  fun throwableWorkLandsErrorTerminalAndRethrows() = runBlocking {
    // Audit #240 L1: an Error in work records ERROR instead of leaving the running marker.
    val recorder = BackupReceiptRecorder(BackupReceiptStore(InMemorySharedPreferences())) { 1_000L }
    var rethrown = false
    try {
      runBackupReceiptOperation(recorder, BackupReceiptKind.CREATE, null, pendingTerminal = { null }) {
        throw AssertionError("boom")
      }
    } catch (_: AssertionError) {
      rethrown = true
    }
    assertTrue(rethrown)
    val create = recorder.receipts.value.create as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.ERROR, create.status)
    assertTrue(recorder.receipts.value.writeFailed.isEmpty())
  }

  @Test
  fun cancelledWorkRecordsPendingTerminal() = runBlocking {
    val recorder = BackupReceiptRecorder(BackupReceiptStore(InMemorySharedPreferences())) { 1_000L }
    val pending = receiptTerminal(
      BackupReceiptStatus.WARNING,
      "backup-1.tar.gz",
      2_000L,
      match,
      extraCodes = listOf(BackupReceiptCode.REFRESH_FAILED),
    )
    var rethrown = false
    try {
      runBackupReceiptOperation(
        recorder,
        BackupReceiptKind.RESTORE,
        "backup-1.tar.gz",
        pendingTerminal = { pending },
      ) { throw CancellationException("cancelled") }
    } catch (_: CancellationException) {
      rethrown = true
    }
    assertTrue(rethrown)
    val restore = recorder.receipts.value.restore as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.WARNING, restore.status)
    assertEquals(listOf(BackupReceiptCode.REFRESH_FAILED), restore.codes)
  }

  @Test
  fun refusedMarkerRunsNoWorkLandsErrorTransientClearsWriteFailed() = runBlocking {
    // Audit #240 L1: refused marker at run level; transient refusal then clean terminal
    // replaces the old receipt and clears writeFailed, persistent refusal stays named.
    val prefs = RefusingSharedPreferences(refuseAll = false)
    prefs.refuseNextCommits = 1
    val recorder = BackupReceiptRecorder(BackupReceiptStore(prefs)) { 1_000L }
    var ran = false
    val outcome = runBackupReceiptOperation(
      recorder,
      BackupReceiptKind.CREATE,
      null,
      pendingTerminal = { null },
    ) {
      ran = true
      BackupOutcome.Created to info().receiptTerminal(2_000L, match)
    }
    assertFalse(ran)
    assertEquals(BackupOutcome.Failed(null), outcome)
    val create = recorder.receipts.value.create as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.ERROR, create.status)
    assertTrue(recorder.receipts.value.writeFailed.isEmpty())

    val refusing = BackupReceiptRecorder(BackupReceiptStore(RefusingSharedPreferences())) { 1_000L }
    val refusedOutcome = runBackupReceiptOperation(
      refusing,
      BackupReceiptKind.CREATE,
      null,
      pendingTerminal = { null },
    ) { BackupOutcome.Created to info().receiptTerminal(2_000L, match) }
    assertEquals(BackupOutcome.Failed(null), refusedOutcome)
    val snapshot = refusing.receipts.value.create as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.ERROR, snapshot.status)
    assertEquals(setOf(BackupReceiptKind.CREATE), refusing.receipts.value.writeFailed)
  }

  @Test
  fun throwingStoreWriteNamesWriteFailedKeepsSnapshot() {
    // Audit #240 L1: throwing store writes degrade named at marker, terminal, and ack.
    val prefs = RefusingSharedPreferences(refuseAll = false)
    prefs.throwOnCommit = true
    val recorder = BackupReceiptRecorder(BackupReceiptStore(prefs)) { 1_000L }
    assertFalse(recorder.markRunning(BackupReceiptKind.CREATE, null))
    assertEquals(BackupReceiptSlot.Absent, recorder.receipts.value.create)
    assertEquals(setOf(BackupReceiptKind.CREATE), recorder.receipts.value.writeFailed)
    recorder.writeTerminal(
      BackupReceiptKind.CREATE,
      info().receiptTerminal(2_000L, match),
    )
    val ok = recorder.receipts.value.create as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.OK, ok.status)
    assertFalse(ok.prominent)
    assertEquals(setOf(BackupReceiptKind.CREATE), recorder.receipts.value.writeFailed)

    prefs.throwOnCommit = false
    recorder.writeTerminal(
      BackupReceiptKind.RESTORE,
      receiptTerminal(BackupReceiptStatus.ERROR, "backup-1.tar.gz", 3_000L),
    )
    prefs.throwOnCommit = true
    recorder.ack(BackupReceiptKind.RESTORE)
    val restore = recorder.receipts.value.restore as BackupReceiptSlot.Terminal
    assertTrue(restore.prominent)
    assertFalse(restore.acked)
    // Create stays named: the other slot's clean write does not clear it.
    assertEquals(
      setOf(BackupReceiptKind.CREATE, BackupReceiptKind.RESTORE),
      recorder.receipts.value.writeFailed,
    )
  }

  @Test
  fun errorProducerCodedAndThrowingCallbacksKeepCancellation() = runBlocking {
    // Formal #101: an Error producer codes like any failure, joined not replacing.
    val accountError = collectAccountRefreshFailures(
      auth = { throw AssertionError("auth error") },
      engines = {},
      setError = {},
    )
    assertEquals("auth error", accountError)
    val joined = collectRestoreRefreshFailures(
      accounts = { "auth dead" },
      sessions = { throw AssertionError("sessions error") },
      onCancelled = {},
    )
    assertEquals("auth dead; sessions error", joined)
    val accountsError = collectRestoreRefreshFailures(
      accounts = { throw AssertionError("accounts error") },
      sessions = {},
      onCancelled = {},
    )
    assertEquals("accounts error", accountsError)
    // Audit #241 L1: the engines twin catch codes an Error and joins the auth failure.
    val enginesError = collectAccountRefreshFailures(
      auth = { throw IllegalStateException("auth dead") },
      engines = { throw AssertionError("engines error") },
      setError = {},
    )
    assertEquals("auth dead; engines error", enginesError)
    // Throwing setError on the non-cancellation path still returns the collected failure.
    val setErrorDead = collectAccountRefreshFailures(
      auth = { throw IllegalStateException("auth dead") },
      engines = {},
      setError = { throw AssertionError("state dead") },
    )
    assertEquals("auth dead", setErrorDead)
    // Throwing setError/onCancelled must not replace the cancellation.
    var cancelled: String? = null
    try {
      collectAccountRefreshFailures(
        auth = { throw IllegalStateException("auth dead") },
        engines = { throw CancellationException("cancelled") },
        setError = { throw AssertionError("state dead") },
      )
    } catch (failure: RefreshCancelledException) {
      cancelled = failure.collected
    }
    assertEquals("auth dead; refresh failed", cancelled)
    var rethrown = false
    try {
      collectRestoreRefreshFailures(
        accounts = { "auth dead" },
        sessions = { throw CancellationException("cancelled") },
        onCancelled = { throw AssertionError("callback dead") },
      )
    } catch (_: CancellationException) {
      rethrown = true
    }
    assertTrue(rethrown)
  }

  @Test
  fun throwingPendingLookupStillLandsTerminal() = runBlocking {
    // Formal #101: recording itself throwing lands ERROR, not the running marker.
    val recorder = BackupReceiptRecorder(null) { 1_000L }
    val outcome = runBackupReceiptOperation(
      recorder,
      BackupReceiptKind.RESTORE,
      "backup-1.tar.gz",
      pendingTerminal = { throw AssertionError("pending dead") },
    ) { throw IllegalStateException("work dead") }
    assertEquals(BackupOutcome.Failed("work dead"), outcome)
    val slot = recorder.receipts.value.restore as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.ERROR, slot.status)
    // Pending-lookup throw lands clean: writeFailed is not named (audit #241 wording).
    assertTrue(recorder.receipts.value.writeFailed.isEmpty())
  }

  @Test
  fun recordingThrowCellsLandOrNameWriteFailed() = runBlocking {
    // Audit #241 L1: cleaning, failure-build, writeTerminal, and cancelled-fallback cells.
    val cleanDead = BackupReceiptRecorder(null, clean = { throw AssertionError("clean dead") }) { 1_000L }
    cleanDead.markRunning(BackupReceiptKind.CREATE, null)
    cleanDead.writeTerminal(BackupReceiptKind.CREATE, info().receiptTerminal(2_000L, match))
    val cleaned = cleanDead.receipts.value.create as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.ERROR, cleaned.status)
    assertTrue(cleaned.codes.isEmpty())
    assertEquals(setOf(BackupReceiptKind.CREATE), cleanDead.receipts.value.writeFailed)

    val buildDead = BackupReceiptRecorder(null) { 1_000L }
    buildDead.markRunning(BackupReceiptKind.RESTORE, "backup-1.tar.gz")
    recordFailure(
      buildDead,
      BackupReceiptKind.RESTORE,
      "backup-1.tar.gz",
      HostRejected("restore_failed", "dead"),
      pendingTerminal = { null },
      buildFailure = { name, at, rejected ->
        if (rejected != null) throw AssertionError("build dead")
        failureTerminal(name, at, null)
      },
    )
    val built = buildDead.receipts.value.restore as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.ERROR, built.status)
    assertTrue(buildDead.receipts.value.writeFailed.isEmpty())

    val writeDead = BackupReceiptRecorder(null) { 1_000L }
    writeDead.markRunning(BackupReceiptKind.CREATE, null)
    recordFailure(
      writeDead,
      BackupReceiptKind.CREATE,
      null,
      null,
      pendingTerminal = { null },
      writeTerminal = { throw AssertionError("write dead") },
    )
    assertTrue(writeDead.receipts.value.create is BackupReceiptSlot.Running)
    assertEquals(setOf(BackupReceiptKind.CREATE), writeDead.receipts.value.writeFailed)

    val fallback = receiptTerminal(
      BackupReceiptStatus.WARNING,
      "backup-1.tar.gz",
      2_000L,
      match,
      extraCodes = listOf(BackupReceiptCode.REFRESH_FAILED),
    )
    val kept = pendingCancelledTerminal(
      fallback = { fallback },
      full = { throw AssertionError("full build dead") },
      minimal = fallback,
    )
    assertEquals(fallback, kept)
    val full = receiptTerminal(BackupReceiptStatus.OK, "backup-1.tar.gz", 3_000L, match)
    assertEquals(
      full,
      pendingCancelledTerminal(fallback = { fallback }, full = { full }, minimal = fallback),
    )
  }

  @Test
  fun pendingAndFailureBuildsAreTotal() = runBlocking {
    // Formal #102: both pending builds throwing still leaves a coded WARNING pending.
    val full = receiptTerminal(BackupReceiptStatus.OK, "backup-1.tar.gz", 3_000L, match)
    assertEquals(
      full,
      pendingCancelledTerminal(
        fallback = { throw AssertionError("fallback dead") },
        full = { full },
        minimal = full,
      ),
    )
    val minimal = pendingCancelledTerminal(
      fallback = { throw AssertionError("fallback dead") },
      full = { throw AssertionError("full dead") },
      minimal = minimalCancelledTerminal(
        "backup-1.tar.gz",
        listOf("rollback_incomplete"),
        listOf("/home/.oopbot.old-1"),
        2,
        "0.5.49",
      ),
    )
    assertEquals(BackupReceiptStatus.WARNING, minimal.status)
    assertEquals(
      listOf(BackupReceiptCode.ROLLBACK_INCOMPLETE, BackupReceiptCode.REFRESH_FAILED),
      minimal.codes,
    )
    assertEquals("backup-1.tar.gz", minimal.backupName)
    assertEquals(listOf("/home/.oopbot.old-1"), minimal.retainedPaths)
    assertEquals(2, minimal.skipCount)
    assertEquals("0.5.49", minimal.engineVersion)
    // Failure build throwing twice lands a minimal ERROR, not the running marker.
    val recorder = BackupReceiptRecorder(null) { 1_000L }
    recorder.markRunning(BackupReceiptKind.RESTORE, "backup-1.tar.gz")
    recordFailure(
      recorder,
      BackupReceiptKind.RESTORE,
      "backup-1.tar.gz",
      null,
      pendingTerminal = { null },
      buildFailure = { _, _, _ -> throw AssertionError("build dead") },
    )
    val slot = recorder.receipts.value.restore as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.ERROR, slot.status)
  }

  @Test
  fun cleaningThrowAndStaleEnginesCells() = runBlocking {
    // Cleaning throwing clears bound/skip/name/versions too, writeFailed named.
    val cleanDead = BackupReceiptRecorder(null, clean = { throw AssertionError("clean dead") }) { 1_000L }
    cleanDead.writeTerminal(
      BackupReceiptKind.CREATE,
      info().receiptTerminal(2_000L, match, skipCount = 3),
    )
    val cleaned = cleanDead.receipts.value.create as BackupReceiptSlot.Terminal
    assertEquals(null, cleaned.boundState)
    assertEquals(null, cleaned.skipCount)
    assertEquals(null, cleaned.backupName)
    assertEquals(null, cleaned.engineVersion)
    assertEquals(setOf(BackupReceiptKind.CREATE), cleanDead.receipts.value.writeFailed)
    // refreshEngines keeps the stale list on an Error and names it; cancellation rethrows.
    var named: String? = null
    refreshEnginesNamed(
      engines = { throw AssertionError("engines dead") },
      onFailure = { named = it },
      onSuccess = {},
    )
    assertEquals("engines dead", named)
    var rethrown = false
    try {
      refreshEnginesNamed(
        engines = { throw CancellationException("cancelled") },
        onFailure = {},
        onSuccess = {},
      )
    } catch (_: CancellationException) {
      rethrown = true
    }
    assertTrue(rethrown)
  }

  /** SharedPreferences whose commit refuses or throws on demand. */
  private class RefusingSharedPreferences(private val refuseAll: Boolean = true) : SharedPreferences {
    var refuseNextCommits = 0
    var throwOnCommit = false
    private val data = HashMap<String, Any?>()

    override fun getAll(): MutableMap<String, *> = HashMap(data)
    override fun getString(key: String?, defValue: String?): String? = data[key] as? String ?: defValue
    override fun getStringSet(key: String?, defValues: MutableSet<String>?): MutableSet<String>? = defValues
    override fun getInt(key: String?, defValue: Int): Int = defValue
    override fun getLong(key: String?, defValue: Long): Long = defValue
    override fun getFloat(key: String?, defValue: Float): Float = defValue
    override fun getBoolean(key: String?, defValue: Boolean): Boolean = defValue
    override fun contains(key: String?): Boolean = key in data
    override fun edit(): SharedPreferences.Editor = RefusingEditor()
    override fun registerOnSharedPreferenceChangeListener(
      listener: SharedPreferences.OnSharedPreferenceChangeListener?,
    ) = Unit
    override fun unregisterOnSharedPreferenceChangeListener(
      listener: SharedPreferences.OnSharedPreferenceChangeListener?,
    ) = Unit

    private inner class RefusingEditor : SharedPreferences.Editor {
      private val pending = HashMap<String, String?>()
      override fun putString(key: String?, value: String?): SharedPreferences.Editor {
        if (key != null) pending[key] = value
        return this
      }
      override fun putStringSet(key: String?, values: MutableSet<String>?): SharedPreferences.Editor = this
      override fun putInt(key: String?, value: Int): SharedPreferences.Editor = this
      override fun putLong(key: String?, value: Long): SharedPreferences.Editor = this
      override fun putFloat(key: String?, value: Float): SharedPreferences.Editor = this
      override fun putBoolean(key: String?, value: Boolean): SharedPreferences.Editor = this
      override fun remove(key: String?): SharedPreferences.Editor = this
      override fun clear(): SharedPreferences.Editor = this
      override fun commit(): Boolean {
        if (throwOnCommit) error("store write dead")
        if (refuseNextCommits > 0) {
          refuseNextCommits--
          return false
        }
        if (refuseAll) return false
        data.putAll(pending)
        return true
      }
      override fun apply() = Unit
    }
  }

  @Test
  fun retainedDropsNamedAndOkUpgraded() {
    // Formal #102: wire retained duplicates/non-strings are named, not silent.
    val dupRetained = BackupRestoreOutcome.from(
      JSONObject().put("retainedPaths", JSONArray().put("/tmp/a").put("/tmp/a")),
    )
    assertEquals(listOf("/tmp/a"), dupRetained.retainedPaths)
    assertEquals(listOf("retained_truncated"), dupRetained.receiptCodes)
    val nonStringRetained = BackupRestoreOutcome.from(
      JSONObject().put("retainedPaths", JSONArray().put("/tmp/a").put(7)),
    )
    assertEquals(listOf("retained_truncated"), nonStringRetained.receiptCodes)
    // OK upgraded to WARNING by any code cleaning leaves, including its own cut code.
    val upgraded = BackupReceiptRecorder(null) { 1_000L }
    upgraded.writeTerminal(
      BackupReceiptKind.RESTORE,
      receiptTerminal(
        BackupReceiptStatus.OK,
        "backup-1.tar.gz",
        1_000L,
        retainedPaths = (0..16).map { "/tmp/kept-$it" },
      ),
    )
    val upgradedSlot = upgraded.receipts.value.restore as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.WARNING, upgradedSlot.status)
    assertTrue(upgradedSlot.prominent)
    // Over-long, blank, and duplicate retained at recorder clean degrade by name.
    val dropCells = listOf(
      listOf("x".repeat(BackupReceiptStore.MAX_TEXT_LENGTH + 1)),
      listOf("   "),
      listOf("/tmp/a", "/tmp/a"),
    )
    for (paths in dropCells) {
      val recorder = BackupReceiptRecorder(null) { 1_000L }
      recorder.writeTerminal(
        BackupReceiptKind.RESTORE,
        receiptTerminal(BackupReceiptStatus.OK, "backup-1.tar.gz", 1_000L, retainedPaths = paths),
      )
      val slot = recorder.receipts.value.restore as BackupReceiptSlot.Terminal
      assertEquals(setOf(BackupReceiptField.RETAINED_PATHS), slot.degradedFields)
      assertTrue(slot.prominent)
    }
  }

  @Test
  fun foreignWireCodesDoNotBuryRefreshOrSkew() {
    // Audit #242: 16 foreign wire entries collapse to one UNKNOWN_CODE before the cap.
    val outcome = BackupRestoreOutcome(null, (0 until 16).map { "foreign_$it" }, emptyList())
    val (_, terminal) = restoreOutcomeTerminal("backup-1.tar.gz", 9_000L, older, outcome, "refresh dead")
    assertEquals(
      listOf(
        BackupReceiptCode.UNKNOWN_CODE,
        BackupReceiptCode.REFRESH_FAILED,
        BackupReceiptCode.ENGINE_VERSION_SKEW,
      ),
      terminal.codes,
    )
  }
}
