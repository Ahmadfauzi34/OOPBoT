package app.oopbot.data

import app.oopbot.host.BackupCredentialsBoundState
import app.oopbot.host.BackupInfo
import app.oopbot.host.EngineVersionReport
import app.oopbot.host.EngineVersionState
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BackupReceiptBatchCTest {
  private fun slot(json: String): BackupReceiptSlot.Terminal = BackupReceiptStore(
    InMemorySharedPreferences(mapOf(BackupReceiptKind.RESTORE.key to json)),
  ).read(BackupReceiptKind.RESTORE) as BackupReceiptSlot.Terminal

  @Test
  fun cleanNamesEveryRepair() {
    // C-08/A-07 duplicate codes, C-10/C-05 counts/stamp negative, C-12/C-13 invalid text.
    val cleaned = cleanBackupReceiptTerminal(
      BackupReceiptTerminal(
        status = BackupReceiptStatus.OK,
        codes = listOf(BackupReceiptCode.REFRESH_FAILED, BackupReceiptCode.REFRESH_FAILED),
        boundState = BackupBoundState.KNOWN,
        skipCount = -1,
        retainedPaths = emptyList(),
        backupName = "not a backup",
        engineVersion = "foreign",
        apkVersion = "also foreign",
        finishedAt = -5L,
        degradedFields = setOf(BackupReceiptField.BOUND_STATE),
        migrationCount = -2,
        corruptConfigCount = -3,
        nonJsonConfigCount = -4,
        skippedLinksCount = -5,
      ),
    )
    assertEquals(BackupReceiptStatus.WARNING, cleaned.status)
    assertEquals(listOf(BackupReceiptCode.REFRESH_FAILED), cleaned.codes)
    assertEquals(0, cleaned.skipCount)
    assertEquals(0, cleaned.migrationCount)
    assertEquals(0L, cleaned.finishedAt)
    assertEquals(null, cleaned.backupName)
    assertEquals(
      setOf(
        BackupReceiptField.CODES,
        BackupReceiptField.SKIP_COUNT,
        BackupReceiptField.MIGRATION_COUNT,
        BackupReceiptField.CORRUPT_CONFIG_COUNT,
        BackupReceiptField.NON_JSON_CONFIG_COUNT,
        BackupReceiptField.SKIPPED_LINKS_COUNT,
        BackupReceiptField.FINISHED_AT,
        BackupReceiptField.BACKUP_NAME,
        BackupReceiptField.ENGINE_VERSION,
        BackupReceiptField.APK_VERSION,
        BackupReceiptField.DEGRADED_FIELDS,
      ),
      cleaned.degradedFields,
    )
    // Absent text/counts stay clean; cleaning-throw stamp reads unknown.
    val absent = cleanBackupReceiptTerminal(
      BackupReceiptTerminal(
        BackupReceiptStatus.OK, emptyList(), null, null, emptyList(), null, null, null, 1L,
      ),
    )
    assertTrue(absent.degradedFields.isEmpty())
    assertEquals(0L, cleaningFailedTerminal(cleaned.copy(finishedAt = -9L)).finishedAt)
  }

  @Test
  fun readBackOkCodedRisesAndNegativeStampsDegrade() {
    // C-07: stored OK with codes reads WARNING prominent, ackable.
    val coded = slot(
      """{"v":1,"state":"terminal","seq":1,"status":"OK","codes":["refresh_failed"],"finishedAt":1}""",
    )
    assertEquals(BackupReceiptStatus.WARNING, coded.status)
    assertTrue(coded.prominent)
    // C-05: negative finishedAt degrades named and reads unknown.
    val negative = slot(
      """{"v":1,"state":"terminal","seq":1,"status":"OK","codes":[],"finishedAt":-3}""",
    )
    assertEquals(0L, negative.finishedAt)
    assertEquals(setOf(BackupReceiptField.FINISHED_AT), negative.degradedFields)
    assertTrue(negative.prominent)
    // C-04: running negative/absent startedAt and invalid name degrade named.
    val running = BackupReceiptStore(
      InMemorySharedPreferences(
        mapOf(
          BackupReceiptKind.CREATE.key to
            """{"v":1,"state":"running","seq":2,"startedAt":-1,"backupName":"bad"}""",
        ),
      ),
    ).read(BackupReceiptKind.CREATE) as BackupReceiptSlot.Running
    assertEquals(0L, running.startedAt)
    assertEquals(null, running.backupName)
    assertEquals(
      setOf(BackupReceiptField.STARTED_AT, BackupReceiptField.BACKUP_NAME),
      running.degradedFields,
    )
    // C-04 absent startedAt degrades the same; absent name stays clean.
    val absentStart = BackupReceiptStore(
      InMemorySharedPreferences(
        mapOf(BackupReceiptKind.CREATE.key to """{"v":1,"state":"running","seq":2}"""),
      ),
    ).read(BackupReceiptKind.CREATE) as BackupReceiptSlot.Running
    assertEquals(0L, absentStart.startedAt)
    assertEquals(setOf(BackupReceiptField.STARTED_AT), absentStart.degradedFields)
  }

  @Test
  fun buildersNameInvalidNameAndEngine() = runBlocking {
    // C-12/C-13: every builder seam drops invalid name/engine named, not silent.
    val foreign = EngineVersionReport(EngineVersionState.MATCH, "foreign", "0.5.49")
    val named = setOf(BackupReceiptField.BACKUP_NAME, BackupReceiptField.ENGINE_VERSION)
    val created = BackupInfo(
      name = "not a backup",
      size = 42,
      createdAt = 1_000L,
      oopbotVersion = null,
      error = null,
      credentialsBoundState = BackupCredentialsBoundState.KNOWN,
    ).receiptTerminal(finishedAt = 2_000L, report = foreign)
    assertEquals(null, created.backupName)
    assertEquals(null, created.engineVersion)
    assertEquals(named, created.degradedFields)
    val generic = receiptTerminal(BackupReceiptStatus.ERROR, "not a backup", 2_000L, foreign)
    assertEquals(null, generic.backupName)
    assertEquals(null, generic.engineVersion)
    assertEquals(named, generic.degradedFields)
    val minimal = minimalCancelledTerminal("not a backup", emptyList(), emptyList(), null, "foreign")
    assertEquals(null, minimal.backupName)
    assertEquals(null, minimal.engineVersion)
    assertEquals(named, minimal.degradedFields)
    // recordFailure both-builds-throw minimal names the invalid name too.
    val recorder = BackupReceiptRecorder(null) { 1_000L }
    recorder.markRunning(BackupReceiptKind.RESTORE, null)
    recordFailure(
      recorder,
      BackupReceiptKind.RESTORE,
      "not a backup",
      null,
      pendingTerminal = { null },
      buildFailure = { _, _, _ -> throw AssertionError("build dead") },
    )
    val failed = recorder.receipts.value.restore as BackupReceiptSlot.Terminal
    assertEquals(null, failed.backupName)
    assertTrue(BackupReceiptField.BACKUP_NAME in failed.degradedFields)
  }

  @Test
  fun storedDuplicatesAndInjectedMarkerDropNamed() {
    // A-30 duplicate degraded markers; duplicate codes; marker drop named.
    val dup = slot(
      """{"v":1,"state":"terminal","seq":1,"status":"WARNING","codes":["refresh_failed","refresh_failed"],""" +
        """"finishedAt":1,"degradedFields":["CODES","CODES"]}""",
    )
    assertEquals(listOf(BackupReceiptCode.REFRESH_FAILED), dup.codes)
    assertEquals(
      setOf(BackupReceiptField.CODES, BackupReceiptField.DEGRADED_FIELDS),
      dup.degradedFields,
    )
    val injected = slot(
      """{"v":1,"state":"terminal","seq":1,"status":"OK","codes":[],"boundState":"KNOWN",""" +
        """"finishedAt":1,"degradedFields":["BOUND_STATE"]}""",
    )
    assertEquals(setOf(BackupReceiptField.DEGRADED_FIELDS), injected.degradedFields)
    assertTrue(injected.prominent)
  }

  @Test
  fun ackRaceNeverAcksNewerTerminalAndThrowIsFailed() {
    // C-19: ack for the seen seq refuses after a newer terminal replaced it.
    val prefs = InMemorySharedPreferences()
    val store = BackupReceiptStore(prefs)
    fun write(status: BackupReceiptStatus) = store.writeTerminal(
      BackupReceiptKind.RESTORE,
      BackupReceiptTerminal(status, emptyList(), null, null, emptyList(), null, null, null, 1L),
    )
    assertEquals(BackupReceiptWrite.Written(1), write(BackupReceiptStatus.ERROR))
    assertEquals(BackupReceiptWrite.Written(2), write(BackupReceiptStatus.ERROR))
    assertEquals(BackupReceiptWrite.Failed, store.ack(BackupReceiptKind.RESTORE, expectedSeq = 1))
    assertFalse((store.read(BackupReceiptKind.RESTORE) as BackupReceiptSlot.Terminal).acked)
    assertEquals(BackupReceiptWrite.Written(2), store.ack(BackupReceiptKind.RESTORE, expectedSeq = 2))
    assertTrue((store.read(BackupReceiptKind.RESTORE) as BackupReceiptSlot.Terminal).acked)
    // C-17: a throwing prefs read is Failed by name, never propagated.
    val throwing = object : android.content.SharedPreferences by InMemorySharedPreferences() {
      override fun getString(key: String?, defValue: String?): String? = error("boom")
    }
    assertEquals(
      BackupReceiptWrite.Failed,
      BackupReceiptStore(throwing).ack(BackupReceiptKind.RESTORE, expectedSeq = 2),
    )
  }

  @Test
  fun recorderAckClearsAckedWriteFailed() {
    // C-16: acked terminal with session writeFailed clears on a written ack.
    val prefs = InMemorySharedPreferences()
    val store = BackupReceiptStore(prefs)
    val recorder = BackupReceiptRecorder(store) { 1_000L }
    recorder.writeTerminal(
      BackupReceiptKind.RESTORE,
      receiptTerminal(BackupReceiptStatus.ERROR, "backup-1.tar.gz", 2_000L),
    )
    recorder.ack(BackupReceiptKind.RESTORE)
    var restore = recorder.receipts.value.restore as BackupReceiptSlot.Terminal
    assertTrue(restore.acked)
    recorder.nameWriteFailed(BackupReceiptKind.RESTORE)
    assertEquals(setOf(BackupReceiptKind.RESTORE), recorder.receipts.value.writeFailed)
    recorder.ack(BackupReceiptKind.RESTORE)
    restore = recorder.receipts.value.restore as BackupReceiptSlot.Terminal
    assertTrue(restore.acked)
    assertTrue(recorder.receipts.value.writeFailed.isEmpty())
  }

  @Test
  fun recorderAckThrowNamedAndRaceStaysUnnamed() {
    // C-17 recorder level: a throwing ack write names writeFailed, never propagates.
    val backing = InMemorySharedPreferences()
    var editThrows = false
    val prefs = object : android.content.SharedPreferences by backing {
      override fun edit(): android.content.SharedPreferences.Editor {
        if (editThrows) error("boom")
        return backing.edit()
      }
    }
    val recorder = BackupReceiptRecorder(BackupReceiptStore(prefs)) { 1_000L }
    recorder.writeTerminal(
      BackupReceiptKind.RESTORE,
      receiptTerminal(BackupReceiptStatus.ERROR, "backup-1.tar.gz", 2_000L),
    )
    editThrows = true
    recorder.ack(BackupReceiptKind.RESTORE)
    var restore = recorder.receipts.value.restore as BackupReceiptSlot.Terminal
    assertFalse(restore.acked)
    assertTrue(restore.prominent)
    assertEquals(setOf(BackupReceiptKind.RESTORE), recorder.receipts.value.writeFailed)

    // C-19 recorder level: a newer terminal landing mid-ack stays unacked and unnamed.
    val raceBacking = InMemorySharedPreferences()
    var armed = false
    var raceRecorder: BackupReceiptRecorder? = null
    val racePrefs = object : android.content.SharedPreferences by raceBacking {
      override fun getString(key: String?, defValue: String?): String? {
        if (armed) {
          armed = false
          raceRecorder?.writeTerminal(
            BackupReceiptKind.RESTORE,
            receiptTerminal(BackupReceiptStatus.ERROR, "backup-2.tar.gz", 3_000L),
          )
        }
        return raceBacking.getString(key, defValue)
      }
    }
    val racer = BackupReceiptRecorder(BackupReceiptStore(racePrefs)) { 1_000L }
    raceRecorder = racer
    racer.writeTerminal(
      BackupReceiptKind.RESTORE,
      receiptTerminal(BackupReceiptStatus.ERROR, "backup-1.tar.gz", 2_000L),
    )
    armed = true
    racer.ack(BackupReceiptKind.RESTORE)
    restore = racer.receipts.value.restore as BackupReceiptSlot.Terminal
    assertEquals(2L, restore.seq)
    assertFalse(restore.acked)
    assertTrue(racer.receipts.value.writeFailed.isEmpty())
  }
}
