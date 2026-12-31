package app.oopbot.app

import android.app.Application
import android.content.Context
import androidx.test.core.app.ApplicationProvider
import app.oopbot.data.BackupReceiptKind
import app.oopbot.data.BackupReceiptSlot
import app.oopbot.data.BackupReceiptWrite
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * Pins the D2 AppGraph wiring seam: the real receipt store lives in the app `oopbot` preferences file (the same
 * file Preferences uses), so a receipt written by one store instance reads back from a fresh one, as after a
 * process restart. Building the whole AppGraph is not exercised here; the one-line pass into ConfigBackups is
 * compile- and review-verified.
 */
@RunWith(RobolectricTestRunner::class)
@Config(manifest = Config.NONE, application = Application::class, sdk = [35])
class BackupReceiptStoreWiringTest {
  private val context: Context = ApplicationProvider.getApplicationContext()

  @Before
  fun clearReceiptPrefs() {
    context.getSharedPreferences("oopbot", Context.MODE_PRIVATE).edit().clear().commit()
  }

  @After
  fun clearReceiptPrefsAfter() {
    clearReceiptPrefs()
  }

  @Test
  fun storeWritesToOopbotPrefsAndFreshInstanceReadsItBack() {
    val store = backupReceiptStore(context)
    assertEquals(BackupReceiptSlot.Absent, store.read(BackupReceiptKind.CREATE))
    assertEquals(BackupReceiptSlot.Absent, store.read(BackupReceiptKind.RESTORE))

    assertEquals(
      BackupReceiptWrite.Written(1),
      store.markRunning(BackupReceiptKind.CREATE, startedAt = 1_000L, backupName = "backup-1.tar.gz"),
    )

    // A fresh store over the same file, as after a restart, reads the running marker back as unknown-outcome.
    val reopened = backupReceiptStore(context)
    assertEquals(
      BackupReceiptSlot.Running(seq = 1, startedAt = 1_000L, backupName = "backup-1.tar.gz"),
      reopened.read(BackupReceiptKind.CREATE),
    )
    // The other slot stays absent, not filled by the create write.
    assertEquals(BackupReceiptSlot.Absent, reopened.read(BackupReceiptKind.RESTORE))

    // The slot key lives in the `oopbot` file by that exact name, and in no other preferences file.
    assertTrue(context.getSharedPreferences("oopbot", Context.MODE_PRIVATE).contains("lastCreateReceipt"))
    assertFalse(context.getSharedPreferences("backup-receipts", Context.MODE_PRIVATE).contains("lastCreateReceipt"))
  }
}
