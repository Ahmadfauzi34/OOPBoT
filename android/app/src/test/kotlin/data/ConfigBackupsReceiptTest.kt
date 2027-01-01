package app.oopbot.data

import android.content.SharedPreferences
import app.oopbot.host.BackupCredentialsBoundState
import app.oopbot.host.BackupInfo
import app.oopbot.host.BackupRestoreOutcome
import app.oopbot.host.EngineVersionReport
import app.oopbot.host.EngineVersionState
import app.oopbot.host.HostRejected
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ConfigBackupsReceiptTest {
  private val match = EngineVersionReport(EngineVersionState.MATCH, "0.5.49", "0.5.49")
  private val older = EngineVersionReport(EngineVersionState.SKEW_OLDER, "0.5.48", "0.5.49")
  private val unknown = EngineVersionReport(EngineVersionState.UNKNOWN, null, "0.5.49")
  private fun info(bound: BackupCredentialsBoundState) = BackupInfo(
    name = "backup-1.tar.gz",
    size = 42,
    createdAt = 1_000L,
    oopbotVersion = "0.5.49",
    error = null,
    credentialsBoundState = bound,
  )

  @Test
  fun seedReadsBothSlotsAsStored() {
    val prefs = InMemorySharedPreferences()
    val store = BackupReceiptStore(prefs)
    store.writeTerminal(
      BackupReceiptKind.CREATE,
      info(BackupCredentialsBoundState.KNOWN).receiptTerminal(2_000L, match),
    )
    store.markRunning(BackupReceiptKind.RESTORE, 3_000L, "backup-1.tar.gz")

    val receipts = BackupReceiptRecorder(store) { 4_000L }.receipts.value
    val create = receipts.create as BackupReceiptSlot.Terminal
    assertEquals(1L, create.seq)
    assertEquals(BackupReceiptStatus.OK, create.status)
    assertEquals(BackupBoundState.KNOWN, create.boundState)
    assertEquals(2_000L, create.finishedAt)
    val restore = receipts.restore as BackupReceiptSlot.Running
    assertEquals(1L, restore.seq)
    assertEquals(3_000L, restore.startedAt)
    assertTrue(receipts.writeFailed.isEmpty())
  }

  @Test
  fun runningThenTerminalReplacesOnlyItsSlotAndSeqRises() {
    val prefs = InMemorySharedPreferences()
    val recorder = BackupReceiptRecorder(BackupReceiptStore(prefs)) { 5_000L }

    assertTrue(recorder.markRunning(BackupReceiptKind.RESTORE, "backup-1.tar.gz"))
    assertTrue(recorder.receipts.value.restore is BackupReceiptSlot.Running)
    recorder.writeTerminal(
      BackupReceiptKind.RESTORE,
      receiptTerminal(BackupReceiptStatus.ERROR, "backup-1.tar.gz", 6_000L),
    )
    val failed = recorder.receipts.value.restore as BackupReceiptSlot.Terminal
    assertEquals(2L, failed.seq)
    assertEquals(BackupReceiptStatus.ERROR, failed.status)
    assertEquals(BackupReceiptSlot.Absent, recorder.receipts.value.create)
    // The machine failure message never enters the store: only the coded receipt is there.
    val raw = prefs.getString(BackupReceiptKind.RESTORE.key, null)!!
    assertFalse(raw.contains("message"))

    // Identical terminal content again: seq still proves replacement.
    assertTrue(recorder.markRunning(BackupReceiptKind.RESTORE, "backup-1.tar.gz"))
    recorder.writeTerminal(
      BackupReceiptKind.RESTORE,
      receiptTerminal(BackupReceiptStatus.ERROR, "backup-1.tar.gz", 6_000L),
    )
    assertEquals(4L, (recorder.receipts.value.restore as BackupReceiptSlot.Terminal).seq)
  }

  @Test
  fun createBoundMappingFourStates() {
    assertEquals(
      BackupBoundState.KNOWN,
      info(BackupCredentialsBoundState.KNOWN).receiptTerminal(1L, match).boundState,
    )
    assertEquals(
      BackupBoundState.UNKNOWN_LEGACY,
      info(BackupCredentialsBoundState.UNKNOWN_LEGACY).receiptTerminal(1L, match).boundState,
    )
    assertEquals(
      BackupBoundState.UNREADABLE,
      info(BackupCredentialsBoundState.UNREADABLE).receiptTerminal(1L, match).boundState,
    )
    // Older engine did not report the bound: not recorded, never known or legacy-unknown.
    assertNull(info(BackupCredentialsBoundState.ABSENT_LEGACY).receiptTerminal(1L, match).boundState)
    val terminal = info(BackupCredentialsBoundState.KNOWN).receiptTerminal(7L, match)
    assertEquals("backup-1.tar.gz", terminal.backupName)
    assertEquals("0.5.49", terminal.engineVersion)
    assertNull(terminal.apkVersion)
    assertNull(terminal.skipCount)
    assertTrue(terminal.codes.isEmpty())
    assertTrue(terminal.retainedPaths.isEmpty())
  }

  @Test
  fun refusedRunningMarkerAbortsAndNamesWriteFailure() {
    val prefs = RefusingSharedPreferences()
    val recorder = BackupReceiptRecorder(BackupReceiptStore(prefs)) { 1_000L }

    assertFalse(recorder.markRunning(BackupReceiptKind.CREATE, null))
    assertEquals(setOf(BackupReceiptKind.CREATE), recorder.receipts.value.writeFailed)
    // No running marker claims an operation that never started; the old slot stays absent.
    assertEquals(BackupReceiptSlot.Absent, recorder.receipts.value.create)
  }

  @Test
  fun refusedTerminalWriteKeepsTerminalInSnapshotNamed() {
    val prefs = RefusingSharedPreferences()
    val recorder = BackupReceiptRecorder(BackupReceiptStore(prefs)) { 1_000L }

    recorder.writeTerminal(
      BackupReceiptKind.CREATE,
      info(BackupCredentialsBoundState.KNOWN).receiptTerminal(2_000L, match),
    )
    val create = recorder.receipts.value.create as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.OK, create.status)
    assertEquals(setOf(BackupReceiptKind.CREATE), recorder.receipts.value.writeFailed)
  }

  @Test
  fun writeFailureStaysNamedPerSlotAcrossOtherSlotSuccess() {
    val prefs = RefusingSharedPreferences(
      refuseKeys = mutableSetOf(BackupReceiptKind.CREATE.key),
      refuseAll = false,
    )
    val recorder = BackupReceiptRecorder(BackupReceiptStore(prefs)) { 1_000L }

    assertFalse(recorder.markRunning(BackupReceiptKind.CREATE, null))
    assertEquals(setOf(BackupReceiptKind.CREATE), recorder.receipts.value.writeFailed)
    // The other slot writing fine must not clear the create failure.
    assertTrue(recorder.markRunning(BackupReceiptKind.RESTORE, "backup-1.tar.gz"))
    recorder.writeTerminal(
      BackupReceiptKind.RESTORE,
      receiptTerminal(BackupReceiptStatus.OK, "backup-1.tar.gz", 2_000L),
    )
    assertEquals(setOf(BackupReceiptKind.CREATE), recorder.receipts.value.writeFailed)
    // Only the failed slot's own later success clears it.
    prefs.refuseKeys.clear()
    recorder.writeTerminal(
      BackupReceiptKind.CREATE,
      info(BackupCredentialsBoundState.KNOWN).receiptTerminal(3_000L, match),
    )
    assertTrue(recorder.receipts.value.writeFailed.isEmpty())
  }

  @Test
  fun foreignNameAndVersionRecordAsNotRecorded() {
    val foreign = info(BackupCredentialsBoundState.KNOWN).copy(
      name = "../evil.tar.gz",
      oopbotVersion = "0.5.49\nsecret",
    )
    assertNull(foreign.receiptTerminal(1L, match).backupName)
    assertEquals("0.5.49", foreign.receiptTerminal(1L, match).engineVersion) // serving, not creator
    assertNull(receiptTerminal(BackupReceiptStatus.OK, "a/b.tar.gz", 1L).backupName)
    assertNull(receiptTerminal(BackupReceiptStatus.OK, ".hidden.tar.gz", 1L).backupName)
    assertEquals(
      "oopbot-config-20261231.tar.gz",
      receiptTerminal(BackupReceiptStatus.OK, "oopbot-config-20261231.tar.gz", 1L).backupName,
    )
    assertEquals("0.5.49", validVersion("0.5.49"))
    assertEquals("1.0.0-beta.1", validVersion("1.0.0-beta.1"))
    assertNull(validVersion("v1"))
    assertNull(validVersion("1.0"))
    // Re-audit #218 Low1: a pattern-valid but absurd version is capped like names.
    val hugeVersion = "1.0.0-" + "a".repeat(100_000)
    assertNull(validVersion(hugeVersion))
    assertEquals(
      "0.5.49",
      info(BackupCredentialsBoundState.KNOWN).copy(oopbotVersion = hugeVersion)
        .receiptTerminal(1L, match).engineVersion,
    )
  }

  @Test
  fun nullStoreRecordsSessionOnly() {
    val recorder = BackupReceiptRecorder(null) { 1_000L }
    assertEquals(BackupReceiptSlot.Absent, recorder.receipts.value.create)
    assertTrue(recorder.markRunning(BackupReceiptKind.CREATE, null))
    recorder.writeTerminal(
      BackupReceiptKind.CREATE,
      info(BackupCredentialsBoundState.KNOWN).receiptTerminal(2_000L, match),
    )
    val create = recorder.receipts.value.create as BackupReceiptSlot.Terminal
    assertEquals(2L, create.seq)
    assertTrue(recorder.receipts.value.writeFailed.isEmpty())
  }

  @Test
  fun ackMarksSeenWithoutDeletingAndRefusedAckStaysProminentNamed() {
    val prefs = RefusingSharedPreferences(refuseAll = false)
    val store = BackupReceiptStore(prefs)
    val recorder = BackupReceiptRecorder(store) { 1_000L }
    recorder.writeTerminal(
      BackupReceiptKind.RESTORE,
      receiptTerminal(BackupReceiptStatus.ERROR, "backup-1.tar.gz", 2_000L),
    )
    assertTrue((recorder.receipts.value.restore as BackupReceiptSlot.Terminal).prominent)

    // A refused ack commit leaves the receipt prominent and names the slot; the record is untouched.
    prefs.refuseKeys += BackupReceiptKind.RESTORE.key
    recorder.ack(BackupReceiptKind.RESTORE)
    var restore = recorder.receipts.value.restore as BackupReceiptSlot.Terminal
    assertTrue(restore.prominent)
    assertFalse(restore.acked)
    assertEquals(setOf(BackupReceiptKind.RESTORE), recorder.receipts.value.writeFailed)

    // A written ack drops prominence, keeps the record, and survives a fresh store over the same prefs.
    prefs.refuseKeys.clear()
    recorder.ack(BackupReceiptKind.RESTORE)
    restore = recorder.receipts.value.restore as BackupReceiptSlot.Terminal
    assertTrue(restore.acked)
    assertFalse(restore.prominent)
    assertEquals(BackupReceiptStatus.ERROR, restore.status)
    assertTrue(recorder.receipts.value.writeFailed.isEmpty())
    val reopened = BackupReceiptStore(prefs).read(BackupReceiptKind.RESTORE) as BackupReceiptSlot.Terminal
    assertTrue(reopened.acked)
    assertEquals(restore.seq, reopened.seq)

    // Acking an absent slot changes nothing but the naming when a wired store refuses it.
    prefs.refuseKeys += BackupReceiptKind.CREATE.key
    recorder.ack(BackupReceiptKind.CREATE)
    assertEquals(BackupReceiptSlot.Absent, recorder.receipts.value.create)
    assertEquals(setOf(BackupReceiptKind.CREATE), recorder.receipts.value.writeFailed)
  }

  /** SharedPreferences whose synchronous commit always refuses, like a full disk. */
  private class RefusingSharedPreferences(
    val refuseKeys: MutableSet<String> = mutableSetOf(),
    private val refuseAll: Boolean = true,
  ) : SharedPreferences {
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
        if (refuseAll || pending.keys.any { it in refuseKeys }) return false
        data.putAll(pending)
        return true
      }
      override fun apply() = Unit
    }
  }

  @Test
  fun skewReceiptIsWarningCodedWithServingVersion() {
    val created = info(BackupCredentialsBoundState.KNOWN).receiptTerminal(1L, older)
    assertEquals(BackupReceiptStatus.WARNING, created.status)
    assertEquals(listOf(BackupReceiptCode.ENGINE_VERSION_SKEW), created.codes)
    assertEquals("0.5.48", created.engineVersion)
    val restored = receiptTerminal(BackupReceiptStatus.OK, "backup-1.tar.gz", 1L, unknown)
    assertEquals(BackupReceiptStatus.WARNING, restored.status)
    assertEquals(listOf(BackupReceiptCode.ENGINE_VERSION_UNKNOWN), restored.codes)
    assertNull(restored.engineVersion)
    val clean = info(BackupCredentialsBoundState.KNOWN).receiptTerminal(1L, match)
    assertEquals(BackupReceiptStatus.OK, clean.status)
    assertTrue(clean.codes.isEmpty())
  }

  @Test
  fun bestEffortRestoreReceiptIsWarningCodedWithSkipAndRetained() {
    val terminal = receiptTerminal(
      BackupReceiptStatus.OK,
      "backup-1.tar.gz",
      9_000L,
      match,
      wireCodes = listOf("best_effort_failed", "kode-asing"),
      skipCount = 3,
      retainedPaths = listOf("/home/.oopbot/auth.json"),
    )
    assertEquals(BackupReceiptStatus.WARNING, terminal.status)
    assertEquals(
      listOf(BackupReceiptCode.BEST_EFFORT_FAILED, BackupReceiptCode.UNKNOWN_CODE),
      terminal.codes,
    )
    assertEquals(3, terminal.skipCount)
    assertEquals(listOf("/home/.oopbot/auth.json"), terminal.retainedPaths)
    val clean = receiptTerminal(BackupReceiptStatus.OK, "backup-1.tar.gz", 9_000L, match, skipCount = 0)
    assertEquals(BackupReceiptStatus.OK, clean.status)
    assertEquals(0, clean.skipCount)
  }

  @Test
  fun recorderCleansSnapshotToWhatStoreReadsBack() {
    val prefs = InMemorySharedPreferences()
    val store = BackupReceiptStore(prefs)
    val recorder = BackupReceiptRecorder(store) { 1_000L }
    recorder.writeTerminal(
      BackupReceiptKind.RESTORE,
      BackupReceiptTerminal(
        status = BackupReceiptStatus.WARNING,
        codes = List(20) { BackupReceiptCode.BEST_EFFORT_FAILED },
        boundState = null,
        skipCount = -5,
        retainedPaths = listOf(" /a\u0007uth.json ", "/a\u0007uth.json", "  "),
        backupName = "backup-1.tar.gz",
        engineVersion = "0.5.49",
        apkVersion = null,
        finishedAt = -1L,
      ),
    )
    val snapshot = recorder.receipts.value.restore as BackupReceiptSlot.Terminal
    assertEquals(listOf(BackupReceiptCode.BEST_EFFORT_FAILED), snapshot.codes)
    assertEquals(0, snapshot.skipCount)
    assertEquals(listOf("/auth.json"), snapshot.retainedPaths)
    assertEquals(0L, snapshot.finishedAt)
    val readBack = store.read(BackupReceiptKind.RESTORE) as BackupReceiptSlot.Terminal
    assertEquals(snapshot.codes, readBack.codes)
    assertEquals(snapshot.skipCount, readBack.skipCount)
    assertEquals(snapshot.retainedPaths, readBack.retainedPaths)
    assertEquals(snapshot.finishedAt, readBack.finishedAt)
    assertTrue(snapshot.prominent)
  }

  @Test
  fun injectedBoundMarkerOnKnownOkDrops() {
    val recorder = BackupReceiptRecorder(BackupReceiptStore(InMemorySharedPreferences())) { 1_000L }
    recorder.writeTerminal(
      BackupReceiptKind.CREATE,
      BackupReceiptTerminal(
        status = BackupReceiptStatus.OK,
        codes = emptyList(),
        boundState = BackupBoundState.KNOWN,
        skipCount = null,
        retainedPaths = emptyList(),
        backupName = "backup-1.tar.gz",
        engineVersion = "0.5.49",
        apkVersion = null,
        finishedAt = 1_000L,
        degradedFields = setOf(BackupReceiptField.BOUND_STATE),
      ),
    )
    val snapshot = recorder.receipts.value.create as BackupReceiptSlot.Terminal
    assertTrue(snapshot.degradedFields.isEmpty())
    assertTrue(!snapshot.prominent)
  }

  @Test
  fun refreshFailureKeepsRestoreCodesAndAddsRefreshFailed() {
    val outcome = BackupRestoreOutcome(2, listOf("best_effort_failed"), listOf("/home/.oopbot/auth.json"))
    val (failed, terminal) = restoreOutcomeTerminal("backup-1.tar.gz", 9_000L, match, outcome, "refresh dead")
    assertEquals(BackupOutcome.Failed("refresh dead"), failed)
    assertEquals(BackupReceiptStatus.WARNING, terminal.status)
    assertEquals(
      listOf(BackupReceiptCode.BEST_EFFORT_FAILED, BackupReceiptCode.REFRESH_FAILED),
      terminal.codes,
    )
    assertEquals(2, terminal.skipCount)
    assertEquals(listOf("/home/.oopbot/auth.json"), terminal.retainedPaths)
    val (restored, clean) = restoreOutcomeTerminal("backup-1.tar.gz", 9_000L, match, outcome, null)
    assertEquals(BackupOutcome.Restored, restored)
    assertEquals(listOf(BackupReceiptCode.BEST_EFFORT_FAILED), clean.codes)
  }

  @Test
  fun failureTerminalCarriesHostCodesTransportClaimsNone() {
    val rejected = HostRejected(
      "io_error",
      "rollback incomplete",
      data = org.json.JSONObject()
        .put("receiptCodes", org.json.JSONArray(listOf("rollback_incomplete", "future_code")))
        .put("retainedPaths", org.json.JSONArray(listOf("/home/.oopbot/.old"))),
    )
    val terminal = failureTerminal("backup-1.tar.gz", 9_000L, rejected)
    assertEquals(BackupReceiptStatus.ERROR, terminal.status)
    assertEquals(
      listOf(BackupReceiptCode.ROLLBACK_INCOMPLETE, BackupReceiptCode.UNKNOWN_CODE),
      terminal.codes,
    )
    assertEquals(listOf("/home/.oopbot/.old"), terminal.retainedPaths)
    val transport = failureTerminal("backup-1.tar.gz", 9_000L, null)
    assertEquals(BackupReceiptStatus.ERROR, transport.status)
    assertTrue(transport.codes.isEmpty() && transport.retainedPaths.isEmpty())
  }

  @Test
  fun createReceiptCarriesSkipCountWithoutCode() {
    val terminal = info(BackupCredentialsBoundState.KNOWN).receiptTerminal(9_000L, match, skipCount = 3)
    assertEquals(BackupReceiptStatus.OK, terminal.status)
    assertEquals(3, terminal.skipCount)
    assertTrue(terminal.codes.isEmpty())
    assertNull(info(BackupCredentialsBoundState.KNOWN).receiptTerminal(9_000L, match).skipCount)
  }

  @Test
  fun createBoundUnreadableIsWarningCodedOthersUnchanged() {
    // Unreadable (including degraded foreign, read as UNREADABLE at the host seam): WARNING + code.
    val unreadable = info(BackupCredentialsBoundState.UNREADABLE).receiptTerminal(9_000L, match, skipCount = 1)
    assertEquals(BackupReceiptStatus.WARNING, unreadable.status)
    assertEquals(listOf(BackupReceiptCode.BOUND_UNREADABLE), unreadable.codes)
    assertEquals(BackupBoundState.UNREADABLE, unreadable.boundState)
    assertEquals(1, unreadable.skipCount)
    val degraded = info(BackupCredentialsBoundState.UNREADABLE).copy(credentialsBoundDegraded = true)
      .receiptTerminal(9_000L, match)
    assertEquals(BackupReceiptStatus.WARNING, degraded.status)
    assertEquals(listOf(BackupReceiptCode.BOUND_UNREADABLE), degraded.codes)
    // Degraded marker survives snapshot and read-back; genuine unreadable has none.
    assertEquals(setOf(BackupReceiptField.BOUND_STATE), degraded.degradedFields)
    assertTrue(unreadable.degradedFields.isEmpty())
    val store = BackupReceiptStore(InMemorySharedPreferences())
    store.writeTerminal(BackupReceiptKind.CREATE, degraded)
    val readBack = store.read(BackupReceiptKind.CREATE) as BackupReceiptSlot.Terminal
    assertTrue(readBack.prominent)
    assertEquals(setOf(BackupReceiptField.BOUND_STATE), readBack.degradedFields)
    // Known / unknown-legacy / absent-legacy on a match stay OK with no code.
    for (bound in listOf(
      BackupCredentialsBoundState.KNOWN,
      BackupCredentialsBoundState.UNKNOWN_LEGACY,
      BackupCredentialsBoundState.ABSENT_LEGACY,
    )) {
      val terminal = info(bound).receiptTerminal(9_000L, match)
      assertEquals(BackupReceiptStatus.OK, terminal.status)
      assertTrue(terminal.codes.isEmpty())
    }
    // Skew plus unreadable carries both codes; skew alone is unchanged.
    val both = info(BackupCredentialsBoundState.UNREADABLE).receiptTerminal(9_000L, older)
    assertEquals(BackupReceiptStatus.WARNING, both.status)
    assertEquals(
      listOf(BackupReceiptCode.ENGINE_VERSION_SKEW, BackupReceiptCode.BOUND_UNREADABLE),
      both.codes,
    )
    val skewOnly = info(BackupCredentialsBoundState.UNKNOWN_LEGACY).receiptTerminal(9_000L, older)
    assertEquals(listOf(BackupReceiptCode.ENGINE_VERSION_SKEW), skewOnly.codes)
    val unknownEngine = info(BackupCredentialsBoundState.UNREADABLE).receiptTerminal(9_000L, unknown)
    assertEquals(
      listOf(BackupReceiptCode.ENGINE_VERSION_UNKNOWN, BackupReceiptCode.BOUND_UNREADABLE),
      unknownEngine.codes,
    )
  }

  @Test
  fun landedWarningIsWarningReceiptFailedOutcomeEvenWhenRefreshClean() {
    val outcome = BackupRestoreOutcome(
      credentialsSkipped = 2,
      receiptCodes = listOf("rollback_incomplete"),
      retainedPaths = listOf("/home/.oopbot.old-1/.system-preserve"),
      landedWarning = "Restore landed but preserved credentials could not be put back",
    )
    val (failed, terminal) = restoreOutcomeTerminal("backup-1.tar.gz", 9_000L, match, outcome, null)
    assertEquals(
      BackupOutcome.Failed("Restore landed but preserved credentials could not be put back"),
      failed,
    )
    assertEquals(BackupReceiptStatus.WARNING, terminal.status)
    assertEquals(listOf(BackupReceiptCode.ROLLBACK_INCOMPLETE), terminal.codes)
    assertEquals(2, terminal.skipCount)
    assertEquals(listOf("/home/.oopbot.old-1/.system-preserve"), terminal.retainedPaths)
    // Refresh failure on top: refresh_failed coded too, both messages in the outcome.
    val (bothFailed, both) = restoreOutcomeTerminal("backup-1.tar.gz", 9_000L, match, outcome, "refresh dead")
    assertEquals(
      BackupOutcome.Failed(
        "Restore landed but preserved credentials could not be put back; refresh dead",
      ),
      bothFailed,
    )
    assertEquals(BackupReceiptStatus.WARNING, both.status)
    assertEquals(
      listOf(BackupReceiptCode.ROLLBACK_INCOMPLETE, BackupReceiptCode.REFRESH_FAILED),
      both.codes,
    )
    // Landed warning without wire codes still forces WARNING + Failed, never OK/Restored.
    val bare = outcome.copy(receiptCodes = emptyList(), retainedPaths = emptyList())
    val (bareFailed, bareTerminal) = restoreOutcomeTerminal("backup-1.tar.gz", 9_000L, match, bare, null)
    assertTrue(bareFailed is BackupOutcome.Failed)
    assertEquals(BackupReceiptStatus.WARNING, bareTerminal.status)
    assertTrue(bareTerminal.codes.isEmpty())
    // Warning degraded away: landed codes alone still read Failed, matching the WARNING receipt.
    val noWarning = outcome.copy(landedWarning = null)
    val (codeFailed, codeTerminal) = restoreOutcomeTerminal("backup-1.tar.gz", 9_000L, match, noWarning, null)
    assertTrue(codeFailed is BackupOutcome.Failed)
    assertEquals(BackupReceiptStatus.WARNING, codeTerminal.status)
    // Best-effort code alone is not a landed failure: Restored with WARNING receipt.
    val bestEffort = outcome.copy(
      receiptCodes = listOf("best_effort_failed"),
      retainedPaths = emptyList(),
      landedWarning = null,
    )
    val (restoredBest, bestTerminal) = restoreOutcomeTerminal("backup-1.tar.gz", 9_000L, match, bestEffort, null)
    assertEquals(BackupOutcome.Restored, restoredBest)
    assertEquals(BackupReceiptStatus.WARNING, bestTerminal.status)
    // Clean landing and refresh stays Restored.
    val clean = outcome.copy(receiptCodes = emptyList(), retainedPaths = emptyList(), landedWarning = null)
    val (restored, cleanTerminal) = restoreOutcomeTerminal("backup-1.tar.gz", 9_000L, match, clean, null)
    assertEquals(BackupOutcome.Restored, restored)
    assertEquals(BackupReceiptStatus.OK, cleanTerminal.status)
  }

  @Test
  fun swallowedRefreshErrorCodesRefreshFailedLikeThrowingProducer() {
    // The returned swallowed failure codes refresh_failed, restore codes preserved.
    assertNull(swallowedRefreshFailure(null))
    assertEquals("refresh failed", swallowedRefreshFailure(""))
    assertEquals("auth dead", swallowedRefreshFailure("auth dead"))
    val outcome = BackupRestoreOutcome(2, listOf("staging_retained"), listOf("/home/.oopbot.old-1"))
    val (failed, terminal) = restoreOutcomeTerminal(
      "backup-1.tar.gz",
      9_000L,
      match,
      outcome,
      swallowedRefreshFailure("auth dead"),
    )
    assertEquals(BackupOutcome.Failed("Restore landed but cleanup failed; auth dead"), failed)
    assertEquals(BackupReceiptStatus.WARNING, terminal.status)
    assertEquals(
      listOf(BackupReceiptCode.STAGING_RETAINED, BackupReceiptCode.REFRESH_FAILED),
      terminal.codes,
    )
    assertEquals(2, terminal.skipCount)
    // Clean refreshError null: no refresh code, outcome Restored.
    val (restored, clean) = restoreOutcomeTerminal(
      "backup-1.tar.gz",
      9_000L,
      match,
      outcome.copy(receiptCodes = emptyList(), retainedPaths = emptyList()),
      swallowedRefreshFailure(null),
    )
    assertEquals(BackupOutcome.Restored, restored)
    assertTrue(clean.codes.isEmpty())
  }

  @Test
  fun blankRefreshMessagesStillCodeRefreshFailed() {
    // Audit #239 L1: blank/null producer messages name the failure, never read clean.
    assertEquals("refresh failed", refreshFailureText(RuntimeException("")))
    assertEquals("refresh failed", refreshFailureText(RuntimeException()))
    assertEquals("refresh failed", refreshFailureText(HostRejected("x", "")))
    val outcome = BackupRestoreOutcome(0, emptyList(), emptyList())
    val (failed, terminal) = restoreOutcomeTerminal(
      "backup-1.tar.gz",
      9_000L,
      match,
      outcome,
      refreshFailureText(RuntimeException("")),
    )
    assertEquals(BackupOutcome.Failed("refresh failed"), failed)
    assertEquals(listOf(BackupReceiptCode.REFRESH_FAILED), terminal.codes)
  }

  @Test
  fun injectedBoundMarkerWithoutCodeDrops() {
    val recorder = BackupReceiptRecorder(BackupReceiptStore(InMemorySharedPreferences())) { 1_000L }
    recorder.writeTerminal(
      BackupReceiptKind.CREATE,
      BackupReceiptTerminal(
        status = BackupReceiptStatus.WARNING,
        codes = emptyList(),
        boundState = BackupBoundState.UNREADABLE,
        skipCount = null,
        retainedPaths = emptyList(),
        backupName = "backup-1.tar.gz",
        engineVersion = "0.5.49",
        apkVersion = null,
        finishedAt = 1_000L,
        degradedFields = setOf(BackupReceiptField.BOUND_STATE),
      ),
    )
    val snapshot = recorder.receipts.value.create as BackupReceiptSlot.Terminal
    assertTrue(snapshot.degradedFields.isEmpty())
  }

  @Test
  fun foreignWireTailIsNamedCodesTruncated() {
    val vocabulary = setOf(
      "credentials_skipped", "best_effort_failed", "staging_retained", "rollback_incomplete",
      "engine_version_skew", "engine_version_unknown", "refresh_failed", "bound_unreadable",
      "retained_truncated", "codes_truncated",
    )
    // Two-way pin: enum and host vocabulary each equal the literal list.
    assertEquals(vocabulary, (BackupReceiptCode.entries - BackupReceiptCode.UNKNOWN_CODE).map { it.wire }.toSet())
    assertEquals(vocabulary, BackupRestoreOutcome.KNOWN_CODES)
    val tail = BackupRestoreOutcome.from(
      JSONObject().put("receiptCodes", JSONArray().apply { repeat(17) { put("future_code_$it") } }),
    )
    assertEquals(16, tail.receiptCodes.size)
    assertEquals("codes_truncated", tail.receiptCodes.last())
    val exact = BackupRestoreOutcome.from(
      JSONObject().put("receiptCodes", JSONArray().apply { repeat(16) { put("future_code_$it") } }),
    )
    assertTrue("codes_truncated" !in exact.receiptCodes)
  }

  @Test
  fun everyKnownCodeWinsWireCapOverForeignStrings() {
    // Audit #239 L2: host KNOWN_CODES stays equal to the data enum vocabulary.
    for (code in BackupReceiptCode.entries - BackupReceiptCode.UNKNOWN_CODE) {
      val parsed = BackupRestoreOutcome.from(
        JSONObject().put(
          "receiptCodes",
          JSONArray().apply {
            repeat(16) { put("future_code_$it") }
            put(code.wire)
          },
        ),
      )
      assertEquals(code.wire, code.wire, parsed.receiptCodes.first())
    }
  }

  @Test
  fun wireDropsAndRetainedCapAreNamed() {
    // Formal #101: duplicates/non-strings and a retained tail degrade by name.
    val duplicate = BackupRestoreOutcome.from(
      JSONObject().put("receiptCodes", JSONArray().put("best_effort_failed").put("best_effort_failed")),
    )
    assertEquals(listOf("best_effort_failed", "codes_truncated"), duplicate.receiptCodes)
    val nonString = BackupRestoreOutcome.from(
      JSONObject().put("receiptCodes", JSONArray().put("best_effort_failed").put(7)),
    )
    assertEquals(listOf("best_effort_failed", "codes_truncated"), nonString.receiptCodes)
    val retained = BackupRestoreOutcome.from(
      JSONObject().put("retainedPaths", JSONArray().apply { repeat(17) { put("/tmp/kept-$it") } }),
    )
    assertEquals(16, retained.retainedPaths.size)
    assertEquals(listOf("retained_truncated"), retained.receiptCodes)
    val exact = BackupRestoreOutcome.from(
      JSONObject().put("retainedPaths", JSONArray().apply { repeat(16) { put("/tmp/kept-$it") } }),
    )
    assertTrue(exact.receiptCodes.isEmpty())
    // Recorder clean names its own retained cut.
    val recorder = BackupReceiptRecorder(null) { 1_000L }
    recorder.writeTerminal(
      BackupReceiptKind.RESTORE,
      receiptTerminal(
        BackupReceiptStatus.WARNING,
        "backup-1.tar.gz",
        1_000L,
        retainedPaths = (0..16).map { "/tmp/kept-$it" },
      ),
    )
    val slot = recorder.receipts.value.restore as BackupReceiptSlot.Terminal
    assertEquals(16, slot.retainedPaths.size)
    assertEquals(listOf(BackupReceiptCode.RETAINED_TRUNCATED), slot.codes)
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
    // Duplicate retained at recorder clean degrades by name.
    val dup = BackupReceiptRecorder(null) { 1_000L }
    dup.writeTerminal(
      BackupReceiptKind.RESTORE,
      receiptTerminal(
        BackupReceiptStatus.OK,
        "backup-1.tar.gz",
        1_000L,
        retainedPaths = listOf("/tmp/a", "/tmp/a"),
      ),
    )
    val dupSlot = dup.receipts.value.restore as BackupReceiptSlot.Terminal
    assertEquals(setOf(BackupReceiptField.RETAINED_PATHS), dupSlot.degradedFields)
    assertTrue(dupSlot.prominent)
  }
}
