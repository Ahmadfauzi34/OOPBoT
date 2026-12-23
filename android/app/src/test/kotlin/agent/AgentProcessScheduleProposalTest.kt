package app.oopbot.agent

import android.app.Application
import android.content.Context
import androidx.test.core.app.ApplicationProvider
import app.oopbot.core.model.NewScheduledJob
import app.oopbot.core.model.ScheduleProposalApprover
import app.oopbot.core.model.ScheduleSpec
import app.oopbot.core.model.ScheduledJob
import app.oopbot.core.model.belongsToSession
import app.oopbot.core.platform.AppStrings
import app.oopbot.data.NoticeStore
import app.oopbot.data.PasswordCipher
import app.oopbot.data.Preferences
import app.oopbot.data.RemoteHosts
import app.oopbot.data.RemotePasswords
import app.oopbot.data.SessionRepository
import app.oopbot.host.HostChannel
import app.oopbot.host.HostClient
import app.oopbot.host.HostProtocol
import app.oopbot.host.LineReader
import app.oopbot.schedule.DefaultScheduleProposalHandler
import app.oopbot.schedule.ScheduleCalculator
import app.oopbot.termux.TermuxSetup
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
import java.util.concurrent.ConcurrentHashMap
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
import kotlinx.coroutines.launch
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
    val saved = requireNotNull(fixture.approver.jobs[approved.optString("jobId")])
    assertEquals(ScheduleSpec.Interval(everyMinutes = 30, anchorMillis = approvalNow), saved.spec)
    assertEquals(approvalNow + 30 * 60_000L, approved.optLong("nextRunAt"))
    assertNotNull(saved.nextRunAt)

    // 2. Once proposal expires before Allow -> returns invalid and leaves ZERO disabled rows persisted.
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
    val countBefore = fixture.approver.jobs.size
    assertTrue(fixture.process.respondUi("sched-2", UiAnswer.Confirmed(true)))
    awaitUntil { findScheduleResponse(fixture.inbound, "sched-2") != null }
    assertEquals("invalid", findScheduleResponse(fixture.inbound, "sched-2")?.optString("status"))
    assertEquals(countBefore, fixture.approver.jobs.size)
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
    assertTrue(fixture.approver.jobs.isEmpty())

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

  @Test
  fun approvalSurvivesUiScopeCancelAndUnexpectedPersistenceErrorRepliesInvalid() = runBlocking {
    val fixture = createFixture()
    val entered = CompletableDeferred<Unit>()
    val gate = CompletableDeferred<Unit>()
    fixture.approver.beforeCreate = {
      entered.complete(Unit)
      gate.await()
    }

    // 1. User taps Allow on a UI scope that is cancelled mid-persist (e.g., screen navigation).
    sendPropose(fixture.peer, "sched-nav", sampleCronJson("Survive nav", "0 7 * * *"))
    awaitUntil { fixture.process.timeline.state.value.pendingUi?.id == "sched-nav" }

    val uiScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    val uiJob = uiScope.launch { fixture.process.respondUi("sched-nav", UiAnswer.Confirmed(true)) }
    awaitUntil { entered.isCompleted }
    uiScope.cancel()
    awaitUntil { uiJob.isCompleted }
    fixture.approver.beforeCreate = null
    gate.complete(Unit)

    awaitUntil { findScheduleResponse(fixture.inbound, "sched-nav") != null }
    val approved = requireNotNull(findScheduleResponse(fixture.inbound, "sched-nav"))
    assertEquals("approved", approved.optString("status"))
    assertEquals(1, fixture.approver.jobs.size)

    // 2. Unexpected persistence error still replies invalid instead of hanging Rust until timeout.
    fixture.approver.failNextWith = IllegalStateException("database is locked")
    sendPropose(fixture.peer, "sched-err", sampleCronJson("DB error", "0 8 * * *"))
    awaitUntil { fixture.process.timeline.state.value.pendingUi?.id == "sched-err" }
    assertTrue(fixture.process.respondUi("sched-err", UiAnswer.Confirmed(true)))
    awaitUntil { findScheduleResponse(fixture.inbound, "sched-err") != null }
    val errResp = requireNotNull(findScheduleResponse(fixture.inbound, "sched-err"))
    assertEquals("invalid", errResp.optString("status"))
    assertTrue(errResp.optString("error").contains("database is locked"))
  }

  @Test
  fun listAndCancelOnlyTouchSchedulesOwnedByThisChat() = runBlocking {
    val fixture = createFixture()
    fun seed(id: String, creator: String?, bound: String?) {
      fixture.approver.jobs[id] = ScheduledJob(
        id = id,
        name = id,
        cwd = "/w",
        sessionPath = bound,
        creatorSessionPath = creator,
        prompt = "check",
        spec = ScheduleSpec.Interval(everyMinutes = 60, anchorMillis = 0L),
        timezone = "UTC",
        nextRunAt = 3_600_000L,
        createdAt = 0L,
        updatedAt = 0L,
      )
    }
    // This chat is /s/live.jsonl: created-here (fresh-chat runs) and bound-here are its own; the third is not.
    seed("mine-created", creator = "/s/live.jsonl", bound = null)
    seed("mine-bound", creator = null, bound = "/s/live.jsonl")
    seed("other-chat", creator = "/s/other.jsonl", bound = "/s/other.jsonl")

    sendScheduleChannel(
      fixture.peer,
      JSONObject().put("kind", "list").put("requestId", "sched-list"),
    )
    awaitUntil { findScheduleResponse(fixture.inbound, "sched-list") != null }
    val listed = requireNotNull(findScheduleResponse(fixture.inbound, "sched-list"))
    assertEquals("listed", listed.optString("status"))
    val listedIds = (0 until listed.optJSONArray("jobs").length())
      .map { listed.optJSONArray("jobs").optJSONObject(it).optString("jobId") }
      .toSet()
    assertEquals(setOf("mine-created", "mine-bound"), listedIds)

    // Cross-session cancel is refused and the other chat's job survives.
    sendScheduleChannel(
      fixture.peer,
      JSONObject().put("kind", "cancel_schedule").put("requestId", "sched-x").put("jobId", "other-chat"),
    )
    awaitUntil { findScheduleResponse(fixture.inbound, "sched-x") != null }
    val refused = requireNotNull(findScheduleResponse(fixture.inbound, "sched-x"))
    assertEquals("invalid", refused.optString("status"))
    assertTrue(refused.optString("error").contains("belongs to this chat"))
    assertTrue(fixture.approver.jobs.containsKey("other-chat"))

    sendScheduleChannel(
      fixture.peer,
      JSONObject().put("kind", "cancel_schedule").put("requestId", "sched-c").put("jobId", "mine-created"),
    )
    awaitUntil { findScheduleResponse(fixture.inbound, "sched-c") != null }
    val cancelled = requireNotNull(findScheduleResponse(fixture.inbound, "sched-c"))
    assertEquals("cancelled", cancelled.optString("status"))
    assertEquals("mine-created", cancelled.optString("jobId"))
    assertTrue(!fixture.approver.jobs.containsKey("mine-created"))
  }

  private suspend fun createFixture(): Fixture {
    val peerReady = CompletableDeferred<Socket>()
    val inbound = CopyOnWriteArrayList<JSONObject>()
    val clockMillis = AtomicLong(1_796_112_000_000L)
    val approver = FakeScheduleApprover { clockMillis.get() }
    val process = startReadyProcess(approver, { clockMillis.get() }, peerReady, inbound)
    awaitUntil { peerReady.isCompleted && process.state.value == AgentProcessState.Ready }
    return Fixture(process, peerReady.await(), approver, clockMillis, inbound)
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
      scheduleProposalHandler = DefaultScheduleProposalHandler(approver),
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
        } else {
          replyToRpcCommand(peerSocket, msg)
        }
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

  private class FakeScheduleApprover(private val clock: () -> Long) : ScheduleProposalApprover {
    val jobs = ConcurrentHashMap<String, ScheduledJob>()

    @Volatile
    var beforeCreate: (suspend () -> Unit)? = null

    @Volatile
    var failNextWith: RuntimeException? = null

    override suspend fun createJob(draft: NewScheduledJob): ScheduledJob {
      beforeCreate?.invoke()
      failNextWith?.let { error ->
        failNextWith = null
        throw error
      }
      val now = clock()
      ScheduleCalculator.validate(draft.spec, draft.timezone)
      val nextRunAt = if (draft.enabled) ScheduleCalculator.nextTriggerAfter(draft.spec, now) else null
      val effectiveEnabled = if (draft.spec is ScheduleSpec.Once) draft.enabled && nextRunAt != null else draft.enabled
      val job = ScheduledJob(
        id = UUID.randomUUID().toString(),
        name = draft.name.trim(),
        cwd = draft.cwd.trim(),
        sessionPath = draft.sessionPath,
        creatorSessionPath = draft.creatorSessionPath,
        prompt = draft.prompt.trim(),
        engine = draft.engine?.takeIf { it.isNotBlank() },
        spec = draft.spec,
        timezone = draft.timezone,
        enabled = effectiveEnabled,
        overlapPolicy = draft.overlapPolicy,
        misfirePolicy = draft.misfirePolicy,
        maxRunSeconds = draft.maxRunSeconds,
        nextRunAt = nextRunAt,
        createdAt = now,
        updatedAt = now,
      )
      jobs[job.id] = job
      return job
    }

    override suspend fun deleteJob(jobId: String) {
      jobs.remove(jobId)
    }

    override suspend fun listJobsForSession(activeSessionPath: String): List<ScheduledJob> =
      jobs.values.filter { it.belongsToSession(activeSessionPath) }

    override suspend fun cancelJobForSession(jobId: String, activeSessionPath: String): ScheduledJob? {
      val job = jobs[jobId]?.takeIf { it.belongsToSession(activeSessionPath) } ?: return null
      jobs.remove(jobId)
      return job
    }
  }

  private data class Fixture(
    val process: AgentProcess,
    val peer: Socket,
    val approver: FakeScheduleApprover,
    val clockMillis: AtomicLong,
    val inbound: CopyOnWriteArrayList<JSONObject>,
  )
}
