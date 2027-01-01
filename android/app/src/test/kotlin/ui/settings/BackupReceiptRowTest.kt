package app.oopbot.ui.settings

import app.oopbot.data.BackupReceiptCode
import app.oopbot.data.BackupReceiptField
import app.oopbot.data.BackupReceiptSlot
import app.oopbot.data.BackupReceiptStatus
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BackupReceiptRowTest {
  private fun terminal(
    status: BackupReceiptStatus = BackupReceiptStatus.OK,
    acked: Boolean = false,
    degraded: Set<BackupReceiptField> = emptySet(),
    backupName: String? = "backup-1.tar.gz",
  ) = BackupReceiptSlot.Terminal(
    seq = 3,
    status = status,
    codes = listOf(BackupReceiptCode.UNKNOWN_CODE),
    boundState = null,
    skipCount = null,
    retainedPaths = emptyList(),
    backupName = backupName,
    engineVersion = null,
    apkVersion = null,
    finishedAt = 2_000L,
    acked = acked,
    degradedFields = degraded,
  )

  @Test
  fun absentHidesUnlessWriteFailedAndRunningUnreadableNameThemselves() {
    val absent = BackupReceiptRow.of(BackupReceiptSlot.Absent, writeFailed = false, listedNames = emptySet())
    assertEquals(BackupReceiptRowState.HIDDEN, absent.state)
    assertFalse(absent.prominent)

    val absentFailed = BackupReceiptRow.of(BackupReceiptSlot.Absent, writeFailed = true, listedNames = null)
    assertEquals(BackupReceiptRowState.ABSENT_NOT_SAVED, absentFailed.state)
    assertTrue(absentFailed.prominent)
    assertFalse(absentFailed.ackOffered)

    val running = BackupReceiptRow.of(
      BackupReceiptSlot.Running(seq = 2, startedAt = 1_000L, backupName = "backup-1.tar.gz"),
      writeFailed = false,
      listedNames = setOf("backup-1.tar.gz"),
    )
    assertEquals(BackupReceiptRowState.RUNNING, running.state)
    assertTrue(running.prominent)
    assertFalse(running.ackOffered)
    assertFalse(running.nameGone)

    val unreadable = BackupReceiptRow.of(BackupReceiptSlot.Unreadable, writeFailed = false, listedNames = null)
    assertEquals(BackupReceiptRowState.UNREADABLE, unreadable.state)
    assertTrue(unreadable.prominent)
    assertFalse(unreadable.ackOffered)
  }

  @Test
  fun terminalProminenceAckAndWriteFailure() {
    // Batch C: a coded OK slot is prominent with ack offered, same as WARNING.
    val ok = BackupReceiptRow.of(terminal(), writeFailed = false, listedNames = setOf("backup-1.tar.gz"))
    assertEquals(BackupReceiptRowState.OK, ok.state)
    assertTrue(ok.prominent)
    assertTrue(ok.ackOffered)

    for (status in listOf(BackupReceiptStatus.WARNING, BackupReceiptStatus.ERROR, BackupReceiptStatus.UNKNOWN)) {
      val row = BackupReceiptRow.of(terminal(status), writeFailed = false, listedNames = null)
      assertTrue("$status prominent", row.prominent)
      assertTrue("$status ack offered", row.ackOffered)
    }

    val degraded = BackupReceiptRow.of(
      terminal(degraded = setOf(BackupReceiptField.CODES)),
      writeFailed = false,
      listedNames = null,
    )
    assertTrue(degraded.prominent)
    assertTrue(degraded.ackOffered)

    val acked = BackupReceiptRow.of(
      terminal(BackupReceiptStatus.ERROR, acked = true),
      writeFailed = false,
      listedNames = null,
    )
    assertFalse(acked.prominent)
    assertFalse(acked.ackOffered)

    // A refused durable write stays prominent and named; acked + write-failed stays ackable.
    val notSaved = BackupReceiptRow.of(
      terminal(BackupReceiptStatus.ERROR, acked = true),
      writeFailed = true,
      listedNames = null,
    )
    assertTrue(notSaved.prominent)
    assertTrue(notSaved.writeFailed)
    assertTrue(notSaved.ackOffered)
  }

  @Test
  fun nameGoneOnlyWhenLiveListLoadedAndMissing() {
    assertTrue(BackupReceiptRow.of(terminal(), writeFailed = false, listedNames = emptySet()).nameGone)
    assertFalse(
      BackupReceiptRow.of(terminal(), writeFailed = false, listedNames = setOf("backup-1.tar.gz")).nameGone,
    )
    // An unloaded or failed list never claims the backup is gone.
    assertFalse(BackupReceiptRow.of(terminal(), writeFailed = false, listedNames = null).nameGone)
    assertFalse(
      BackupReceiptRow.of(terminal(backupName = null), writeFailed = false, listedNames = emptySet()).nameGone,
    )
  }

  @Test
  fun everyCodeHasCaptionAndForeignCodeIsUnrecognized() {
    for (code in BackupReceiptCode.entries) {
      assertEquals(
        code.name,
        BackupReceiptCodeCaption.valueOf(code.name).textRes,
        BackupReceiptCodeCaption.of(code).textRes,
      )
    }
    assertEquals(
      BackupReceiptCodeCaption.UNKNOWN_CODE,
      BackupReceiptCodeCaption.of(BackupReceiptCode.fromWire("future_code")),
    )
  }

  @Test
  fun missingStampIsUnknownTimeNeverEpoch() {
    // Audit #218 L1: absent/wrong-typed stamps parse to 0 and must not render as 1970.
    assertFalse(receiptStampKnown(0L))
    assertFalse(receiptStampKnown(-1L))
    assertTrue(receiptStampKnown(1L))
  }
}
