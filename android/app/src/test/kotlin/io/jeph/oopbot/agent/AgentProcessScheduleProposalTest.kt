package io.jeph.oopbot.agent

import android.app.Application
import android.content.Context
import androidx.test.core.app.ApplicationProvider
import io.jeph.oopbot.AppStrings
import io.jeph.oopbot.data.JdbcSqlDb
import io.jeph.oopbot.data.NoticeStore
import io.jeph.oopbot.data.OopbotSchema
import io.jeph.oopbot.data.PasswordCipher
import io.jeph.oopbot.data.Preferences
import io.jeph.oopbot.data.RemoteHosts
import io.jeph.oopbot.data.RemotePasswords
import io.jeph.oopbot.data.ScheduleDbStore
import io.jeph.oopbot.data.SessionRepository
import io.jeph.oopbot.host.HostChannel
import io.jeph.oopbot.host.HostClient
import io.jeph.oopbot.host.HostProtocol
import io.jeph.oopbot.host.LineReader
import io.jeph.oopbot.schedule.AlarmDriver
import io.jeph.oopbot.schedule.AlarmScheduler
import io.jeph.oopbot.schedule.NewScheduledJob
import io.jeph.oopbot.schedule.ScheduleClock
import io.jeph.oopbot.schedule.ScheduleProposalApprover
import io.jeph.oopbot.schedule.ScheduleRepository
import io.jeph.oopbot.schedule.ScheduleSpec
import io.jeph.oopbot.schedule.ScheduledJob
import io.jeph.oopbot.termux.TermuxSetup
import java.io.BufferedReader
import java.io.File
import java.io.IOException
import java.io.InputStreamReader
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.time.Instant
import java.time.ZoneId
import java.util.UUID
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.Executor
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowLooper

@RunWith(RobolectricTestRunner::class)
@Config(manifest = Config.NONE, application = Application::class, sdk = [35], shadows = [StubResourcesShadow::class])
class AgentProcessScheduleProposalTest {
  private lateinit var app: Application
  private lateinit var scope: CoroutineScope
  private lateinit var ioScope: CoroutineScope
  private val closables = mutableListOf<AutoCloseable>()

  @Before
  fun setUp() {
    app = ApplicationProvider.getApplicationContext()
    AppStrings.init(app)
    scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    ioScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
  }

  @After
  fun tearDown() {
    scope.cancel()
    ioScope.cancel()
    for (item in closables) {
      runCatching { item.close() }
    }
    closables.clear()
  }

  @Test
  fun approvedIntervalAnchorsAtAllowTimeAndExpiredOnceDoesNotPersistDisabledJob() = runBlocking {
    val fixture = createFixture()

    // 1. Interval proposal -> anchorMillis is computed at Allow time (not propose time).
    sendPropose(
      fixture.peer,
      requestId = "sched-1",
      proposal = JSONObject()
        .put("name", "Hourly check")
        .put("prompt", "Check status")
        .put("kind", "interval")
        .put("everyMinutes", 30),
    )
    awaitUntil { fixture.process.timeline.state.value.pendingUi?.id == "sched-1" }
    val pending = requireNotNull(fixture.process.timeline.state.value.pendingUi)
    assertEquals(AgentProcess.SCHEDULE_PROPOSAL_METHOD, pending.method)
    assertEquals("Hourly check", pending.scheduleProposal?.name)

    val approvalNow = fixture.clockMillis.addAndGet(90_000L)
    assertTrue(fixture.process.respondUi("sched-1", UiAnswer.Confirmed(true)))
    assertNull(fixture.process.timeline.state.value.pendingUi)

    awaitUntil { findScheduleResponse(fixture.inbound, "sched-1") != null }
    val approved = requireNotNull(findScheduleResponse(fixture.inbound, "sched-1"))
    assertEquals("approved", approved.optString("status"))
    val saved = requireNotNull(fixture.repository.getJob(approved.optString("jobId")))
    assertEquals(ScheduleSpec.Interval(everyMinutes = 30, anchorMillis = approvalNow), saved.spec)
    assertEquals(approvalNow + 30 * 60_000L, approved.optLong("nextRunAt"))
    assertNotNull(fixture.lastTriggerAt())

    // 2. Once proposal expires before Allow -> returns invalid and leaves ZERO disabled rows in SQLite.
    val onceTrigger = fixture.clockMillis.get() + 60_000L
    sendPropose(
      fixture.peer,
      requestId = "sched-2",
      proposal = JSONObject()
        .put("name", "Soon reminder")
        .put("prompt", "Remind me")
        .put("kind", "once")
        .put("triggerAt", Instant.ofEpochMilli(onceTrigger).toString()),
    )
    awaitUntil { fixture.process.timeline.state.value.pendingUi?.id == "sched-2" }
    fixture.clockMillis.set(onceTrigger + 1_000L)
    val countBefore = fixture.repository.jobs.value.size
    assertTrue(fixture.process.respondUi("sched-2", UiAnswer.Confirmed(true)))
    awaitUntil { findScheduleResponse(fixture.inbound, "sched-2") != null }
    assertEquals("invalid", findScheduleResponse(fixture.inbound, "sched-2")?.optString("status"))
    assertEquals(countBefore, fixture.repository.jobs.value.size)
  }

  @Test
  fun handlesRejectCancelAndHeadlessRunSuppressionLease() = runBlocking {
    val fixture = createFixture()

    // 1. User reject -> returns rejected without creating a job.
    sendPropose(fixture.peer, "sched-3", sampleCronJson("Declined", "0 8 * * *"))
    awaitUntil { fixture.process.timeline.state.value.pendingUi?.id == "sched-3" }
    assertTrue(fixture.process.respondUi("sched-3", UiAnswer.Confirmed(false)))
    awaitUntil { findScheduleResponse(fixture.inbound, "sched-3") != null }
    assertEquals("rejected", findScheduleResponse(fixture.inbound, "sched-3")?.optString("status"))
    assertTrue(fixture.repository.jobs.value.isEmpty())

    // 2. Rust cancel -> dismisses card cleanly without sending a response.
    sendPropose(fixture.peer, "sched-4", sampleCronJson("Aborted", "0 9 * * *"))
    awaitUntil { fixture.process.timeline.state.value.pendingUi?.id == "sched-4" }
    sendScheduleChannel(fixture.peer, JSONObject().put("kind", "cancel").put("requestId", "sched-4"))
    awaitUntil { fixture.process.timeline.state.value.pendingUi == null }
    assertNull(findScheduleResponse(fixture.inbound, "sched-4"))

    // 3. Active suppressScheduleProposals lease -> auto-invalid without showing any UI card.
    fixture.process.suppressScheduleProposals().use {
      sendPropose(fixture.peer, "sched-5", sampleCronJson("Auto spawn", "0 10 * * *"))
      awaitUntil { findScheduleResponse(fixture.inbound, "sched-5") != null }
      val resp = requireNotNull(findScheduleResponse(fixture.inbound, "sched-5"))
      assertEquals("invalid", resp.optString("status"))
      assertTrue(resp.optString("error").contains("disabled"))
      assertNull(fixture.process.timeline.state.value.pendingUi)
    }

    // 4. After lease closes, proposals work again and Cancelled maps to rejected.
    sendPropose(fixture.peer, "sched-6", sampleCronJson("Interactive again", "0 11 * * *"))
    awaitUntil { fixture.process.timeline.state.value.pendingUi?.id == "sched-6" }
    assertTrue(fixture.process.respondUi("sched-6", UiAnswer.Cancelled))
    awaitUntil { findScheduleResponse(fixture.inbound, "sched-6") != null }
    assertEquals("rejected", findScheduleResponse(fixture.inbound, "sched-6")?.optString("status"))
  }

  private suspend fun createFixture(): Fixture {
    val peerReady = CompletableDeferred<Socket>()
    val inbound = CopyOnWriteArrayList<JSONObject>()
    val clockMillis = AtomicLong(1_796_112_000_000L)
    val db = JdbcSqlDb.inMemory().also {
      OopbotSchema.migrate(it, 0, OopbotSchema.VERSION)
      closables += it
    }
    val alarmDriver = FakeAlarmDriver()
    val repository = ScheduleRepository(
      store = ScheduleDbStore(db),
      alarmScheduler = AlarmScheduler(alarmDriver),
      preferExactAlarms = MutableStateFlow(false),
      scope = ioScope,
      ioDispatcher = Dispatchers.IO,
      clock = ScheduleClock(nowMillis = { clockMillis.get() }, systemZoneId = { "UTC" }),
    )
    repository.ensureInitialized()
    val approver = object : ScheduleProposalApprover {
      override suspend fun createJob(draft: NewScheduledJob): ScheduledJob = repository.createJob(draft)

      override suspend fun deleteJob(jobId: String) = repository.deleteJob(jobId)
    }
    val process = startReadyProcess(approver, { clockMillis.get() }, peerReady, inbound)
    val peer = withTimeout(5_000L) { peerReady.await() }
    awaitUntil { process.state.value == AgentProcessState.Ready }
    return Fixture(process, peer, repository, clockMillis, inbound) { alarmDriver.lastTriggerAt }
  }

  private fun startReadyProcess(
    approver: ScheduleProposalApprover,
    clock: () -> Long,
    peerReady: CompletableDeferred<Socket>,
    inbound: CopyOnWriteArrayList<JSONObject>,
  ): AgentProcess {
    val keepAlive = KeepAlive { _, _ -> true }
    val hostClient = HostClient(
      context = app,
      foreground = MutableStateFlow(true),
      scope = scope,
      launcher = { _, mode -> openMockChannel(mode, peerReady, inbound) },
    )
    val prefs = Preferences(app.getSharedPreferences("sched-test-${UUID.randomUUID()}", Context.MODE_PRIVATE), "test")
    val passwords = RemotePasswords(
      File(app.cacheDir, "pw-${UUID.randomUUID()}"),
      object : PasswordCipher {
        override fun seal(plaintext: ByteArray, associatedData: ByteArray): ByteArray = plaintext

        override fun open(sealed: ByteArray, associatedData: ByteArray): ByteArray = sealed
      },
    )
    val notices = NoticeStore(
      dir = File(app.cacheDir, "notices-${UUID.randomUUID()}"),
      writer = Executor(Runnable::run),
    )
    val sessions = SessionRepository(hostClient, notices, scope)
    val remoteHosts = RemoteHosts(hostClient, prefs, passwords, keepAlive, scope)
    return AgentProcess(
      hostClient = hostClient,
      keepAlive = keepAlive,
      cwd = "/data/data/com.termux/files/home/app",
      sessionPath = "/s/live.jsonl",
      scope = scope,
      sessions = sessions,
      remoteHosts = remoteHosts,
      disabledExtensions = MutableStateFlow(emptySet()),
      scheduleApprover = approver,
      knownWorkspaces = MutableStateFlow(listOf("/data/data/com.termux/files/home/app")),
      scheduleClock = clock,
      scheduleZone = { ZoneId.of("UTC") },
    ).also { closables += AutoCloseable { it.close() } }
  }

  private fun openMockChannel(
    mode: String,
    peerReady: CompletableDeferred<Socket>,
    inbound: CopyOnWriteArrayList<JSONObject>,
  ): HostChannel {
    val server = ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).also { closables += it }
    val accepted = CompletableDeferred<Socket>()
    Thread {
      try {
        accepted.complete(server.accept())
      } catch (error: IOException) {
        accepted.completeExceptionally(error)
      }
    }.apply {
      isDaemon = true
      start()
    }
    val clientSocket = Socket("127.0.0.1", server.localPort).also { closables += it }
    val peerSocket = runBlocking { withTimeout(2_000L) { accepted.await() } }.also { closables += it }
    val hello = JSONObject().put("mode", mode).put("oopbotVersion", TermuxSetup.DEFAULT_OOPBOT_VERSION)
    val channel = HostChannel(clientSocket, LineReader(clientSocket.getInputStream()), hello, ioScope)
    closables += AutoCloseable { channel.close() }
    Thread {
      servePeerLoop(peerSocket, peerReady, inbound)
    }.apply {
      isDaemon = true
      start()
    }
    return channel
  }

  private fun servePeerLoop(
    peerSocket: Socket,
    peerReady: CompletableDeferred<Socket>,
    inbound: CopyOnWriteArrayList<JSONObject>,
  ) {
    try {
      val reader = BufferedReader(InputStreamReader(peerSocket.getInputStream()))
      reader.readLine() ?: return
      peerReady.complete(peerSocket)
      while (true) {
        val raw = reader.readLine() ?: break
        val msg = JSONObject(raw)
        if (msg.optString("type") == HostProtocol.CHANNEL) {
          inbound += msg
          continue
        }
        replyToRpcCommand(peerSocket, msg)
      }
    } catch (_: IOException) {
      // Socket closed in tearDown.
    }
  }

  private fun replyToRpcCommand(peerSocket: Socket, msg: JSONObject) {
    val id = msg.optString("id")
    val type = msg.optString("type")
    val data = when (type) {
      "get_state" -> JSONObject()
        .put("sessionFile", "/s/live.jsonl")
        .put("sessionId", "sid-1")
        .put("isStreaming", false)

      "get_messages" -> JSONObject().put("messages", JSONArray())

      "get_commands" -> JSONObject().put("commands", JSONArray())

      else -> JSONObject()
    }
    writeLine(
      peerSocket,
      JSONObject()
        .put("type", "response")
        .put("id", id)
        .put("command", type)
        .put("success", true)
        .put("data", data),
    )
  }

  private fun sampleCronJson(name: String, expr: String): JSONObject = JSONObject()
    .put("name", name)
    .put("prompt", "Check status")
    .put("kind", "cron")
    .put("expression", expr)

  private fun sendPropose(peer: Socket, requestId: String, proposal: JSONObject) {
    sendScheduleChannel(
      peer,
      JSONObject()
        .put("kind", "propose")
        .put("requestId", requestId)
        .put("timeout", 300_000L)
        .put("proposal", proposal),
    )
  }

  private fun sendScheduleChannel(peer: Socket, data: JSONObject) {
    writeLine(
      peer,
      JSONObject()
        .put("type", HostProtocol.CHANNEL)
        .put("topic", AgentProcess.SCHEDULES_TOPIC)
        .put("data", data),
    )
  }

  private fun findScheduleResponse(messages: List<JSONObject>, requestId: String): JSONObject? = messages
    .firstOrNull { msg ->
      msg.optString("topic") == AgentProcess.SCHEDULES_TOPIC &&
        msg.optJSONObject("data")?.optString("kind") == "response" &&
        msg.optJSONObject("data")?.optString("requestId") == requestId
    }
    ?.optJSONObject("data")

  private fun writeLine(socket: Socket, json: JSONObject) {
    val out = socket.getOutputStream()
    out.write((json.toString() + "\n").toByteArray(Charsets.UTF_8))
    out.flush()
  }

  private suspend fun awaitUntil(timeoutMillis: Long = 5_000L, condition: () -> Boolean) {
    val deadline = System.currentTimeMillis() + timeoutMillis
    while (!condition()) {
      ShadowLooper.idleMainLooper()
      if (System.currentTimeMillis() >= deadline) {
        throw AssertionError("Condition was not satisfied within ${timeoutMillis}ms")
      }
      delay(10L)
    }
  }

  private class FakeAlarmDriver : AlarmDriver {
    var lastTriggerAt: Long? = null

    override fun canScheduleExactAlarms(): Boolean = false

    override fun scheduleInexact(triggerAtMillis: Long) {
      lastTriggerAt = triggerAtMillis
    }

    override fun scheduleExact(triggerAtMillis: Long) {
      lastTriggerAt = triggerAtMillis
    }

    override fun cancel() {
      lastTriggerAt = null
    }
  }

  private data class Fixture(
    val process: AgentProcess,
    val peer: Socket,
    val repository: ScheduleRepository,
    val clockMillis: AtomicLong,
    val inbound: CopyOnWriteArrayList<JSONObject>,
    val lastTriggerAt: () -> Long?,
  )
}
