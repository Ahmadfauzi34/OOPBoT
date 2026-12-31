package app.oopbot.data

import android.content.SharedPreferences
import app.oopbot.host.BackupCredentialsBoundState
import app.oopbot.host.BackupInfo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ConfigBackupsReceiptTest {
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
    store.writeTerminal(BackupReceiptKind.CREATE, info(BackupCredentialsBoundState.KNOWN).receiptTerminal(2_000L))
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
    assertNull(receipts.writeFailed)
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
      info(BackupCredentialsBoundState.KNOWN).receiptTerminal(1L).boundState,
    )
    assertEquals(
      BackupBoundState.UNKNOWN_LEGACY,
      info(BackupCredentialsBoundState.UNKNOWN_LEGACY).receiptTerminal(1L).boundState,
    )
    assertEquals(
      BackupBoundState.UNREADABLE,
      info(BackupCredentialsBoundState.UNREADABLE).receiptTerminal(1L).boundState,
    )
    // Older engine did not report the bound: not recorded, never known or legacy-unknown.
    assertNull(info(BackupCredentialsBoundState.ABSENT_LEGACY).receiptTerminal(1L).boundState)
    val terminal = info(BackupCredentialsBoundState.KNOWN).receiptTerminal(7L)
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
    assertEquals(BackupReceiptKind.CREATE, recorder.receipts.value.writeFailed)
    // No running marker claims an operation that never started; the old slot stays absent.
    assertEquals(BackupReceiptSlot.Absent, recorder.receipts.value.create)
  }

  @Test
  fun refusedTerminalWriteKeepsTerminalInSnapshotNamed() {
    val prefs = RefusingSharedPreferences()
    val recorder = BackupReceiptRecorder(BackupReceiptStore(prefs)) { 1_000L }

    recorder.writeTerminal(
      BackupReceiptKind.CREATE,
      info(BackupCredentialsBoundState.KNOWN).receiptTerminal(2_000L),
    )
    val create = recorder.receipts.value.create as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.OK, create.status)
    assertEquals(BackupReceiptKind.CREATE, recorder.receipts.value.writeFailed)
  }

  @Test
  fun nullStoreRecordsSessionOnly() {
    val recorder = BackupReceiptRecorder(null) { 1_000L }
    assertEquals(BackupReceiptSlot.Absent, recorder.receipts.value.create)
    assertTrue(recorder.markRunning(BackupReceiptKind.CREATE, null))
    recorder.writeTerminal(
      BackupReceiptKind.CREATE,
      info(BackupCredentialsBoundState.KNOWN).receiptTerminal(2_000L),
    )
    val create = recorder.receipts.value.create as BackupReceiptSlot.Terminal
    assertEquals(2L, create.seq)
    assertNull(recorder.receipts.value.writeFailed)
  }

  /** SharedPreferences whose synchronous commit always refuses, like a full disk. */
  private class RefusingSharedPreferences : SharedPreferences {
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
      override fun putString(key: String?, value: String?): SharedPreferences.Editor = this
      override fun putStringSet(key: String?, values: MutableSet<String>?): SharedPreferences.Editor = this
      override fun putInt(key: String?, value: Int): SharedPreferences.Editor = this
      override fun putLong(key: String?, value: Long): SharedPreferences.Editor = this
      override fun putFloat(key: String?, value: Float): SharedPreferences.Editor = this
      override fun putBoolean(key: String?, value: Boolean): SharedPreferences.Editor = this
      override fun remove(key: String?): SharedPreferences.Editor = this
      override fun clear(): SharedPreferences.Editor = this
      override fun commit(): Boolean = false
      override fun apply() = Unit
    }
  }
}
