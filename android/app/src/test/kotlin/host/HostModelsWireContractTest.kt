package app.oopbot.host

import java.net.InetAddress
import java.net.Socket
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HostModelsWireContractTest {
  private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
  private val server = HostServer(scope)
  private val clients = mutableListOf<Socket>()

  @After
  fun tearDown() {
    clients.forEach(Socket::close)
    server.close()
    scope.cancel()
  }

  @Test
  fun hostHelloParsesOopbotVersion() {
    val modern = HostHello.from(
      JSONObject()
        .put("oopbotVersion", "0.5.5")
        .put("nodeVersion", "oopbot-native")
        .put("configDir", "/data/data/com.termux/files/home/.oopbot")
        .put("home", "/data/data/com.termux/files/home")
        .put("sharedStorage", true),
    )
    assertEquals("0.5.5", modern.oopbotVersion)
    assertEquals("oopbot-native", modern.nodeVersion)
    assertTrue(modern.sharedStorage)

    val empty = HostHello.from(JSONObject().put("piVersion", "0.5.4"))
    assertNull(empty.oopbotVersion)
    assertFalse(empty.sharedStorage)
  }

  @Test
  fun backupAndSubagentPayloadsMatchRustWireContract() {
    val validBackup = BackupInfo.from(
      JSONObject()
        .put("name", "backup-2026-11-13.tar.gz")
        .put("size", 4096)
        .put("createdAt", "2026-11-13T10:00:00Z")
        .put("oopbotVersion", "0.5.5"),
    )
    assertEquals("backup-2026-11-13.tar.gz", validBackup.name)
    assertEquals(4096L, validBackup.size)
    assertTrue(validBackup.createdAt > 0L)
    assertEquals("0.5.5", validBackup.oopbotVersion)
    assertNull(validBackup.error)
    // No bound field: an older engine that cannot state it, not a legacy manifest and never known.
    assertEquals(BackupCredentialsBoundState.ABSENT_LEGACY, validBackup.credentialsBoundState)
    assertFalse(validBackup.credentialsBoundDegraded)

    val corruptBackup = BackupInfo.from(
      JSONObject()
        .put("name", "corrupt.tar.gz")
        .put("size", 12)
        .put("createdAt", "not-an-iso-timestamp")
        .put("error", "Backup archive is unreadable")
        .put("errorI18n", JSONObject().put("key", "backup_unreadable")),
    )
    assertEquals(0L, corruptBackup.createdAt)
    assertEquals("backup_unreadable", corruptBackup.error?.key)

    val subagent = SubagentSession.from(
      JSONObject()
        .put("path", "/tmp/subagents/call_1/run.jsonl")
        .put("toolCallId", "call_1")
        .put("agent", "research")
        .put("description", "Inspect repo")
        .put("created", 1_700_000_000_000L)
        .put("modified", 1_700_000_005_000L)
        .put("messageCount", 4),
    )
    assertEquals("call_1", subagent.toolCallId)
    assertEquals("research", subagent.agent)
    assertEquals(4, subagent.messageCount)
  }

  @Test
  fun backupBoundStateGridDegradesForeignValuesByName() {
    fun backup(bound: Any?): BackupInfo {
      val json = JSONObject()
        .put("name", "backup.tar.gz")
        .put("size", 7)
        .put("createdAt", "2026-12-31T10:00:00Z")
      if (bound != ABSENT) json.put("credentialsBoundState", bound)
      return BackupInfo.from(json)
    }

    assertEquals(BackupCredentialsBoundState.KNOWN, backup("known").credentialsBoundState)
    assertEquals(BackupCredentialsBoundState.UNKNOWN_LEGACY, backup("unknown_legacy").credentialsBoundState)
    val unreadable = backup("unreadable")
    assertEquals(BackupCredentialsBoundState.UNREADABLE, unreadable.credentialsBoundState)
    assertFalse(unreadable.credentialsBoundDegraded)
    assertEquals(BackupCredentialsBoundState.ABSENT_LEGACY, backup(ABSENT).credentialsBoundState)

    // Foreign, empty, mis-cased, null, and wrong-typed values degrade by name; other fields survive.
    for (foreign in listOf<Any>("future", "", "KNOWN", JSONObject.NULL, 42, JSONObject().put("x", "known"))) {
      val degraded = backup(foreign)
      assertEquals("bound=$foreign", BackupCredentialsBoundState.UNREADABLE, degraded.credentialsBoundState)
      assertTrue("bound=$foreign", degraded.credentialsBoundDegraded)
      assertEquals("backup.tar.gz", degraded.name)
      assertEquals(7L, degraded.size)
      assertTrue(degraded.createdAt > 0L)
    }
  }

  @Test
  fun authStatusDistinguishesNullScopeFromExplicitScopeList() {
    val unrestricted = AuthStatus.from(
      JSONObject()
        .put(
          "builtin",
          JSONArray().put(
            JSONObject()
              .put("id", "google")
              .put("name", "Google")
              .put("configured", true)
              .put("type", "oauth")
              .put("enabled", JSONObject.NULL),
          ),
        )
        .put("custom", JSONArray())
        .put("scope", JSONObject.NULL),
    )
    assertNull(unrestricted.scope)
    assertTrue(unrestricted.anyConfigured)
    assertEquals("oauth", unrestricted.builtin.single().type)
    assertNull(unrestricted.builtin.single().enabled)

    val scoped = AuthStatus.from(
      JSONObject()
        .put(
          "builtin",
          JSONArray().put(
            JSONObject()
              .put("id", "openai")
              .put("configured", true)
              .put("type", "api_key")
              .put("enabled", JSONArray().put("gpt-5")),
          ),
        )
        .put("custom", JSONArray())
        .put("scope", JSONArray().put("openai/gpt-5"))
        .put("modelsError", "models.json is invalid")
        .put("modelsErrorI18n", JSONObject().put("key", "models_invalid")),
    )
    assertEquals(setOf("openai/gpt-5"), scoped.scope)
    assertEquals(listOf("gpt-5"), scoped.builtin.single().enabled)
    assertEquals("models_invalid", scoped.modelsError?.key)
  }

  @Test
  fun hostChannelExchangesRequestProgressAndResultLinesOverTcp() = runBlocking {
    val token = "c".repeat(64)
    val deferred = server.register(token)
    val client = Socket(InetAddress.getByName("127.0.0.1"), server.port).also {
      it.soTimeout = TIMEOUT.toInt()
      clients += it
    }
    val out = client.getOutputStream()
    val reader = client.getInputStream().bufferedReader(Charsets.UTF_8)

    val hello = JSONObject()
      .put("type", HostProtocol.HELLO)
      .put("protocol", HostProtocol.VERSION)
      .put("token", token)
      .put("mode", "ensure")
      .put("oopbotVersion", "0.5.5")
    out.write((hello.toString() + "\n").toByteArray(Charsets.UTF_8))
    out.flush()

    val channel = withTimeout(TIMEOUT) { deferred.await() }
    assertEquals("0.5.5", HostHello.from(channel.hello).oopbotVersion)

    channel.send(
      JSONObject()
        .put("type", HostProtocol.REQUEST)
        .put("mode", "ensure")
        .put("params", JSONObject().put("expectedVersion", "0.5.5")),
    )
    val requestLine = JSONObject(reader.readLine())
    assertEquals(HostProtocol.REQUEST, requestLine.getString("type"))
    assertEquals("ensure", requestLine.getString("mode"))

    val progress = JSONObject()
      .put("type", HostProtocol.PROGRESS)
      .put("text", "Starting host...")
      .put("textI18n", JSONObject().put("key", "starting"))
    val result = JSONObject()
      .put("type", HostProtocol.RESULT)
      .put("ok", true)
      .put("data", JSONObject().put("oopbotVersion", "0.5.5"))
    out.write((progress.toString() + "\n" + result.toString() + "\n").toByteArray(Charsets.UTF_8))
    out.flush()

    val seenProgress = withTimeout(TIMEOUT) {
      channel.lines.first { HostProtocol.isProgress(it.optString("type")) }
    }
    assertEquals("starting", HostText.field(seenProgress, "text")?.key)

    val seenResult = withTimeout(TIMEOUT) {
      channel.lines.first { HostProtocol.isResult(it.optString("type")) }
    }
    assertTrue(seenResult.getBoolean("ok"))
    assertEquals("0.5.5", seenResult.getJSONObject("data").getString("oopbotVersion"))
    channel.close()
  }

  @Test
  fun externalEngineInfoAndManualCommandRejectionMatchRustWireContract() {
    val engine = ExternalEngineInfo.from(
      JSONObject()
        .put("id", "antigravity")
        .put("selector", "acp:antigravity")
        .put("displayName", "Antigravity")
        .put("subtitle", "Antigravity CLI via Termux (ACP)")
        .put("protocol", "acp")
        .put("githubRepo", "wallentx/antigravity-cli-termux")
        .put("installed", true)
        .put("installedVersion", "1.5.12")
        .put("command", "/data/data/com.termux/files/home/.oopbot/engines/antigravity/bin/agy")
        .put("requiresTermuxGlibc", true)
        .put("glibcReady", true)
        .put("authenticated", false),
    )
    assertEquals("antigravity", engine.id)
    assertEquals("acp:antigravity", engine.selector)
    assertEquals("Antigravity", engine.displayName)
    assertTrue(engine.installed)
    assertEquals("1.5.12", engine.installedVersion)
    assertTrue(engine.requiresTermuxGlibc)
    assertTrue(engine.glibcReady)
    assertFalse(engine.authenticated)

    val rejected = HostRejected.from(
      JSONObject()
        .put("type", HostProtocol.RESULT)
        .put("ok", false)
        .put("code", "glibc_install_failed")
        .put("error", "Termux glibc auto-install failed")
        .put("data", JSONObject().put("manualCommand", "pkg install -y glibc-repo && pkg install -y glibc")),
    )!!
    assertEquals("glibc_install_failed", rejected.code)
    assertEquals(
      "pkg install -y glibc-repo && pkg install -y glibc",
      rejected.data?.optString("manualCommand"),
    )
  }

  @Test
  fun restoreOutcomeParsesBestEffortNotesAndDegradesForeign() {
    val outcome = BackupRestoreOutcome.from(
      JSONObject()
        .put("credentialsSkipped", JSONArray(listOf("auth.json", ".env", "key.pem")))
        .put("receiptCodes", JSONArray(listOf("best_effort_failed")))
        .put("retainedPaths", JSONArray(listOf("/home/.oopbot/auth.json"))),
    )
    assertEquals(3, outcome.credentialsSkipped)
    assertEquals(listOf("best_effort_failed"), outcome.receiptCodes)
    assertEquals(listOf("/home/.oopbot/auth.json"), outcome.retainedPaths)

    // Older engine: fields absent, empty/null distinct from foreign.
    val legacy = BackupRestoreOutcome.from(JSONObject())
    assertNull(legacy.credentialsSkipped)
    assertTrue(legacy.receiptCodes.isEmpty())
    assertTrue(legacy.retainedPaths.isEmpty())

    val foreign = BackupRestoreOutcome.from(
      JSONObject()
        .put("credentialsSkipped", -2)
        .put("receiptCodes", JSONArray().put("best_effort_failed").put(42))
        .put("retainedPaths", "bukan-array"),
    )
    assertNull(foreign.credentialsSkipped)
    // Formal #101: the dropped non-string entry is named, not a clean fit.
    assertEquals(listOf("best_effort_failed", "retained_truncated", "codes_truncated"), foreign.receiptCodes)
    assertTrue(foreign.retainedPaths.isEmpty())

    // Formal #86: filter before cap, skip overflow/fraction null, array counts string names only.
    val buried = BackupRestoreOutcome.from(
      JSONObject()
        .put("credentialsSkipped", JSONArray().put("auth.json").put(42).put(".env"))
        .put(
          "receiptCodes",
          JSONArray().apply {
            repeat(16) { put(it) }
            put("best_effort_failed")
          },
        )
        .put(
          "retainedPaths",
          JSONArray().apply {
            repeat(16) { put(it) }
            put("/home/.oopbot/auth.json")
          },
        ),
    )
    assertEquals(2, buried.credentialsSkipped)
    assertEquals(listOf("best_effort_failed", "retained_truncated", "codes_truncated"), buried.receiptCodes)
    assertEquals(listOf("/home/.oopbot/auth.json"), buried.retainedPaths)
    // Audit #226: repeated foreign strings distinct-collapse before cap; distinct foreign bound stated.
    val repeated = BackupRestoreOutcome.from(
      JSONObject().put(
        "receiptCodes",
        JSONArray().apply {
          repeat(16) { put("future_code") }
          put("best_effort_failed")
        },
      ),
    )
    assertEquals(listOf("best_effort_failed", "future_code", "codes_truncated"), repeated.receiptCodes)
    assertNull(BackupRestoreOutcome.from(JSONObject().put("credentialsSkipped", 3_000_000_000L)).credentialsSkipped)
    assertNull(BackupRestoreOutcome.from(JSONObject().put("credentialsSkipped", 2.5)).credentialsSkipped)
    // Batch A: Double counts degrade like the store, never accepted.
    val doubleCount = BackupRestoreOutcome.from(JSONObject().put("credentialsSkipped", 2.0))
    assertNull(doubleCount.credentialsSkipped)
    assertTrue("SKIP_COUNT" in doubleCount.degradedFields)
  }

  @Test
  fun knownCodesWinWireCapOverForeignStrings() {
    // Known codes win the cap over 16 distinct foreign strings.
    val knownBuried = BackupRestoreOutcome.from(
      JSONObject().put(
        "receiptCodes",
        JSONArray().apply {
          repeat(16) { put("future_code_$it") }
          put("rollback_incomplete")
          put("retained_truncated")
        },
      ),
    )
    assertEquals(listOf("rollback_incomplete", "retained_truncated"), knownBuried.receiptCodes.take(2))
    assertEquals(16, knownBuried.receiptCodes.size)
  }

  @Test
  fun createOutcomeParsesSkippedCredentialsAndLegacyAbsent() {
    val backup = JSONObject()
      .put("name", "backup-1.tar.gz")
      .put("size", 42)
      .put("createdAt", 1_000L)
    val created = BackupRestoreOutcome.createFrom(
      JSONObject().put("backup", backup).put("skippedCredentials", JSONArray(listOf("auth.json", ".env", 42))),
    )
    assertEquals("backup-1.tar.gz", created.info.name)
    assertEquals(2, created.credentialsSkipped)
    assertNull(BackupRestoreOutcome.createFrom(JSONObject().put("backup", backup)).credentialsSkipped)
    // Failure data through the same seam: rollback/staging codes + retained.
    val failed = BackupRestoreOutcome.from(
      JSONObject()
        .put("receiptCodes", JSONArray(listOf("staging_retained")))
        .put("retainedPaths", JSONArray(listOf("/home/backups/.staging-1"))),
    )
    assertEquals(listOf("staging_retained"), failed.receiptCodes)
    assertEquals(listOf("/home/backups/.staging-1"), failed.retainedPaths)
    assertNull(failed.credentialsSkipped)
    // Landed warning (formal #90 candidates): machine message for the outcome, absent/blank/foreign null.
    val landed = BackupRestoreOutcome.from(
      JSONObject()
        .put("receiptCodes", JSONArray(listOf("rollback_incomplete")))
        .put("landedWarning", "Restore landed but preserved credentials could not be put back"),
    )
    assertEquals("Restore landed but preserved credentials could not be put back", landed.landedWarning)
    assertNull(BackupRestoreOutcome.from(JSONObject()).landedWarning)
    assertNull(BackupRestoreOutcome.from(JSONObject().put("landedWarning", "  ")).landedWarning)
    assertNull(BackupRestoreOutcome.from(JSONObject().put("landedWarning", 42)).landedWarning)
  }

  private companion object {
    const val TIMEOUT = 5_000L
    val ABSENT = Any()
  }
}
