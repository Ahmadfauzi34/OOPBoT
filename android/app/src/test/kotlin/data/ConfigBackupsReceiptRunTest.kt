package app.oopbot.data

import android.content.SharedPreferences
import app.oopbot.host.BackupCredentialsBoundState
import app.oopbot.host.BackupInfo
import app.oopbot.host.EngineVersionReport
import app.oopbot.host.EngineVersionState
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Audit #240 grid: cancellation, Throwable, refused marker, and throwing store cells. */
class ConfigBackupsReceiptRunTest {
  private val match = EngineVersionReport(EngineVersionState.MATCH, "0.5.49", "0.5.49")

  private fun info() = BackupInfo(
    name = "backup-1.tar.gz",
    size = 42,
    createdAt = 1_000L,
    oopbotVersion = "0.5.49",
    error = null,
    credentialsBoundState = BackupCredentialsBoundState.KNOWN,
  )

  @Test
  fun accountRefreshCancellationKeepsCollectedEmptyLeavesErrorUntouched() = runBlocking {
    // Audit #240 L1/L2: later-producer cancellation keeps earlier failures, coded in state.
    val setErrors = mutableListOf<String?>()
    val collected = try {
      collectAccountRefreshFailures(
        auth = { throw IllegalStateException("auth dead") },
        engines = { throw CancellationException("cancelled") },
        setError = { setErrors += it },
      )
      null
    } catch (cancelled: RefreshCancelledException) {
      cancelled.collected
    }
    assertEquals("auth dead; refresh failed", collected)
    assertEquals(listOf("auth dead; refresh failed"), setErrors)
    // Empty-collected cancellation fabricates no shared error; backup still gets the generic.
    setErrors.clear()
    val empty = try {
      collectAccountRefreshFailures(
        auth = {},
        engines = { throw CancellationException("cancelled") },
        setError = { setErrors += it },
      )
      null
    } catch (cancelled: RefreshCancelledException) {
      cancelled.collected
    }
    assertEquals("refresh failed", empty)
    assertTrue(setErrors.isEmpty())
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
}
