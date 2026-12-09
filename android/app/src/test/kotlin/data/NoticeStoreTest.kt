package app.oopbot.data

import app.oopbot.core.model.AppNotice
import app.oopbot.core.model.NoticeLevel
import app.oopbot.core.model.SavedNotice
import java.util.concurrent.Executor
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class NoticeStoreTest {
  @get:Rule
  val folder = TemporaryFolder()

  private val now = Executor(Runnable::run)
  private val dir get() = folder.root.resolve("notices")

  private val first = SavedNotice(NoticeLevel.Info, "Sandbox ready", after = null, afterRun = true)
  private val second =
    SavedNotice(NoticeLevel.Error, "Blocked write:\n  .env", after = 1_700_000_000_123, afterRun = false)
  private val own =
    SavedNotice(NoticeLevel.Warning, "", after = 1_700_000_000_456, afterRun = true, AppNotice.ConnectionLost)

  private val keyed =
    SavedNotice(NoticeLevel.Info, "Keyed", after = 1_700_000_000_789, afterRun = false, afterKey = "m2")

  @Test
  fun noticesSurviveARestartPerSession() {
    NoticeStore(dir, now).put("/s/a.jsonl", listOf(first, second, own))

    val restarted = NoticeStore(dir, now)
    assertEquals(listOf(first, second, own), restarted.load("/s/a.jsonl"))
    assertEquals(emptyList<SavedNotice>(), restarted.load("/s/b.jsonl"))
  }

  @Test
  fun noticesSavedBeforeOopbotHadNoticesOfItsOwnStillLoad() {
    NoticeStore(dir, now).put("/s/a.jsonl", listOf(first))
    val file = dir.listFiles().orEmpty().single()
    file.writeText("""[{"level":"Info","message":"Sandbox ready","after":null,"afterRun":true}]""")

    assertEquals(listOf(first), NoticeStore(dir, now).load("/s/a.jsonl"))
  }

  @Test
  fun noticesKeepTheirMessageKeyAcrossARestart() {
    NoticeStore(dir, now).put("/s/a.jsonl", listOf(keyed))

    assertEquals(listOf(keyed), NoticeStore(dir, now).load("/s/a.jsonl"))
  }

  @Test
  fun noticesSavedBeforeMessageKeysStillLoad() {
    NoticeStore(dir, now).put("/s/a.jsonl", listOf(keyed))
    val file = dir.listFiles().orEmpty().single()
    file.writeText("""[{"level":"Info","message":"Keyed","after":1700000000789,"afterRun":false}]""")

    assertEquals(listOf(keyed.copy(afterKey = null)), NoticeStore(dir, now).load("/s/a.jsonl"))
  }

  @Test
  fun sqliteStoreKeepsMessageKeys() {
    val dbFile = folder.newFile("notices-keys.db")

    JdbcSqlDb(dbFile).use { sqlDb ->
      val store = NoticeStore(db = OopbotDatabase(sqlDb, now), dir = dir, writer = now)
      store.put("/s/a.jsonl", listOf(keyed))

      val reopened = NoticeStore(db = OopbotDatabase(sqlDb, now), dir = dir, writer = now)
      assertEquals(listOf(keyed), reopened.load("/s/a.jsonl"))
    }
  }

  @Test
  fun deletedSessionsLoseTheirNoticesAndTheirFiles() {
    val store = NoticeStore(dir, now)
    store.put("/s/a.jsonl", listOf(first))
    store.put("/s/b.jsonl", listOf(second))

    store.delete(listOf("/s/a.jsonl"))

    assertEquals(emptyList<SavedNotice>(), store.load("/s/a.jsonl"))
    val restarted = NoticeStore(dir, now)
    assertEquals(emptyList<SavedNotice>(), restarted.load("/s/a.jsonl"))
    assertEquals(listOf(second), restarted.load("/s/b.jsonl"))
    assertEquals(1, dir.listFiles().orEmpty().size)
  }

  @Test
  fun anUnreadableFileLoadsAsNoNotices() {
    NoticeStore(dir, now).put("/s/a.jsonl", listOf(first))
    val file = dir.listFiles().orEmpty().single()

    file.writeText("""[{"level":"Info","message":"cut""")
    assertEquals(emptyList<SavedNotice>(), NoticeStore(dir, now).load("/s/a.jsonl"))

    file.writeText("""[{"level":"Debug","message":"x","after":null,"afterRun":true}]""")
    assertEquals(emptyList<SavedNotice>(), NoticeStore(dir, now).load("/s/a.jsonl"))
  }

  @Test
  fun theFileEndsWithTheLatestOfManyQuickChanges() {
    val writer = Executors.newSingleThreadExecutor()
    val store = NoticeStore(dir, writer)
    val lists = (1..50).map { count -> List(count) { first.copy(message = "notice $it") } }
    for (notices in lists) store.put("/s/a.jsonl", notices)

    // The cache answers at once, before the writer has caught up.
    assertEquals(lists.last(), store.load("/s/a.jsonl"))
    writer.shutdown()
    assertTrue(writer.awaitTermination(5, TimeUnit.SECONDS))
    assertEquals(lists.last(), NoticeStore(dir, now).load("/s/a.jsonl"))
  }

  @Test
  fun sqliteStoreMigratesLegacyJsonLazilyAndDeletesLargeBatchesInChunks() {
    NoticeStore(dir, now).put("/s/legacy.jsonl", listOf(first, own))
    val dbFile = folder.newFile("notices.db")

    JdbcSqlDb(dbFile).use { sqlDb ->
      val store = NoticeStore(db = OopbotDatabase(sqlDb, now), dir = dir, writer = now)
      assertEquals(listOf(first, own), store.load("/s/legacy.jsonl"))
      assertEquals(0, dir.listFiles().orEmpty().size)

      val manyPaths = (1..850).map { "/s/batch-$it.jsonl" }
      for (path in manyPaths) store.put(path, listOf(second))
      store.delete(manyPaths)

      val reopened = NoticeStore(db = OopbotDatabase(sqlDb, now), dir = dir, writer = now)
      assertEquals(listOf(first, own), reopened.load("/s/legacy.jsonl"))
      assertEquals(emptyList<SavedNotice>(), reopened.load(manyPaths.first()))
      assertEquals(emptyList<SavedNotice>(), reopened.load(manyPaths.last()))
    }
  }
}
