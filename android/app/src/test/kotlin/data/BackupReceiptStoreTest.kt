package app.oopbot.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BackupReceiptStoreTest {
  private fun terminal(
    store: BackupReceiptStore,
    kind: BackupReceiptKind = BackupReceiptKind.RESTORE,
    status: BackupReceiptStatus = BackupReceiptStatus.WARNING,
    finishedAt: Long = 1_000L,
  ) = store.writeTerminal(
    kind = kind,
    status = status,
    codes = listOf(BackupReceiptCode.ROLLBACK_INCOMPLETE),
    boundState = BackupBoundState.KNOWN,
    skipCount = 2,
    retainedPaths = listOf("/home/.oopbot.old-1"),
    backupName = "backup-1.tar.gz",
    engineVersion = "0.5.49",
    apkVersion = "0.5.49",
    finishedAt = finishedAt,
  )

  @Test
  fun roundtripTwoSlotsAndSeqRisesOnIdenticalReplace() {
    val prefs = InMemorySharedPreferences()
    val store = BackupReceiptStore(prefs)
    assertEquals(BackupReceiptSlot.Absent, store.read(BackupReceiptKind.CREATE))

    assertEquals(BackupReceiptWrite.Written(1), terminal(store))
    assertEquals(BackupReceiptWrite.Written(1), terminal(store, BackupReceiptKind.CREATE, BackupReceiptStatus.OK))
    // Identical content, clock moved backwards: seq still proves replacement.
    assertEquals(BackupReceiptWrite.Written(2), terminal(store, finishedAt = 500L))

    val restored = BackupReceiptStore(prefs).read(BackupReceiptKind.RESTORE) as BackupReceiptSlot.Terminal
    assertEquals(2L, restored.seq)
    assertEquals(BackupReceiptStatus.WARNING, restored.status)
    assertEquals(listOf(BackupReceiptCode.ROLLBACK_INCOMPLETE), restored.codes)
    assertEquals(BackupBoundState.KNOWN, restored.boundState)
    assertEquals(2, restored.skipCount)
    assertEquals(listOf("/home/.oopbot.old-1"), restored.retainedPaths)
    assertEquals("0.5.49", restored.engineVersion)
    assertEquals("0.5.49", restored.apkVersion)
    assertTrue(restored.prominent)
    val created = store.read(BackupReceiptKind.CREATE) as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.OK, created.status)
    assertFalse(created.prominent)
  }

  @Test
  fun runningReplacesOldReceiptWithUnknownAndAckKeepsRecord() {
    val store = BackupReceiptStore(InMemorySharedPreferences())
    terminal(store)
    assertEquals(BackupReceiptWrite.Written(2), store.markRunning(BackupReceiptKind.RESTORE, 2_000L, "b.tar.gz"))
    val running = store.read(BackupReceiptKind.RESTORE) as BackupReceiptSlot.Running
    assertEquals(2L, running.seq)

    terminal(store, status = BackupReceiptStatus.ERROR, finishedAt = 3_000L)
    assertTrue((store.read(BackupReceiptKind.RESTORE) as BackupReceiptSlot.Terminal).prominent)
    store.ack(BackupReceiptKind.RESTORE)
    val acked = store.read(BackupReceiptKind.RESTORE) as BackupReceiptSlot.Terminal
    assertTrue(acked.acked)
    assertFalse(acked.prominent)
    assertEquals(BackupReceiptStatus.ERROR, acked.status)
  }

  @Test
  fun corruptUnreadableUnknownCodeDegradesPerField() {
    val prefs = InMemorySharedPreferences(
      mapOf(
        BackupReceiptKind.CREATE.key to "{not json",
        BackupReceiptKind.RESTORE.key to
          """{"v":1,"state":"terminal","seq":7,"status":"WARNING","codes":["future_code","staging_retained"],""" +
          """"boundState":"FUTURE","skipCount":"x","retainedPaths":["/a\u0007b"],"backupName":"n","finishedAt":9,"note":"<script>"}""",
      ),
    )
    val store = BackupReceiptStore(prefs)
    assertEquals(BackupReceiptSlot.Unreadable, store.read(BackupReceiptKind.CREATE))
    val degraded = store.read(BackupReceiptKind.RESTORE) as BackupReceiptSlot.Terminal
    assertEquals(7L, degraded.seq)
    assertEquals(BackupReceiptStatus.WARNING, degraded.status)
    assertEquals(
      listOf(BackupReceiptCode.UNKNOWN_CODE, BackupReceiptCode.STAGING_RETAINED),
      degraded.codes,
    )
    assertEquals(null, degraded.boundState)
    assertEquals(null, degraded.skipCount)
    assertEquals(listOf("/ab"), degraded.retainedPaths)

    val future = BackupReceiptStore(
      InMemorySharedPreferences(mapOf(BackupReceiptKind.CREATE.key to """{"v":99,"state":"terminal"}""")),
    )
    assertEquals(BackupReceiptSlot.Unreadable, future.read(BackupReceiptKind.CREATE))
  }

  @Test
  fun failedCommitIsNamedNotSilent() {
    val failing = object : android.content.SharedPreferences by InMemorySharedPreferences() {
      override fun edit(): android.content.SharedPreferences.Editor {
        val delegate = InMemorySharedPreferences().edit()
        return object : android.content.SharedPreferences.Editor by delegate {
          override fun putString(key: String?, value: String?): android.content.SharedPreferences.Editor {
            delegate.putString(key, value)
            return this
          }

          override fun commit(): Boolean = false
        }
      }
    }
    assertEquals(BackupReceiptWrite.Failed, terminal(BackupReceiptStore(failing)))
  }
}
