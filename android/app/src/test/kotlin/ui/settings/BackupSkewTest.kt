package app.oopbot.ui.settings

import app.oopbot.R
import app.oopbot.data.BackupReceiptCode
import app.oopbot.data.BackupReceiptSlot
import app.oopbot.data.BackupReceiptStatus
import app.oopbot.data.BackupReceipts
import app.oopbot.host.EngineVersionReport
import app.oopbot.host.EngineVersionState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BackupSkewTest {
  private val older = EngineVersionReport(EngineVersionState.SKEW_OLDER, "0.5.48", "0.5.49")
  private val newer = EngineVersionReport(EngineVersionState.SKEW_NEWER, "0.5.50", "0.5.49")
  private val match = EngineVersionReport(EngineVersionState.MATCH, "0.5.49", "0.5.49")
  private val empty = BackupReceipts(BackupReceiptSlot.Absent, BackupReceiptSlot.Absent)

  @Test
  fun prominenceAckPerPair() {
    assertFalse(skewProminent(match, empty, null))
    assertTrue(skewProminent(older, empty, null))
    assertFalse(skewProminent(older, empty, older))
    // A changed pair speaks again.
    assertTrue(skewProminent(newer, empty, older))
    val acked = BackupReceipts(
      create = BackupReceiptSlot.Terminal(
        seq = 1,
        status = BackupReceiptStatus.WARNING,
        codes = listOf(BackupReceiptCode.ENGINE_VERSION_SKEW),
        boundState = null,
        skipCount = null,
        retainedPaths = emptyList(),
        backupName = null,
        engineVersion = "0.5.48",
        apkVersion = null,
        finishedAt = 1L,
        acked = true,
      ),
      restore = BackupReceiptSlot.Absent,
    )
    assertFalse(skewProminent(older, acked, null))
    assertTrue(skewProminent(newer, acked, null))
  }

  @Test
  fun deleteSkewTextNamesDirection() {
    assertEquals(R.string.backups_delete_skew_older, deleteSkewStringRes(EngineVersionState.SKEW_OLDER))
    assertEquals(R.string.backups_delete_skew_newer, deleteSkewStringRes(EngineVersionState.SKEW_NEWER))
    assertEquals(R.string.backups_delete_skew_unknown, deleteSkewStringRes(EngineVersionState.UNKNOWN))
  }
}
