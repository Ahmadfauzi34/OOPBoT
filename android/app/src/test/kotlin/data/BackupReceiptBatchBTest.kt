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
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Batch B grid: throw x terminal total (Matriks 1). */
class BackupReceiptBatchBTest {
  private val match = EngineVersionReport(EngineVersionState.MATCH, "0.5.49", "0.5.49")

  private fun info() = BackupInfo(
    name = "backup-1.tar.gz",
    size = 42,
    createdAt = 1_000L,
    oopbotVersion = "0.5.49",
    error = null,
    credentialsBoundState = BackupCredentialsBoundState.KNOWN,
  )

  private fun rejected() = HostRejected(
    "restore_failed",
    "dead",
    data = JSONObject()
      .put("receiptCodes", JSONArray(listOf("staging_retained", "migration_incomplete")))
      .put("retainedPaths", JSONArray(listOf("/home/backups/.staging-1")))
      .put("credentialsSkipped", 2)
      .put("migrationCount", 3),
  )

  @Test
  fun pendingFullFirstAndBuildCancellationFallsThrough() {
    val full = receiptTerminal(BackupReceiptStatus.OK, "backup-1.tar.gz", 3_000L, match)
    var fallbackBuilt = false
    val built = pendingCancelledTerminal(
      fallback = {
        fallbackBuilt = true
        full
      },
      full = { full },
      minimal = full,
    )
    assertEquals(full, built)
    assertFalse(fallbackBuilt)
    // Full build CancellationException falls to fallback, not swallowed as null.
    val cancelledFull = pendingCancelledTerminal(
      fallback = { full },
      full = { throw CancellationException("build cancelled") },
      minimal = full,
    )
    assertEquals(full, cancelledFull)
    // Fallback CancellationException falls to the minimal, fields kept.
    val minimal = pendingCancelledTerminal(
      fallback = { throw CancellationException("build cancelled") },
      full = { throw AssertionError("full dead") },
      minimal = minimalCancelledTerminal(
        "backup-1.tar.gz",
        listOf("rollback_incomplete"),
        listOf("/home/.oopbot.old-1"),
        2,
        "0.5.49",
        migrationCount = 1,
      ),
    )
    assertEquals(
      listOf(BackupReceiptCode.ROLLBACK_INCOMPLETE, BackupReceiptCode.REFRESH_FAILED),
      minimal.codes,
    )
    assertEquals(1, minimal.migrationCount)
  }

  @Test
  fun recordFailureRetryKeepsRejectedAndBothThrowDegradesNamed() = runBlocking {
    val retry = BackupReceiptRecorder(null) { 1_000L }
    retry.markRunning(BackupReceiptKind.RESTORE, "backup-1.tar.gz")
    var builds = 0
    recordFailure(
      retry,
      BackupReceiptKind.RESTORE,
      "backup-1.tar.gz",
      rejected(),
      pendingTerminal = { throw AssertionError("pending dead") },
      buildFailure = { name, at, rej ->
        builds++
        if (builds == 1) throw AssertionError("build dead")
        failureTerminal(name, at, rej)
      },
    )
    val retried = retry.receipts.value.restore as BackupReceiptSlot.Terminal
    assertEquals(
      listOf(BackupReceiptCode.STAGING_RETAINED, BackupReceiptCode.MIGRATION_INCOMPLETE),
      retried.codes,
    )
    assertEquals(3, retried.migrationCount)

    val bothDead = BackupReceiptRecorder(null) { 1_000L }
    bothDead.markRunning(BackupReceiptKind.RESTORE, "backup-1.tar.gz")
    recordFailure(
      bothDead,
      BackupReceiptKind.RESTORE,
      "backup-1.tar.gz",
      rejected(),
      pendingTerminal = { null },
      buildFailure = { _, _, _ -> throw AssertionError("build dead") },
    )
    val minimal = bothDead.receipts.value.restore as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.ERROR, minimal.status)
    assertEquals(
      listOf(BackupReceiptCode.STAGING_RETAINED, BackupReceiptCode.MIGRATION_INCOMPLETE),
      minimal.codes,
    )
    assertEquals(listOf("/home/backups/.staging-1"), minimal.retainedPaths)
    assertEquals(2, minimal.skipCount)
    assertEquals("backup-1.tar.gz", minimal.backupName)
    assertEquals(3, minimal.migrationCount)
    assertTrue(BackupReceiptField.CODES in minimal.degradedFields)
  }

  @Test
  fun terminalWriteThrowNamesRunningMarkerAndNamingRetries() = runBlocking {
    val recorder = BackupReceiptRecorder(null) { 1_000L }
    recorder.markRunning(BackupReceiptKind.CREATE, null)
    var nameAttempts = 0
    recordFailure(
      recorder,
      BackupReceiptKind.CREATE,
      null,
      null,
      pendingTerminal = { null },
      writeTerminal = { throw AssertionError("write dead") },
      nameWriteFailed = { kind ->
        nameAttempts++
        if (nameAttempts == 1) throw AssertionError("name dead")
        recorder.nameWriteFailed(kind)
      },
    )
    assertEquals(2, nameAttempts)
    assertTrue(recorder.receipts.value.create is BackupReceiptSlot.Running)
    assertEquals(setOf(BackupReceiptKind.CREATE), recorder.receipts.value.writeFailed)
  }

  @Test
  fun successWriteThrowKeepsOutcomeAndNamesWriteFailed() = runBlocking {
    val recorder = BackupReceiptRecorder(null) { 1_000L }
    val outcome = runBackupReceiptOperation(
      recorder,
      BackupReceiptKind.CREATE,
      null,
      pendingTerminal = { null },
      work = { BackupOutcome.Created to info().receiptTerminal(2_000L, match) },
      writeTerminal = { throw AssertionError("write dead") },
    )
    assertEquals(BackupOutcome.Created, outcome)
    assertEquals(setOf(BackupReceiptKind.CREATE), recorder.receipts.value.writeFailed)

    // Cancellation during the success write rethrows, still named.
    val cancelled = BackupReceiptRecorder(null) { 1_000L }
    var rethrown = false
    try {
      runBackupReceiptOperation(
        cancelled,
        BackupReceiptKind.CREATE,
        null,
        pendingTerminal = { null },
        work = { BackupOutcome.Created to info().receiptTerminal(2_000L, match) },
        writeTerminal = { throw CancellationException("cancelled") },
      )
    } catch (_: CancellationException) {
      rethrown = true
    }
    assertTrue(rethrown)
    assertEquals(setOf(BackupReceiptKind.CREATE), cancelled.receipts.value.writeFailed)
  }

  @Test
  fun restartAndCloseThrowsKeepLandingStopAllThrowIsHonest() = runBlocking {
    // Restart throw after landing: value kept, failure rides back to be coded.
    val landed = restoreWithRestart(
      stopAll = {},
      restore = { "landed" },
      restart = { throw AssertionError("restart dead") },
    )
    assertEquals("landed", landed.value)
    assertTrue(landed.failure is AssertionError)
    // Stop throw: restore never runs, restart attempted, primary error kept.
    var restoreRan = false
    var restartRan = false
    var primary: Throwable? = null
    try {
      restoreWithRestart(
        stopAll = { throw IllegalStateException("stop dead") },
        restore = {
          restoreRan = true
          "landed"
        },
        restart = { restartRan = true },
      )
    } catch (failure: Throwable) {
      primary = failure
    }
    assertFalse(restoreRan)
    assertTrue(restartRan)
    assertEquals("stop dead", primary?.message)
    // Restore throw plus restart throw: restart is suppressed, not replacing.
    var suppressed: Throwable? = null
    try {
      restoreWithRestart(
        stopAll = {},
        restore = { throw IllegalStateException("restore dead") },
        restart = { throw AssertionError("restart dead") },
      )
    } catch (failure: Throwable) {
      suppressed = failure
    }
    assertEquals("restore dead", suppressed?.message)
    assertEquals(1, suppressed?.suppressed?.size)
    // Close throw after success keeps the value; after failure it is suppressed.
    val closed = closeKeepingResult(AutoCloseable { throw AssertionError("close dead") }) { "kept" }
    assertEquals("kept", closed.value)
    assertTrue(closed.failure is AssertionError)
    var closePrimary: Throwable? = null
    try {
      closeKeepingResult(AutoCloseable { throw AssertionError("close dead") }) {
        throw IllegalStateException("work dead")
      }
    } catch (failure: Throwable) {
      closePrimary = failure
    }
    assertEquals("work dead", closePrimary?.message)
    assertEquals(1, closePrimary?.suppressed?.size)
  }

  @Test
  fun stopAllThrowThroughRunSeamIsHonestError() = runBlocking {
    // Stop throw through the run seam: honest ERROR terminal, no restore.
    val recorder = BackupReceiptRecorder(null) { 1_000L }
    val outcome = runBackupReceiptOperation(
      recorder,
      BackupReceiptKind.RESTORE,
      "backup-1.tar.gz",
      pendingTerminal = { null },
    ) {
      restoreWithRestart(
        stopAll = { throw IllegalStateException("stop dead") },
        restore = { BackupOutcome.Restored to receiptTerminal(BackupReceiptStatus.OK, "b.tar.gz", 1L) },
        restart = {},
      ).value
    }
    assertEquals(BackupOutcome.Failed("stop dead"), outcome)
    val slot = recorder.receipts.value.restore as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.ERROR, slot.status)
  }

  @Test
  fun pendingTerminalIsPerKindAndNeverStale() {
    val pending = PendingTerminals()
    val restore = receiptTerminal(BackupReceiptStatus.WARNING, "backup-1.tar.gz", 1_000L)
    pending.set(BackupReceiptKind.RESTORE, restore)
    // The other kind consumes nothing; its own kind consumes once.
    assertNull(pending.consume(BackupReceiptKind.CREATE))
    assertEquals(restore, pending.consume(BackupReceiptKind.RESTORE))
    assertNull(pending.consume(BackupReceiptKind.RESTORE))
    // Cleared at operation start: a leftover never crosses operations.
    pending.set(BackupReceiptKind.RESTORE, restore)
    pending.clear(BackupReceiptKind.RESTORE)
    assertNull(pending.consume(BackupReceiptKind.RESTORE))
  }

  @Test
  fun recorderInitReadThrowDegradesNamed() {
    val prefs = ThrowingReadPreferences(BackupReceiptKind.CREATE.key)
    val recorder = BackupReceiptRecorder(BackupReceiptStore(prefs)) { 1_000L }
    assertEquals(BackupReceiptSlot.Absent, recorder.receipts.value.create)
    assertEquals(BackupReceiptSlot.Absent, recorder.receipts.value.restore)
    assertEquals(setOf(BackupReceiptKind.CREATE), recorder.receipts.value.writeFailed)
  }

  @Test
  fun seqOverflowSaturatesNeverWraps() {
    val stored = JSONObject()
      .put("v", 1)
      .put("state", "terminal")
      .put("seq", Long.MAX_VALUE)
      .put("status", "OK")
      .put("codes", JSONArray())
      .put("retainedPaths", JSONArray())
      .put("finishedAt", 1_000L)
      .put("acked", false)
      .toString()
    val prefs = InMemorySharedPreferences(mapOf(BackupReceiptKind.CREATE.key to stored))
    val store = BackupReceiptStore(prefs)
    val written = store.markRunning(BackupReceiptKind.CREATE, 2_000L, null)
    assertEquals(BackupReceiptWrite.Written(Long.MAX_VALUE), written)
    val running = store.read(BackupReceiptKind.CREATE) as BackupReceiptSlot.Running
    assertEquals(Long.MAX_VALUE, running.seq)
    // Session sequence saturates the same way.
    val sessionStore = BackupReceiptStore(
      InMemorySharedPreferences(mapOf(BackupReceiptKind.CREATE.key to stored)),
    )
    val recorder = BackupReceiptRecorder(sessionStore) { 1_000L }
    recorder.writeTerminal(BackupReceiptKind.CREATE, info().receiptTerminal(2_000L, match))
    val slot = recorder.receipts.value.create as BackupReceiptSlot.Terminal
    assertEquals(Long.MAX_VALUE, slot.seq)
  }

  @Test
  fun migrationAndPreStagingCodesReachReceiptWithCount() {
    val created = BackupRestoreOutcome.createFrom(
      JSONObject()
        .put(
          "backup",
          JSONObject()
            .put("name", "backup-1.tar.gz")
            .put("size", 42)
            .put("createdAt", 1_000L)
            .put("oopbotVersion", "0.5.49"),
        )
        .put("skippedCredentials", JSONArray())
        .put("receiptCodes", JSONArray(listOf("migration_incomplete")))
        .put("migrationCount", 4),
    )
    assertEquals(listOf("migration_incomplete"), created.receiptCodes)
    assertEquals(4, created.migrationCount)
    val terminal = created.info.receiptTerminal(
      2_000L,
      match,
      created.credentialsSkipped,
      wireCodes = created.receiptCodes,
      migrationCount = created.migrationCount,
    )
    assertEquals(BackupReceiptStatus.WARNING, terminal.status)
    assertEquals(listOf(BackupReceiptCode.MIGRATION_INCOMPLETE), terminal.codes)
    assertEquals(4, terminal.migrationCount)
    // Store round-trip keeps code and count.
    val store = BackupReceiptStore(InMemorySharedPreferences())
    store.writeTerminal(BackupReceiptKind.CREATE, terminal)
    val read = store.read(BackupReceiptKind.CREATE) as BackupReceiptSlot.Terminal
    assertEquals(listOf(BackupReceiptCode.MIGRATION_INCOMPLETE), read.codes)
    assertEquals(4, read.migrationCount)
    assertTrue(read.prominent)
    // Early create failure: generic pre-staging code plus migration count.
    val early = failureTerminal(
      null,
      2_000L,
      HostRejected(
        "io_error",
        "dead",
        data = JSONObject()
          .put("receiptCodes", JSONArray(listOf("pre_staging_failed", "migration_incomplete")))
          .put("migrationCount", 2),
      ),
    )
    assertEquals(BackupReceiptStatus.ERROR, early.status)
    assertEquals(
      listOf(BackupReceiptCode.PRE_STAGING_FAILED, BackupReceiptCode.MIGRATION_INCOMPLETE),
      early.codes,
    )
    assertEquals(2, early.migrationCount)
  }

  @Test
  fun clockThrowCancelNoPendingAndProgressThrowCells() = runBlocking {
    // B-04: markRunning clock throws; no work, honest ERROR terminal.
    val clock = BackupReceiptRecorder(null) { throw IllegalStateException("clock dead") }
    var ran = false
    val clockOutcome = runBackupReceiptOperation(
      clock,
      BackupReceiptKind.CREATE,
      null,
      pendingTerminal = { null },
    ) {
      ran = true
      BackupOutcome.Created to info().receiptTerminal(2_000L, match)
    }
    assertFalse(ran)
    assertEquals(BackupOutcome.Failed("clock dead"), clockOutcome)
    val clockSlot = clock.receipts.value.create as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.ERROR, clockSlot.status)

    // B-09: cancellation with no pending records uncoded ERROR, rethrows.
    val cancelled = BackupReceiptRecorder(null) { 1_000L }
    var rethrown = false
    try {
      runBackupReceiptOperation(
        cancelled,
        BackupReceiptKind.RESTORE,
        "backup-1.tar.gz",
        pendingTerminal = { null },
      ) { throw CancellationException("cancelled") }
    } catch (_: CancellationException) {
      rethrown = true
    }
    assertTrue(rethrown)
    val cancelSlot = cancelled.receipts.value.restore as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.ERROR, cancelSlot.status)
    assertTrue(cancelSlot.codes.isEmpty())

    // B-23 progress cell: a throwing progress update is swallowed.
    var updated = false
    swallowProgressThrow { updated = true }
    assertTrue(updated)
    swallowProgressThrow { throw AssertionError("progress dead") }
  }

  /** SharedPreferences whose read throws for one key. */
  private class ThrowingReadPreferences(private val throwKey: String) : SharedPreferences {
    private val delegate = InMemorySharedPreferences()

    override fun getAll(): MutableMap<String, *> = delegate.all
    override fun getString(key: String?, defValue: String?): String? {
      if (key == throwKey) error("read dead")
      return delegate.getString(key, defValue)
    }
    override fun getStringSet(key: String?, defValues: MutableSet<String>?): MutableSet<String>? =
      delegate.getStringSet(key, defValues)
    override fun getInt(key: String?, defValue: Int): Int = delegate.getInt(key, defValue)
    override fun getLong(key: String?, defValue: Long): Long = delegate.getLong(key, defValue)
    override fun getFloat(key: String?, defValue: Float): Float = delegate.getFloat(key, defValue)
    override fun getBoolean(key: String?, defValue: Boolean): Boolean = delegate.getBoolean(key, defValue)
    override fun contains(key: String?): Boolean = delegate.contains(key)
    override fun edit(): SharedPreferences.Editor = delegate.edit()
    override fun registerOnSharedPreferenceChangeListener(
      listener: SharedPreferences.OnSharedPreferenceChangeListener?,
    ) = delegate.registerOnSharedPreferenceChangeListener(listener)
    override fun unregisterOnSharedPreferenceChangeListener(
      listener: SharedPreferences.OnSharedPreferenceChangeListener?,
    ) = delegate.unregisterOnSharedPreferenceChangeListener(listener)
  }
}
