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
    kind,
    BackupReceiptTerminal(
      status = status,
      codes = listOf(BackupReceiptCode.ROLLBACK_INCOMPLETE),
      boundState = BackupBoundState.KNOWN,
      skipCount = 2,
      retainedPaths = listOf("/home/.oopbot.old-1"),
      backupName = "backup-1.tar.gz",
      engineVersion = "0.5.49",
      apkVersion = "0.5.49",
      finishedAt = finishedAt,
    ),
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
    // Batch C: stored OK with codes reads back WARNING prominent, same as clean.
    assertEquals(BackupReceiptStatus.WARNING, created.status)
    assertTrue(created.prominent)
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
      listOf(BackupReceiptCode.STAGING_RETAINED, BackupReceiptCode.UNKNOWN_CODE),
      degraded.codes,
    )
    assertEquals(BackupBoundState.UNREADABLE, degraded.boundState)
    assertEquals(null, degraded.skipCount)
    assertEquals(
      setOf(BackupReceiptField.BOUND_STATE, BackupReceiptField.SKIP_COUNT, BackupReceiptField.BACKUP_NAME),
      degraded.degradedFields,
    )
    assertTrue(degraded.prominent)
    assertEquals(listOf("/ab"), degraded.retainedPaths)
    assertEquals(null, degraded.backupName)

    val future = BackupReceiptStore(
      InMemorySharedPreferences(mapOf(BackupReceiptKind.CREATE.key to """{"v":99,"state":"terminal"}""")),
    )
    assertEquals(BackupReceiptSlot.Unreadable, future.read(BackupReceiptKind.CREATE))
  }

  @Test
  fun injectedBoundMarkerWithoutCodeDropsOnReadBack() {
    val store = BackupReceiptStore(
      InMemorySharedPreferences(
        mapOf(
          BackupReceiptKind.CREATE.key to
            """{"v":1,"state":"terminal","seq":1,"status":"WARNING","codes":[],"boundState":"UNREADABLE","finishedAt":1,"degradedFields":["BOUND_STATE"]}""",
        ),
      ),
    )
    val slot = store.read(BackupReceiptKind.CREATE) as BackupReceiptSlot.Terminal
    // Batch C: the injected marker drop is named, not silent.
    assertEquals(setOf(BackupReceiptField.DEGRADED_FIELDS), slot.degradedFields)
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

  @Test
  fun foreignAndWrongTypedFieldsDegradeByNameSeqNeverBackwards() {
    // M1 grid: status asing tidak menenggelamkan codes/stempel/seq, dan seq tak mundur.
    val prefs = InMemorySharedPreferences(
      mapOf(
        BackupReceiptKind.CREATE.key to
          """{"v":1,"state":"terminal","seq":7,"status":"PARTIAL","codes":["staging_retained"],"finishedAt":9}""",
      ),
    )
    val store = BackupReceiptStore(prefs)
    val partial = store.read(BackupReceiptKind.CREATE) as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.UNKNOWN, partial.status)
    assertEquals(listOf(BackupReceiptCode.STAGING_RETAINED), partial.codes)
    assertEquals(7L, partial.seq)
    assertEquals(9L, partial.finishedAt)
    assertEquals(setOf(BackupReceiptField.STATUS), partial.degradedFields)
    assertTrue(partial.prominent)

    assertEquals(BackupReceiptWrite.Written(8), store.markRunning(BackupReceiptKind.CREATE, 10L, null))

    fun slot(json: String): BackupReceiptSlot.Terminal = BackupReceiptStore(
      InMemorySharedPreferences(mapOf(BackupReceiptKind.RESTORE.key to json)),
    ).read(BackupReceiptKind.RESTORE) as BackupReceiptSlot.Terminal

    // Absent codes (old record) read clean; wrong-typed codes degrade by name.
    val codesAbsent = slot("""{"v":1,"state":"terminal","seq":1,"status":"OK","finishedAt":1}""")
    assertEquals(emptyList<BackupReceiptCode>(), codesAbsent.codes)
    assertEquals(emptySet<BackupReceiptField>(), codesAbsent.degradedFields)
    assertFalse(codesAbsent.prominent)
    val codesWrong = slot("""{"v":1,"state":"terminal","seq":1,"status":"OK","codes":"x","finishedAt":1}""")
    assertEquals(setOf(BackupReceiptField.CODES), codesWrong.degradedFields)
    val codesEmpty = slot("""{"v":1,"state":"terminal","seq":1,"status":"OK","codes":[],"finishedAt":1}""")
    assertEquals(emptySet<BackupReceiptField>(), codesEmpty.degradedFields)
    assertFalse(codesEmpty.prominent)

    // Stored degraded markers read back; a malformed list degrades by name.
    val marked = slot(
      """{"v":1,"state":"terminal","seq":1,"status":"WARNING","codes":["bound_unreadable"],"boundState":"UNREADABLE","finishedAt":1,"degradedFields":["BOUND_STATE"]}""",
    )
    assertEquals(setOf(BackupReceiptField.BOUND_STATE), marked.degradedFields)
    // Injected marker on a readable bound drops named (Batch C).
    val injected = slot(
      """{"v":1,"state":"terminal","seq":1,"status":"OK","codes":[],"boundState":"KNOWN","finishedAt":1,"degradedFields":["BOUND_STATE"]}""",
    )
    assertEquals(setOf(BackupReceiptField.DEGRADED_FIELDS), injected.degradedFields)
    assertTrue(injected.prominent)
    val malformed = slot(
      """{"v":1,"state":"terminal","seq":1,"status":"OK","codes":[],"finishedAt":1,"degradedFields":"x"}""",
    )
    assertEquals(setOf(BackupReceiptField.DEGRADED_FIELDS), malformed.degradedFields)

    // bound absen tetap null; stempel tipe-salah bernama, bukan epoch menyamar.
    val boundAbsent = slot("""{"v":1,"state":"terminal","seq":1,"status":"OK","codes":[],"finishedAt":"soon"}""")
    assertEquals(null, boundAbsent.boundState)
    assertEquals(0L, boundAbsent.finishedAt)
    assertEquals(setOf(BackupReceiptField.FINISHED_AT), boundAbsent.degradedFields)

    // state asing bukan terminal polos; versi bukan int persis 1 bukan v1.
    val futureState = slot("""{"v":1,"state":"future","seq":3,"status":"OK","codes":[],"finishedAt":1}""")
    assertEquals(setOf(BackupReceiptField.STATE), futureState.degradedFields)
    assertTrue(futureState.prominent)
    for (version in listOf("1.9", "1.0", "\"1\"")) {
      val storeV = BackupReceiptStore(
        InMemorySharedPreferences(
          mapOf(BackupReceiptKind.CREATE.key to """{"v":$version,"state":"terminal","seq":5}"""),
        ),
      )
      assertEquals(BackupReceiptSlot.Unreadable, storeV.read(BackupReceiptKind.CREATE))
      // Seq tetap terpulihkan dari record terparse: tak mundur.
      assertEquals(BackupReceiptWrite.Written(6), storeV.markRunning(BackupReceiptKind.CREATE, 1L, null))
    }

    // codes dibatasi simetris retainedPaths.
    val many = (1..100).joinToString(",") { "\"future_$it\"" }
    val capped = slot("""{"v":1,"state":"terminal","seq":1,"status":"WARNING","codes":[$many],"finishedAt":1}""")
    assertEquals(listOf(BackupReceiptCode.UNKNOWN_CODE), capped.codes)
    assertTrue(BackupReceiptField.CODES in capped.degradedFields)
  }

  @Test
  fun ackNonTerminalFailsAndNonStringValueIsUnreadableNotCrash() {
    // L1: ack absen/running/unreadable bukan Written palsu.
    val store = BackupReceiptStore(InMemorySharedPreferences())
    assertEquals(BackupReceiptWrite.Failed, store.ack(BackupReceiptKind.CREATE))
    store.markRunning(BackupReceiptKind.CREATE, 1L, null)
    assertEquals(BackupReceiptWrite.Failed, store.ack(BackupReceiptKind.CREATE))
    assertTrue(store.read(BackupReceiptKind.CREATE) is BackupReceiptSlot.Running)

    // L2: nilai prefs bukan String (semantik Android melempar ClassCastException).
    val throwing = object : android.content.SharedPreferences by InMemorySharedPreferences() {
      override fun getString(key: String?, defValue: String?): String? = throw ClassCastException("not a String")
    }
    val corrupt = BackupReceiptStore(throwing)
    assertEquals(BackupReceiptSlot.Unreadable, corrupt.read(BackupReceiptKind.RESTORE))
    assertEquals(BackupReceiptWrite.Failed, corrupt.ack(BackupReceiptKind.RESTORE))
  }

  @Test
  fun injectedNameAndVersionDegradeByNameNeverVerbatim() {
    // Audit #218 M1 probe: hand-injected JSON free text must not survive parse.
    val prefs = InMemorySharedPreferences(
      mapOf(
        BackupReceiptKind.CREATE.key to
          """{"v":1,"state":"terminal","seq":3,"status":"OK","codes":[],"finishedAt":9,""" +
          """"backupName":"INJECTED free text auth.json","engineVersion":"9.9.9 INJECTED","apkVersion":"x"}""",
        BackupReceiptKind.RESTORE.key to
          """{"v":1,"state":"running","seq":2,"backupName":"INJECTED free text auth.json"}""",
      ),
    )
    val store = BackupReceiptStore(prefs)
    val terminal = store.read(BackupReceiptKind.CREATE) as BackupReceiptSlot.Terminal
    assertEquals(null, terminal.backupName)
    assertEquals(null, terminal.engineVersion)
    assertEquals(null, terminal.apkVersion)
    assertEquals(
      setOf(
        BackupReceiptField.BACKUP_NAME,
        BackupReceiptField.ENGINE_VERSION,
        BackupReceiptField.APK_VERSION,
      ),
      terminal.degradedFields,
    )
    assertTrue(terminal.prominent)
    val running = store.read(BackupReceiptKind.RESTORE) as BackupReceiptSlot.Running
    assertEquals(null, running.backupName)
    assertEquals(0L, running.startedAt)
  }

  @Test
  fun absurdVersionLengthDegradesByNameOnRead() {
    // Re-audit #218 Low1: pattern-valid but 100k-char versions must not render whole.
    val huge = "1.0.0-" + "a".repeat(100_000)
    val prefs = InMemorySharedPreferences(
      mapOf(
        BackupReceiptKind.CREATE.key to
          """{"v":1,"state":"terminal","seq":3,"status":"OK","codes":[],"finishedAt":9,""" +
          """"engineVersion":"$huge","apkVersion":"$huge"}""",
      ),
    )
    val terminal = BackupReceiptStore(prefs).read(BackupReceiptKind.CREATE) as BackupReceiptSlot.Terminal
    assertEquals(null, terminal.engineVersion)
    assertEquals(null, terminal.apkVersion)
    assertEquals(
      setOf(BackupReceiptField.ENGINE_VERSION, BackupReceiptField.APK_VERSION),
      terminal.degradedFields,
    )
    assertTrue(terminal.prominent)
  }

  @Test
  fun unknownStatusReadsBackCleanAndLongRetainedDrops() {
    // Formal #86: stored UNKNOWN reads back clean; over-long retained drops whole, named.
    val unknown = BackupReceiptStore(
      InMemorySharedPreferences(
        mapOf(
          BackupReceiptKind.CREATE.key to
            "{\"v\":1,\"state\":\"terminal\",\"seq\":1,\"status\":\"UNKNOWN\",\"codes\":[],\"finishedAt\":1}",
        ),
      ),
    ).read(BackupReceiptKind.CREATE) as BackupReceiptSlot.Terminal
    assertEquals(BackupReceiptStatus.UNKNOWN, unknown.status)
    assertEquals(emptySet<BackupReceiptField>(), unknown.degradedFields)
    val longPath = "/" + "a".repeat(300)
    val retained = BackupReceiptStore(
      InMemorySharedPreferences(
        mapOf(
          BackupReceiptKind.CREATE.key to
            "{\"v\":1,\"state\":\"terminal\",\"seq\":1,\"status\":\"WARNING\",\"codes\":[],\"finishedAt\":1," +
            "\"retainedPaths\":[\"$longPath\",\"/home/.oopbot/auth.json\"]}",
        ),
      ),
    ).read(BackupReceiptKind.CREATE) as BackupReceiptSlot.Terminal
    assertEquals(listOf("/home/.oopbot/auth.json"), retained.retainedPaths)
    assertEquals(setOf(BackupReceiptField.RETAINED_PATHS), retained.degradedFields)
  }

  @Test
  fun storeCodesFilterBeforeCapAndSkipOverflowDegrades() {
    // KAMBUHAN-kelas permukaan store (audit #226): same buried-code/overflow cells as the wire.
    val codes = (0 until 16).joinToString(",") { it.toString() }
    val repeated = (0 until 16).joinToString(",") { "\"future_code\"" }
    fun read(json: String) = BackupReceiptStore(
      InMemorySharedPreferences(mapOf(BackupReceiptKind.CREATE.key to json)),
    ).read(BackupReceiptKind.CREATE) as BackupReceiptSlot.Terminal
    val buried = read(
      "{\"v\":1,\"state\":\"terminal\",\"seq\":1,\"status\":\"WARNING\"," +
        "\"codes\":[$codes,\"best_effort_failed\"],\"skipCount\":3000000000,\"finishedAt\":1}",
    )
    assertEquals(listOf(BackupReceiptCode.BEST_EFFORT_FAILED), buried.codes)
    assertEquals(null, buried.skipCount)
    assertEquals(
      setOf(BackupReceiptField.CODES, BackupReceiptField.SKIP_COUNT),
      buried.degradedFields,
    )
    val distinct = read(
      "{\"v\":1,\"state\":\"terminal\",\"seq\":1,\"status\":\"WARNING\"," +
        "\"codes\":[$repeated,\"best_effort_failed\"],\"finishedAt\":1}",
    )
    assertEquals(
      listOf(BackupReceiptCode.BEST_EFFORT_FAILED, BackupReceiptCode.UNKNOWN_CODE),
      distinct.codes,
    )
  }

  @Test
  fun readBackKnownCodeWinsCapAndCutsDegradeByName() {
    fun slot(json: String): BackupReceiptSlot.Terminal = BackupReceiptStore(
      InMemorySharedPreferences(mapOf(BackupReceiptKind.RESTORE.key to json)),
    ).read(BackupReceiptKind.RESTORE) as BackupReceiptSlot.Terminal
    // Formal #101: bound_unreadable behind 16 foreign strings survives with its marker.
    val foreign = (0..15).joinToString(",") { "\"future_$it\"" }
    val bound = slot(
      "{\"v\":1,\"state\":\"terminal\",\"seq\":1,\"status\":\"WARNING\"," +
        "\"codes\":[$foreign,\"bound_unreadable\"],\"boundState\":\"UNREADABLE\"," +
        "\"finishedAt\":1,\"degradedFields\":[\"BOUND_STATE\"]}",
    )
    assertEquals(BackupReceiptCode.BOUND_UNREADABLE, bound.codes.first())
    assertEquals(2, bound.codes.size)
    assertTrue(BackupReceiptField.BOUND_STATE in bound.degradedFields)
    assertTrue(BackupReceiptField.CODES in bound.degradedFields)
    // Stored retained tail cut degrades by name.
    val paths = (0..16).joinToString(",") { "\"/tmp/kept-$it\"" }
    val retained = slot(
      "{\"v\":1,\"state\":\"terminal\",\"seq\":1,\"status\":\"WARNING\",\"codes\":[]," +
        "\"retainedPaths\":[$paths],\"finishedAt\":1}",
    )
    assertEquals(16, retained.retainedPaths.size)
    assertTrue(BackupReceiptField.RETAINED_PATHS in retained.degradedFields)
    assertTrue(retained.prominent)
  }
}
