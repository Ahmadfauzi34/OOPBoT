package app.oopbot.agent

import android.os.SystemClock
import android.util.Log
import app.oopbot.R
import app.oopbot.core.model.ExtensionWidget
import app.oopbot.core.model.PendingScheduleDraft
import app.oopbot.core.model.ScheduleJobBuildOutcome
import app.oopbot.core.model.ScheduleProposalHandler
import app.oopbot.core.model.ScheduleProposalParseOutcome
import app.oopbot.core.model.ScheduleSpec
import app.oopbot.core.model.ScheduledJob
import app.oopbot.core.model.withWidget
import app.oopbot.core.platform.AppStrings
import app.oopbot.data.RemoteHosts
import app.oopbot.data.SessionRepository
import app.oopbot.host.HostChannel
import app.oopbot.host.HostClient
import app.oopbot.host.HostFailure
import app.oopbot.host.HostHello
import app.oopbot.host.HostProtocol
import app.oopbot.host.HostRejected
import app.oopbot.host.RemoteFailure
import app.oopbot.host.objects
import app.oopbot.host.strings
import java.io.IOException
import java.time.ZoneId
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.consumeEach
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.plus
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

internal sealed interface AgentProcessState {
  /** The engine is on its way up: nothing can reach it yet, but it will answer shortly. */
  val starting: Boolean get() = this == Starting || this is Installing

  data object Starting : AgentProcessState

  /** The engine is being (re)installed because the host reported `engine_version`; [progressLine] is npm's latest output. */
  data class Installing(val progressLine: String?) : AgentProcessState

  data object Ready : AgentProcessState

  /** The engine ended without being asked to; the timeline shows an exit banner. */
  data class Exited(val code: Int?, val signal: String?, val stderr: String) : AgentProcessState

  /**
   * The engine could not start. [failure] is set when Termux could not run the host (onboarding may fix it);
   * [code] is the host's refusal code (`cwd_missing`, `engine_version`, …) when it refused, and [remote] says which host
   * when the refusal is that the chat's remote host can't be reached.
   */
  data class Failed(
    val message: String,
    val failure: HostFailure? = null,
    val code: String? = null,
    val remote: RemoteOutage? = null,
  ) : AgentProcessState
}

/** A reply to a dialog `extension_ui_request` (the engine `docs/rpc-extension-ui.md`). */
internal sealed interface UiAnswer {
  /** The chosen option (`select`) or the entered text (`input`, `editor`). */
  data class Value(val value: String) : UiAnswer

  /** The `confirm` answer. */
  data class Confirmed(val confirmed: Boolean) : UiAnswer

  /** The dialog was dismissed; any method. */
  data object Cancelled : UiAnswer
}

/**
 * One `oopbot --mode rpc` for one chat, reached through an OOPBoT host channel. Starts on
 * construction; [restart] reconnects in place (exit banner Restart, failure Retry), [close] ends it for good.
 * OOPBoT stops when the channel closes. Command wrappers throw [RpcError].
 */
@Suppress(
  "LargeClass", // Single-owner OOPBoT process lifecycle, RPC dispatch, and state machine live together by design.
  "TooManyFunctions", // One typed wrapper per OOPBoT RPC command, beside the connection they share.
  "LongParameterList", // AppGraph wires each dependency in by hand, as the app has no DI container.
)
internal class AgentProcess(
  private val hostClient: HostClient,
  private val keepAlive: KeepAlive?,
  override val cwd: String,
  sessionPath: String?,
  scope: CoroutineScope,
  private val sessions: SessionRepository,
  /** Where a remote chat learns its host from, and tells what the engine's tool calls found of the host's connection. */
  remoteHosts: RemoteHosts,
  /** [app.oopbot.core.model.BundledExtension.id]s the user turned off, which each new engine leaves out. */
  private val disabledExtensions: StateFlow<Set<String>>,
  /** Optional external ACP engine selector (e.g. `acp:antigravity`) used when starting a brand-new session. */
  private val activeEngine: StateFlow<String?> = MutableStateFlow(null),
  /** Optional launch policy for background wakeups or per-run engine overrides. */
  private val launchOptions: ProcessLaunchOptions = ProcessLaunchOptions(),
  /** Parser, formatter, and approver for user-accepted schedule proposals from `propose_schedule`. */
  private val scheduleProposalHandler: ScheduleProposalHandler? = null,
  /** Registered workspace paths allowed as explicit `cwd` targets in `propose_schedule`. */
  private val knownWorkspaces: StateFlow<List<String>> = MutableStateFlow(emptyList()),
  /** Injectable wall clock for schedule proposal parsing and approval-time anchoring. */
  private val scheduleClock: () -> Long = System::currentTimeMillis,
  /** Injectable system timezone for schedule proposal parsing and formatting. */
  private val scheduleZone: () -> ZoneId = ZoneId::systemDefault,
) : ManagedProcess {
  private class Connection(val channel: HostChannel) {
    val rpc = RpcClient(channel::send)

    @Volatile
    var closing = false

    @Volatile
    var rejection: HostRejected? = null

    /** The host's `oopbot_exit` record, once the engine ended. */
    @Volatile
    var exit: JSONObject? = null

    fun close() {
      closing = true
      channel.close()
    }
  }

  private class PendingScheduleProposal(val connection: Connection, val proposal: PendingScheduleDraft) {
    @Volatile
    var timerJob: Job? = null
  }

  private val job = SupervisorJob(scope.coroutineContext[Job])
  private val processScope = CoroutineScope(scope.coroutineContext + job)

  /**
   * This chat's notification tag until engine names its session file: unique to this process, so two new chats in
   * one folder never share a tag and overwrite each other's notifications.
   */
  internal val unnamedTag: String = "unnamed-${unnamedTags.incrementAndGet()}"
  private val stateFlow = MutableStateFlow<AgentProcessState>(AgentProcessState.Starting)
  private val sessionFileState = MutableStateFlow(sessionPath)
  private val sessionIdState = MutableStateFlow<String?>(null)
  private val sessionNameState = MutableStateFlow<String?>(null)
  private val extensionTitleState = MutableStateFlow(sessionPath?.let { sessions.extensionTitles[it] })
  private val extensionStatusesState = MutableStateFlow(sessionPath?.let { sessions.extensionStatuses[it] }.orEmpty())
  private val extensionWidgetsState = MutableStateFlow(sessionPath?.let { sessions.extensionWidgets[it] }.orEmpty())
  private val contextUsageState = MutableStateFlow<ContextUsage?>(null)
  private val contextUsageRequests = Channel<Unit>(Channel.CONFLATED)
  private val indexRequests = Channel<Unit>(Channel.CONFLATED)
  private val scheduledRunSuppressionCount = AtomicInteger(0)
  private val pendingScheduleProposals = ConcurrentHashMap<String, PendingScheduleProposal>()

  /**
   * How many of the `oopbot-background` extension's tasks run in this engine, as it last said over OOPBoT's channel. Not
   * saved: the tasks end with the engine, so every new connection starts at none.
   */
  private val backgroundTasksState = MutableStateFlow(0)

  /**
   * The `oopbot-subagents` extension's runs, as it last listed them over OOPBoT's channel. Not saved: the runs live in
   * The engine's process, so every new connection starts with none; finished ones stay reachable from their tool rows.
   */
  private val subagentRunsState = MutableStateFlow<List<SubagentRun>>(emptyList())

  /**
   * When each subagent still active as its engine went away was cut off, by its tool call id: the time an interrupted run
   * ran until, which its transcript can't tell when it was cut off in a tool call. Kept while this chat's process is.
   */
  private val subagentsCutOffState = MutableStateFlow<Map<String, Long>>(emptyMap())

  /**
   * Whether the `oopbot-subagents` extension stands aside for another extension's `subagent` tool, as it last said;
   * reset with the runs, since each connection's engine says so again.
   */
  private val subagentsStandingAsideState = MutableStateFlow(false)

  /** The engine's setTitle requests and renames so far, so a cancelled [moveSession] knows whether the title changed since. */
  @Volatile
  private var extensionTitleChanges = 0

  /**
   * The status and widget keys the engine set or cleared since [moveSession] took them down, so a cancelled move keeps those.
   * Guarded, with every write to the statuses and widgets, by [extensionUiLock]: the engine's reader thread sets them while a
   * move takes them down or puts them back.
   */
  private val extensionStatusKeysChanged = HashSet<String>()
  private val extensionWidgetKeysChanged = HashSet<String>()
  private val extensionUiLock = Any()

  /**
   * The [disabledExtensions] of the engine that set the extension title, statuses and widgets shown. Another set means
   * another set of extensions, which wouldn't clear what a turned-off one showed, so the next engine starts without them,
   * as the engine's own `/reload` does, and they aren't kept for later ones. What [SessionRepository] keeps came from this
   * set: it forgets everything when the set changes.
   */
  private var extensionUiConfiguration = disabledExtensions.value

  @Volatile
  private var connection: Connection? = null
  private var startJob: Job? = null

  /** When [onConnectionEnded] last reconnected on its own ([SystemClock.elapsedRealtime]); null before the first time. */
  @Volatile
  private var lastAutoReconnectAt: Long? = null

  /** Whether [connect] restored the session's saved notices; once, before the first connection. */
  private var noticesRestored = false

  /** Saves each notice as it arrives, so the file holds every notice the screen showed. */
  val timeline = ChatTimeline(
    onNoticesChanged = { notices -> sessionFileState.value?.let { sessions.notices.put(it, notices) } },
  )

  /** [ChatTimeline.state] for the screen; see [forScreen]. */
  val screenTimeline: StateFlow<TimelineState> = timeline.state
    .forScreen()
    .stateIn(processScope + Dispatchers.Default, SharingStarted.Eagerly, timeline.state.value)

  val state: StateFlow<AgentProcessState> = stateFlow.asStateFlow()

  override val sessionFile: StateFlow<String?> = sessionFileState.asStateFlow()

  /** `get_state.sessionId`, which pi-ai sends local models as `x-session-affinity` to say which chat a request is. */
  val sessionId: StateFlow<String?> = sessionIdState.asStateFlow()

  /** `get_state.sessionName`, kept current by `set_session_name` and `session_info_changed`. */
  val sessionName: StateFlow<String?> = sessionNameState.asStateFlow()

  /**
   * The title an extension set with `ctx.ui.setTitle`, shown in place of the chat's name. It lasts until a rename or a
   * move to another session, and across the engine restarts OOPBoT makes, through [SessionRepository.extensionTitles];
   * extensions may set another on `session_start`. A rename clears it as in the engine's terminal UI, which puts its own title
   * back when the name changes.
   */
  val extensionTitle: StateFlow<String?> = extensionTitleState.asStateFlow()

  /**
   * The text extensions set with `ctx.ui.setStatus`, by status key, with the engine's ANSI styling left in. Like the title, the
   * statuses last until a move to another session, where the engine's terminal UI clears them too, and across the engine restarts
   * OOPBoT makes, through [SessionRepository.extensionStatuses].
   */
  val extensionStatuses: StateFlow<Map<String, String>> = extensionStatusesState.asStateFlow()

  /**
   * The widgets extensions set with `ctx.ui.setWidget`, by widget key, in the order the composer shows them. Like the
   * statuses, they last until a move to another session and across the engine restarts OOPBoT makes, through
   * [SessionRepository.extensionWidgets].
   */
  val extensionWidgets: StateFlow<Map<String, ExtensionWidget>> = extensionWidgetsState.asStateFlow()

  /** How full the context window is, from `get_session_stats`; null until engine first answered. */
  val contextUsage: StateFlow<ContextUsage?> = contextUsageState.asStateFlow()

  /** The timeline's run state while the engine is up; false once it exited or failed. */
  override val busy: StateFlow<Boolean> = combine(timeline.state, stateFlow) { timelineState, processState ->
    timelineState.busy && processState == AgentProcessState.Ready
  }.stateIn(processScope, SharingStarted.Eagerly, false)

  /** The `oopbot-background` extension's running tasks, plus finished ones whose result the agent hasn't started on. */
  val backgroundTasks: StateFlow<Int> = backgroundTasksState.asStateFlow()

  /** The chat's subagents since the user's last message, running or finished; see [SubagentRun]. */
  val subagentRuns: StateFlow<List<SubagentRun>> = subagentRunsState.asStateFlow()

  /** When each subagent active as the chat's engine went away was cut off, by tool call id, in epoch milliseconds. */
  val subagentsCutOff: StateFlow<Map<String, Long>> = subagentsCutOffState.asStateFlow()

  /** Whether the chat's `subagent` tool is another extension's, whose calls are ordinary tool calls to OOPBoT. */
  val subagentsStandingAside: StateFlow<Boolean> = subagentsStandingAsideState.asStateFlow()

  /** Whether the chat's remote host was lost; the user connecting it again [RemoteOutages.clear]s that. */
  val remoteOutages = RemoteOutages(cwd, remoteHosts, processScope) { sendChannel(RemoteOutages.TOPIC, it) }

  /** The runs subagent screens follow, with their transcripts as they run. */
  val liveSubagents = LiveSubagents(processScope, ::sendSubagents)

  /** Whether the chat shows as working: a run is [busy], or the agent waits on [backgroundTasks]. */
  val working: StateFlow<Boolean> = combine(busy, backgroundTasksState) { running, tasks -> running || tasks > 0 }
    .stateIn(processScope, SharingStarted.Eagerly, false)

  /**
   * [working], let go [HOLD_GRACE_MILLIS] late: a task's start and end reach the app on OOPBoT's channel, apart from
   * The engine's events, so a run settling and a task starting, or a task ending and the run it wakes, can arrive a moment
   * apart, and neither the keep-alive nor the registry may let go of the engine in between.
   */
  override val holdsEngine: StateFlow<Boolean> =
    working.releasedAfter(HOLD_GRACE_MILLIS).stateIn(processScope, SharingStarted.Eagerly, false)

  override val waitingOnBackground: StateFlow<Boolean> =
    backgroundTasksState.map { it > 0 }.releasedAfter(HOLD_GRACE_MILLIS)
      .stateIn(processScope, SharingStarted.Eagerly, false)

  /**
   * Steering/follow-up messages the engine queues for a later turn, as its `queue_update` events last said, let go
   * [HOLD_GRACE_MILLIS] late like [holdsEngine]: a queue emptying into the turn that takes it must not read as idle in
   * between, and parking in that gap would discard the messages.
   */
  override val queuedWork: StateFlow<Boolean> =
    timeline.state.map { it.queue.isNotEmpty() }.releasedAfter(HOLD_GRACE_MILLIS)
      .stateIn(processScope, SharingStarted.Eagerly, false)

  /** Whether the latest start/restart was authorized to connect from the background. */
  @Volatile
  private var lastAllowBackground: Boolean = launchOptions.allowBackground

  init {
    // One reader, conflated: a burst of turn ends costs one get_session_stats, and answers never land out of order.
    processScope.launch {
      contextUsageRequests.consumeEach {
        try {
          contextUsageState.value = ContextUsage.from(call("get_session_stats"))
        } catch (_: RpcError) {
          // The engine stopped or is restarting; the meter keeps its last reading until the next refresh.
        }
      }
    }
    processScope.launch {
      indexRequests.consumeEach {
        val path = sessionFileState.value
        if (path != null) {
          try {
            val messages = getMessages()
            if (messages.length() > 0) sessions.cacheMessages(path, messages)
          } catch (_: RpcError) {
            // The engine stopped or is restarting; the next start or turn end indexes the history.
          }
        }
      }
    }
    // Last in construction: an immediate dispatcher starts connecting inline.
    startJob = processScope.launch { connect(allowBackground = lastAllowBackground) }
  }

  /** Reconnects with the same cwd and session file, keeping the timeline until the new history arrives. */
  override fun restart(allowBackground: Boolean) {
    lastAllowBackground = allowBackground
    park()
    startJob = processScope.launch { connect(allowBackground = allowBackground) }
  }

  override fun promoteToBackground() {
    when (stateFlow.value) {
      AgentProcessState.Ready -> return
      AgentProcessState.Starting -> if (lastAllowBackground) return
      is AgentProcessState.Installing, is AgentProcessState.Failed, is AgentProcessState.Exited -> Unit
    }
    restart(allowBackground = true)
  }

  /**
   * Ends the engine but keeps the timeline, so [restart] shows the history at once. Starting until then: the timeline is only
   * a copy of the engine's history while the engine is down, and nothing can be sent to it.
   */
  override fun park() {
    keepExtensionUi()
    startJob?.cancel()
    connection?.close()
    connection = null
    forgetChannel()
    timeline.clearDialogs()
    stateFlow.value = AgentProcessState.Starting
  }

  override fun close() {
    keepExtensionUi()
    startJob?.cancel()
    connection?.close()
    connection = null
    forgetChannel()
    job.cancel()
  }

  /**
   * Returns the engine's `disposition`: `started`, `queued` or `handled`. The engine answers only after the extensions' `input` and
   * `before_agent_start` handlers, a slash command's whole run, and any compaction due first; handlers can wait on the
   * user's answers, so this waits without a deadline and with no watchdog behind it — one would kill a handler
   * legitimately waiting on the user. An engine that stops answering is caught by [resync], and a closed connection
   * ends the wait.
   */
  suspend fun prompt(message: String, images: List<ImagePart> = emptyList()): String {
    val params = messageParams(message, images)
      // The engine only reads streamingBehavior while a run is streaming, so steering is safe to always request
      // and avoids a rejection when a run starts between the UI's busy check and this command.
      .put("streamingBehavior", "steer")
    return call("prompt", params, timeoutMillis = null).optString("disposition")
  }

  /**
   * Like [prompt], but a busy engine queues [message] as a follow-up — its own turn after the running one —
   * instead of steering into that turn. Scheduled runs use this so firing during a user turn never merges
   * into it. Returns the engine's `disposition`: `started`, `queued` or `handled`.
   */
  suspend fun promptFollowUp(message: String): String {
    val params = messageParams(message, emptyList()).put("streamingBehavior", "followUp")
    return call("prompt", params, timeoutMillis = null).optString("disposition")
  }

  /**
   * Removes the first queued follow-up whose text is exactly [message]; true when one was still queued.
   * False means it already left the queue (its turn started, or the queue was cleared), so the caller must
   * not assume the running turn is the one it queued. Other queued messages are untouched, unlike [clearQueue].
   */
  suspend fun removeQueuedFollowUp(message: String): Boolean =
    call("remove_queued_follow_up", JSONObject().put("message", message)).optBoolean("removed")

  /**
   * Queues [message] as a steer, even while the engine is idle, since the next run the engine starts takes the queued steers into
   * its first turn. Returns the engine's `disposition`: `queued`, or `handled` when an extension consumed it. The engine answers after
   * the extensions' `input` handlers, which can wait on the user, so this waits without a deadline and with no
   * watchdog behind it, as [prompt] does.
   */
  suspend fun steer(message: String, images: List<ImagePart> = emptyList()): String =
    call("steer", messageParams(message, images), timeoutMillis = null).optString("disposition")

  /**
   * Stops the engine's run, which stops every subagent with it, and cancels the questions only they could have asked, as
   * [stopAllSubagents] does. A question the parent may have asked goes too: the engine stops waiting on it when the run
   * ends and sends a cancel, so keeping its card would let the user answer a question nobody listens to any more.
   */
  override suspend fun abort() {
    stoppingSubagents(runId = null) { call("abort") }
  }

  /** Asks the engine's `oopbot-background` extension to stop every task it runs; each one's result still reaches the chat. */
  override suspend fun stopBackgroundTasks() {
    val channel = connection?.channel ?: return
    try {
      channel.sendLine("""{"type":"${HostProtocol.CHANNEL}","topic":"$BACKGROUND_TOPIC","data":{"action":"stop"}}""")
    } catch (_: IOException) {
      // The engine is gone, and its tasks with it.
    }
  }

  /** Sends [text] to the running subagent [runId], which reads it after its current tool call, like a steer. */
  suspend fun steerSubagent(runId: String, text: String) {
    sendSubagents(JSONObject().put("action", "steer").put("id", runId).put("text", text))
  }

  /** Stops subagent [runId]; its `subagent` tool call returns, saying the user stopped it, and the parent carries on. */
  suspend fun stopSubagent(runId: String) {
    stoppingSubagents(runId) { sendSubagents(JSONObject().put("action", "stop").put("id", runId)) }
  }

  /** Stops every subagent the chat runs or has queued. */
  suspend fun stopAllSubagents() {
    stoppingSubagents(runId = null) { sendSubagents(JSONObject().put("action", "stopAll")) }
  }

  /**
   * Runs [stop], which stops subagent [runId] or every one when it's null, then cancels the questions only the stopped
   * runs could have asked; see [questionsStopCancels]. The asker and the questions come from one published timeline,
   * taken before [stop], so a question that arrives meanwhile isn't cancelled. The runs are read after the timeline:
   * the reader updates both in stream order, so each run that asked one of those questions still has its call in
   * flight there until the question is answered.
   */
  private suspend inline fun stoppingSubagents(runId: String?, stop: () -> Unit) {
    val shown = timeline.state.value
    val asker = askingSubagent(shown, subagentRunsState.value)
    val cancelled = questionsStopCancels(asker, runId, shown.pendingUiIds)
    stop()
    cancelled.forEach { respondUi(it, UiAnswer.Cancelled) }
  }

  private suspend fun sendSubagents(data: JSONObject) = sendChannel(SUBAGENTS_TOPIC, data)

  /**
   * Asks `oopbot-remote` to check that the chat's remote host answers now; it tells [remoteOutages] what it found. A
   * local chat's engine has no listener, so nothing answers.
   */
  suspend fun checkRemote() = sendChannel(RemoteOutages.TOPIC, JSONObject().put("action", "check"))

  /** Sends [data] on [topic] to the extension listening there; nothing when no engine runs. */
  private suspend fun sendChannel(topic: String, data: JSONObject) {
    val channel = connection?.channel ?: return
    val line = JSONObject().put("type", HostProtocol.CHANNEL).put("topic", topic).put("data", data)
    try {
      channel.sendLine(line.toString())
    } catch (_: IOException) {
      // The engine is gone, and the extensions with it.
    }
  }

  suspend fun getMessages(): JSONArray = call("get_messages").optJSONArray("messages") ?: JSONArray()

  /** The engine Model objects (`provider`, `id`, `name`, `input`, …). */
  suspend fun availableModels(): List<JSONObject> = call("get_available_models").optJSONArray("models").objects()

  suspend fun setModel(provider: String, modelId: String) {
    val model = call("set_model", JSONObject().put("provider", provider).put("modelId", modelId))
    timeline.setModel(model)
    // The engine clamps the thinking level to what the new model supports.
    syncState()
    // The new model has its own context window.
    refreshContextUsage()
  }

  suspend fun availableThinkingLevels(): List<String> =
    call("get_available_thinking_levels").optJSONArray("levels").strings()

  suspend fun setThinkingLevel(level: String) {
    call("set_thinking_level", JSONObject().put("level", level))
    timeline.setThinkingLevel(level)
    syncState()
  }

  suspend fun setSessionName(name: String) {
    call("set_session_name", JSONObject().put("name", name))
    sessionNameState.value = name
    sessions.refresh()
  }

  /** Empties the engine's steering and follow-up queues and returns their texts. */
  suspend fun clearQueue(): List<String> {
    val data = call("clear_queue")
    return data.optJSONArray("steering").strings() + data.optJSONArray("followUp").strings()
  }

  /**
   * Acquires a ref-counted lease suppressing agent-initiated schedule proposals while a headless scheduled job executes
   * on this process (even when pooled/reused by `AgentRegistry`). Idempotent on repeated [AutoCloseable.close].
   */
  fun suppressScheduleProposals(): AutoCloseable {
    scheduledRunSuppressionCount.incrementAndGet()
    val released = AtomicBoolean(false)
    return AutoCloseable {
      if (released.compareAndSet(false, true)) {
        scheduledRunSuppressionCount.decrementAndGet()
      }
    }
  }

  /** Answers dialog [id] and drops it from the timeline. False when the engine is no longer reachable. */
  suspend fun respondUi(id: String, answer: UiAnswer): Boolean {
    val pendingSchedule = pendingScheduleProposals.remove(id)
    if (pendingSchedule != null) {
      return respondScheduleProposal(id, pendingSchedule, answer)
    }
    timeline.dismissDialog(id)
    val response = JSONObject().put("type", "extension_ui_response").put("id", id)
    when (answer) {
      is UiAnswer.Value -> response.put("value", answer.value)
      is UiAnswer.Confirmed -> response.put("confirmed", answer.confirmed)
      UiAnswer.Cancelled -> response.put("cancelled", true)
    }
    val channel = connection?.channel ?: return false
    return try {
      channel.send(response)
      true
    } catch (_: IOException) {
      false
    }
  }

  private suspend fun respondScheduleProposal(
    requestId: String,
    pending: PendingScheduleProposal,
    answer: UiAnswer,
  ): Boolean {
    pending.timerJob?.cancel()
    timeline.dismissDialog(requestId)
    if (pending.connection.closing || connection !== pending.connection) return false
    return processScope.async(Dispatchers.IO) {
      executeScheduleDecision(requestId, pending, answer)
    }.await()
  }

  @Suppress("ReturnCount", "TooGenericExceptionCaught")
  private suspend fun executeScheduleDecision(
    requestId: String,
    pending: PendingScheduleProposal,
    answer: UiAnswer,
  ): Boolean {
    val target = pending.connection
    if (answer !is UiAnswer.Confirmed || !answer.confirmed) {
      val reason = if (answer == UiAnswer.Cancelled) {
        "Schedule proposal cancelled"
      } else {
        "User rejected the schedule proposal"
      }
      return sendScheduleResponse(target, requestId, status = "rejected", error = reason)
    }

    val approver = scheduleProposalHandler?.approver
      ?: return sendScheduleResponse(target, requestId, status = "invalid", error = "Scheduling is unavailable")
    val built = pending.proposal.toNewScheduledJob(
      approvalNowMillis = scheduleClock(),
      activeSessionFile = sessionFileState.value,
    )
    if (built is ScheduleJobBuildOutcome.Invalid) {
      return sendScheduleResponse(target, requestId, status = "invalid", error = built.error)
    }
    val draft = (built as ScheduleJobBuildOutcome.Ready).draft
    val created = try {
      approver.createJob(draft)
    } catch (error: CancellationException) {
      throw error
    } catch (error: Exception) {
      return sendScheduleResponse(
        targetConnection = target,
        requestId = requestId,
        status = "invalid",
        error = error.message ?: "Failed to save schedule",
      )
    }
    return withContext(NonCancellable) {
      if (!created.enabled || created.nextRunAt == null) {
        runCatching { approver.deleteJob(created.id) }
        sendScheduleResponse(
          targetConnection = target,
          requestId = requestId,
          status = "invalid",
          error = "Scheduled trigger is no longer in the future",
        )
      } else {
        sendScheduleResponse(
          targetConnection = target,
          requestId = requestId,
          status = "approved",
          jobId = created.id,
          nextRunAt = created.nextRunAt,
        )
      }
    }
  }

  private suspend fun sendScheduleResponse(
    targetConnection: Connection,
    requestId: String,
    status: String,
    jobId: String? = null,
    nextRunAt: Long? = null,
    error: String? = null,
  ): Boolean {
    if (targetConnection.closing || connection !== targetConnection) return false
    val data = JSONObject()
      .put("kind", "response")
      .put("requestId", requestId)
      .put("status", status)
      .put("jobId", jobId ?: JSONObject.NULL)
      .put("nextRunAt", nextRunAt ?: JSONObject.NULL)
      .put("error", error ?: JSONObject.NULL)
    val line = JSONObject()
      .put("type", HostProtocol.CHANNEL)
      .put("topic", SCHEDULES_TOPIC)
      .put("data", data)
    return try {
      targetConnection.channel.sendLine(line.toString())
      true
    } catch (_: IOException) {
      false
    }
  }

  /**
   * Sends [command], which moves this process to another session file (fork, clone) unless an extension cancels it,
   * then re-reads state and history. Returns the engine's answer, or null when cancelled. Waits without a deadline
   * and with no watchdog behind it, as [prompt] does: the engine answers after the extensions'
   * `session_before_fork` handlers, which can wait on the user.
   *
   * The old session's extension title, statuses and widgets go first, since the engine starts the new session's extensions,
   * which may set their own, before it answers; [SessionRepository] keeps them for the session left behind. A move that
   * doesn't happen puts back whichever of them the engine didn't change meanwhile. Those extensions notify before the engine answers
   * too, so their notices wait for the new history. The new session starts with the notices that followed messages it
   * kept, unless it has saved notices of its own.
   */
  suspend fun moveSession(command: String, params: JSONObject = JSONObject()): JSONObject? {
    val left = takeDownExtensionUi()
    val previousFile = sessionFileState.value
    timeline.awaitHistory()
    val data = try {
      call(command, params, timeoutMillis = null)
    } catch (error: RpcError) {
      putBack(left)
      timeline.keepHistory()
      throw error
    }
    if (data.optBoolean("cancelled")) {
      putBack(left)
      timeline.keepHistory()
      return null
    }
    previousFile?.let { keepExtensionUi(it, left) }
    applyState(call("get_state"))
    val messages = getMessages()
    val path = sessionFileState.value
    val saved = path?.let { withContext(Dispatchers.IO) { sessions.notices.load(it) } }.orEmpty()
    val kept = messageTimestamps(messages)
    timeline.restoreNotices { placed -> saved.ifEmpty { placed.filter { it.after == null || it.after in kept } } }
    path?.let { sessions.notices.put(it, timeline.savedNotices()) }
    seedTimeline(messages)
    indexMessages(messages)
    refreshContextUsage()
    sessions.refresh()
    return data
  }

  /**
   * Brings the timeline in line with the engine after OOPBoT was away, since events can go missing while it is in the
   * background. The `get_state` write also surfaces a connection that died unnoticed, which [read] then replaces.
   * An engine that cannot answer `get_state` in [RESYNC_TIMEOUT_MILLIS] is unreachable, so this process reconnects; the
   * session file keeps the history.
   */
  suspend fun resync() {
    if (stateFlow.value != AgentProcessState.Ready) return
    val eventsBefore = timeline.appliedEvents
    val data = try {
      call("get_state", timeoutMillis = RESYNC_TIMEOUT_MILLIS)
    } catch (error: RpcError) {
      Log.w(TAG, "Re-sync get_state failed: ${error.reason}")
      if (error.timedOut && stateFlow.value == AgentProcessState.Ready) restart()
      return
    }
    applyState(data)
    val shown = timeline.state.value
    val piWorking = data.optBoolean("isStreaming") || data.optBoolean("isCompacting")
    // Events that arrived meanwhile show the stream is live, and a dialog means the engine waits on the user.
    if (piWorking || !shown.busy || shown.pendingUi != null || timeline.appliedEvents != eventsBefore) return
    val messages = try {
      getMessages()
    } catch (error: RpcError) {
      Log.w(TAG, "Re-sync get_messages failed: ${error.reason}")
      null
    }
    // A run that started while get_messages was answered has delivered events; its stream supersedes this reload.
    if (messages == null || !seedTimeline(messages, ifNoEventsSince = eventsBefore)) return
    indexMessages(messages)
    Log.w(TAG, "The engine was idle but the chat still showed a run; reloaded its history")
    refreshContextUsage()
    sessions.refresh()
  }

  /**
   * Connects; an `oopbot_version` refusal installs the pinned engine once and retries once, and a remote host that isn't signed
   * in is signed in again with its saved password, if it has one, and tried once more.
   */
  private suspend fun connect(allowBackground: Boolean) {
    restoreNotices()
    var installed = false
    var reconnected = false
    while (true) {
      val rejection = attempt(allowBackground) ?: return
      val inBackground = allowBackground && !hostClient.isForeground()
      if (rejection.code == RemoteFailure.NOT_CONNECTED && !reconnected && !inBackground) {
        reconnected = true
        if (remoteOutages.reconnect()) continue
      }
      if (rejection.code != OOPBOT_VERSION || installed || inBackground) {
        val remote = remoteOutages.refused(rejection)
        val failure = if (rejection.code == OOPBOT_VERSION) {
          HostFailure.NodeTooOld(hostClient.expectedOopbotVersion).also(hostClient::reportFailure)
        } else {
          null
        }
        timeline.setConnectionLost(false)
        stateFlow.value = AgentProcessState.Failed(
          rejection.error,
          failure = failure,
          code = rejection.code,
          remote = remote,
        )
        return
      }
      installed = true
      if (!install()) return
    }
  }

  /** Before the first connection, so a notice the engine sends while starting joins the saved ones instead of replacing them. */
  private suspend fun restoreNotices() {
    if (noticesRestored) return
    sessionFileState.value?.let { path ->
      val saved = withContext(Dispatchers.IO) { sessions.notices.load(path) }
      timeline.restoreNotices { saved }
    }
    noticesRestored = true
  }

  /** One connection; returns the host's refusal, or null once [state] is Ready, Exited or Failed. */
  private suspend fun attempt(allowBackground: Boolean): HostRejected? {
    stateFlow.value = AgentProcessState.Starting
    forgetChannel()
    val disabled = disabledExtensions.value
    if (disabled != extensionUiConfiguration) {
      takeDownExtensionUi()
      extensionUiConfiguration = disabled
    }
    val channel = try {
      val sessionPath = sessionFileState.value
      val engine = if (sessionPath == null) launchOptions.engineOverride ?: activeEngine.value else null
      hostClient.openRpc(cwd, sessionPath, disabled, engine, allowBackground = allowBackground)
    } catch (failure: HostFailure) {
      timeline.setConnectionLost(false)
      stateFlow.value = AgentProcessState.Failed(failure.message, failure)
      return null
    }
    val mismatch = helloVersionMismatch(channel.hello, hostClient.expectedOopbotVersion)
    if (mismatch != null) {
      channel.close()
      return mismatch
    }
    val current = Connection(channel)
    connection = current
    // Off the main thread: a streamed reply delivers dozens of events a second.
    processScope.launch(Dispatchers.Default) { read(current) }
    return try {
      applyState(current.rpc.call("get_state"))
      val messages = current.rpc.call("get_messages").optJSONArray("messages") ?: JSONArray()
      seedTimeline(messages)
      indexMessages(messages)
      timeline.setConnectionLost(false)
      stateFlow.value = AgentProcessState.Ready
      refreshContextUsage()
      null
    } catch (error: RpcError) {
      current.close()
      val rejection = current.rejection ?: error.cause as? HostRejected
      // An exit while starting was already reported by the reader.
      if (rejection == null && stateFlow.value !is AgentProcessState.Exited) {
        timeline.setConnectionLost(false)
        stateFlow.value = AgentProcessState.Failed(error.message)
      }
      rejection
    }
  }

  /**
   * [ChatTimeline.seed] off the main thread, where this process otherwise runs: a long history takes a while to turn
   * into rows. The timeline's lock already guards it against the reader applying events meanwhile.
   */
  private suspend fun seedTimeline(messages: JSONArray, ifNoEventsSince: Long? = null): Boolean =
    withContext(Dispatchers.Default) { timeline.seed(messages, ifNoEventsSince) }

  /** Installs the pinned engine once after a `engine_version` refusal; false (with [state] Failed) when that failed. */
  private suspend fun install(): Boolean {
    stateFlow.value = AgentProcessState.Installing(null)
    try {
      keepAlive?.acquire("install engine").use {
        hostClient.ensure { line -> stateFlow.value = AgentProcessState.Installing(line) }
      }
      return true
    } catch (failure: HostFailure) {
      timeline.setConnectionLost(false)
      stateFlow.value = AgentProcessState.Failed(failure.message, failure)
    } catch (rejected: HostRejected) {
      timeline.setConnectionLost(false)
      stateFlow.value = AgentProcessState.Failed(rejected.error, code = rejected.code)
    } catch (_: JSONException) {
      timeline.setConnectionLost(false)
      stateFlow.value = AgentProcessState.Failed(AppStrings.get(R.string.agent_install_failed))
    }
    return false
  }

  private suspend fun read(current: Connection) {
    try {
      current.channel.lines.collect { line -> dispatch(current, line) }
      if (!current.closing && current.rejection == null && connection === current) onConnectionEnded(current)
    } finally {
      // After onConnectionEnded, so a command failing on this exit sees the Exited state.
      current.rpc.close()
    }
  }

  /**
   * The connection ended unasked. Without the host's `oopbot_exit` the connection dropped rather than the engine exiting,
   * which the chat notes: what ended it, Termux or the host alone, isn't known. A connection that was working
   * reconnects and reloads the history; the engine stopped with it, so no run survives. Otherwise, or on a second drop within
   * [AUTO_RECONNECT_INTERVAL_MILLIS] (so a failing host cannot loop), the timeline shows an exit banner.
   */
  private fun onConnectionEnded(current: Connection) {
    val exit = current.exit
    val dropped = exit == null && stateFlow.value == AgentProcessState.Ready
    if (dropped) timeline.setConnectionLost(true)
    val now = SystemClock.elapsedRealtime()
    val recentlyReconnected = lastAutoReconnectAt?.let { now - it < AUTO_RECONNECT_INTERVAL_MILLIS } ?: false
    if (dropped && !recentlyReconnected) {
      Log.w(TAG, "Connection to the engine dropped without an exit record; reconnecting")
      lastAutoReconnectAt = now
      timeline.clearDialogs()
      processScope.launch(Dispatchers.Main) { restart(allowBackground = lastAllowBackground) }
      return
    }
    val code = if (exit == null || exit.isNull("code")) null else exit.optInt("code")
    val signal = exit?.opt("signal") as? String
    Log.w(TAG, "The engine stopped: exitRecord=${exit != null} code=$code signal=$signal")
    val stderr = exit?.optString("stderr").orEmpty()
    timeline.setConnectionLost(false)
    stateFlow.value = AgentProcessState.Exited(code, signal, stderr)
    forgetChannel()
    timeline.showExit(code, stderr)
  }

  private fun dispatch(current: Connection, line: JSONObject) {
    val type = line.optString("type")
    when {
      type == "response" -> current.rpc.onResponse(line)

      HostProtocol.isExit(type) -> current.exit = line

      // A line from a connection already replaced can't tell what the current engine runs.
      HostProtocol.isChannel(type) -> if (connection === current) onChannel(current, line)

      HostProtocol.isResult(type) -> HostRejected.from(line)?.let { rejection ->
        current.rejection = rejection
        current.rpc.close(rejection)
      }

      else -> onEvent(line)
    }
  }

  /** A message from one of OOPBoT's bundled extensions; topics the app doesn't know are left alone. */
  private fun onChannel(current: Connection, line: JSONObject) {
    val data = line.optJSONObject("data") ?: return
    when (line.optString("topic")) {
      BACKGROUND_TOPIC -> backgroundTasksState.value = data.optInt("active")

      SUBAGENTS_TOPIC -> when {
        data.has("runs") -> {
          subagentsStandingAsideState.value = data.optBoolean("standingAside")
          subagentRunsState.value = SubagentRun.listFrom(data)
        }

        else -> liveSubagents.onMessage(data)
      }

      RemoteOutages.TOPIC -> remoteOutages.onMessage(data)

      SCHEDULES_TOPIC -> handleScheduleChannel(current, data)
    }
  }

  /** Forgets what the last connection's engine said over OOPBoT's channel, none of which outlives that engine. */
  private fun forgetChannel() {
    backgroundTasksState.value = 0
    remoteOutages.clear()
    clearPendingScheduleProposals()
    clearSubagents()
  }

  private fun clearPendingScheduleProposals() {
    val entries = pendingScheduleProposals.entries.toList()
    pendingScheduleProposals.clear()
    for ((_, pending) in entries) {
      pending.timerJob?.cancel()
    }
  }

  private fun handleScheduleChannel(current: Connection, data: JSONObject) {
    val requestId = (data.opt("requestId") as? String)?.trim().orEmpty()
    if (requestId.isEmpty()) return
    when (data.optString("kind")) {
      "cancel" -> {
        val existing = pendingScheduleProposals[requestId] ?: return
        if (existing.connection === current && pendingScheduleProposals.remove(requestId, existing)) {
          existing.timerJob?.cancel()
          timeline.dismissDialog(requestId)
        }
      }

      "propose" -> handleScheduleProposal(current, requestId, data)

      "list" -> handleScheduleManage(current, requestId, jobId = null)

      "cancel_schedule" -> handleScheduleManage(
        current,
        requestId,
        jobId = (data.opt("jobId") as? String)?.trim().orEmpty(),
      )
    }
  }

  @Suppress("ReturnCount")
  private fun handleScheduleProposal(current: Connection, requestId: String, data: JSONObject) {
    if (scheduledRunSuppressionCount.get() > 0) {
      rejectScheduleProposalAsync(current, requestId, "Schedule proposals are disabled during automated scheduled runs")
      return
    }
    val handler = scheduleProposalHandler
    if (handler == null) {
      rejectScheduleProposalAsync(current, requestId, "Scheduling is unavailable")
      return
    }
    val proposalJson = data.optJSONObject("proposal")
    if (proposalJson == null) {
      rejectScheduleProposalAsync(current, requestId, "Missing schedule proposal payload")
      return
    }
    val now = scheduleClock()
    val zone = scheduleZone()
    val parsed = handler.parse(
      proposalJson = proposalJson,
      processCwd = cwd,
      knownWorkspaces = knownWorkspaces.value,
      nowMillis = now,
      systemZoneId = zone,
    )
    if (parsed is ScheduleProposalParseOutcome.Invalid) {
      rejectScheduleProposalAsync(current, requestId, parsed.error)
      return
    }
    val proposal = (parsed as ScheduleProposalParseOutcome.Valid).proposal
    val timeoutMillis = (data.opt("timeout") as? Number)?.toLong()?.takeIf { it > 0L }
    enqueueScheduleProposal(current, requestId, proposal, timeoutMillis, now, zone)
  }

  /**
   * Answers `list_schedules`/`cancel_schedule` for this chat only. Ownership is derived from this process's active
   * session file, never from the payload, so an agent cannot name another chat's session to reach its schedules;
   * no approval card is shown because cancelling is scoped to schedules this chat already owns.
   */
  private fun handleScheduleManage(current: Connection, requestId: String, jobId: String?) {
    processScope.launch(Dispatchers.IO) {
      val approver = scheduleProposalHandler?.approver
      val activeSession = sessionFileState.value?.takeIf { it.isNotBlank() }
      when {
        approver == null -> sendScheduleResponse(
          targetConnection = current,
          requestId = requestId,
          status = "invalid",
          error = "Scheduling is unavailable",
        )

        activeSession == null -> sendScheduleResponse(
          targetConnection = current,
          requestId = requestId,
          status = "invalid",
          error = "This chat has no session file yet, so it owns no schedules to list or cancel",
        )

        jobId == null -> {
          val jobs = approver.listJobsForSession(activeSession)
          sendScheduleManageResponse(current, requestId, status = "listed") { data ->
            data.put("jobs", JSONArray().apply { jobs.forEach { put(scheduleJobJson(it)) } })
          }
        }

        jobId.isEmpty() -> sendScheduleResponse(
          targetConnection = current,
          requestId = requestId,
          status = "invalid",
          error = "jobId is required; call list_schedules first",
        )

        else -> {
          val cancelled = approver.cancelJobForSession(jobId, activeSession)
          if (cancelled == null) {
            sendScheduleResponse(
              targetConnection = current,
              requestId = requestId,
              status = "invalid",
              error = "No schedule with that id belongs to this chat; " +
                "call list_schedules for this chat's schedules, or cancel other chats' schedules " +
                "in the app's Schedules screen",
            )
          } else {
            sendScheduleManageResponse(current, requestId, status = "cancelled") { data ->
              data.put("jobId", cancelled.id)
              data.put("name", cancelled.name)
            }
          }
        }
      }
    }
  }

  private fun scheduleJobJson(job: ScheduledJob): JSONObject = JSONObject()
    .put("jobId", job.id)
    .put("name", job.name)
    .put("kind", job.spec.kind.wire)
    .put("everyMinutes", (job.spec as? ScheduleSpec.Interval)?.everyMinutes ?: JSONObject.NULL)
    .put("expression", (job.spec as? ScheduleSpec.Cron)?.expression ?: JSONObject.NULL)
    .put("triggerAtMillis", (job.spec as? ScheduleSpec.Once)?.triggerAtMillis ?: JSONObject.NULL)
    .put("timezone", job.timezone)
    .put("cwd", job.cwd)
    .put("targetChat", if (job.sessionPath != null) "current" else "new")
    .put("prompt", job.prompt)
    .put("enabled", job.enabled)
    .put("nextRunAt", job.nextRunAt ?: JSONObject.NULL)
    .put("lastStatus", job.lastStatus.wire)
    .put("overlapPolicy", job.overlapPolicy.wire)
    .put("misfirePolicy", job.misfirePolicy.wire)
    .put("maxRunMinutes", job.maxRunSeconds / 60)

  private suspend fun sendScheduleManageResponse(
    targetConnection: Connection,
    requestId: String,
    status: String,
    fill: (JSONObject) -> Unit,
  ): Boolean {
    if (targetConnection.closing || connection !== targetConnection) return false
    val data = JSONObject()
      .put("kind", "response")
      .put("requestId", requestId)
      .put("status", status)
    fill(data)
    val line = JSONObject()
      .put("type", HostProtocol.CHANNEL)
      .put("topic", SCHEDULES_TOPIC)
      .put("data", data)
    return try {
      targetConnection.channel.sendLine(line.toString())
      true
    } catch (_: IOException) {
      false
    }
  }

  private fun rejectScheduleProposalAsync(current: Connection, requestId: String, error: String) {
    processScope.launch {
      sendScheduleResponse(targetConnection = current, requestId = requestId, status = "invalid", error = error)
    }
  }

  private fun enqueueScheduleProposal(
    current: Connection,
    requestId: String,
    proposal: PendingScheduleDraft,
    timeoutMillis: Long?,
    nowMillis: Long,
    zone: ZoneId,
  ) {
    if (current.closing || connection !== current) return
    val entry = PendingScheduleProposal(current, proposal)
    val timerJob = timeoutMillis?.let { waitMillis ->
      processScope.launch {
        delay(waitMillis)
        if (pendingScheduleProposals.remove(requestId, entry)) {
          timeline.dismissDialog(requestId)
          sendScheduleResponse(
            targetConnection = current,
            requestId = requestId,
            status = "rejected",
            error = "Timed out waiting for user approval",
          )
        }
      }
    }
    entry.timerJob = timerJob
    pendingScheduleProposals.put(requestId, entry)?.timerJob?.cancel()
    timeline.enqueueDialog(
      ExtensionUiRequest(
        id = requestId,
        method = SCHEDULE_PROPOSAL_METHOD,
        title = AppStrings.get(R.string.chat_schedule_proposal_title),
        message = proposal.summary(nowMillis, zone),
        options = emptyList(),
        placeholder = null,
        prefill = null,
        expiresAt = timeoutMillis?.let { nowMillis + it },
        scheduleProposal = proposal.uiModel,
      ),
    )
    if (current.closing || connection !== current) {
      pendingScheduleProposals.remove(requestId, entry)
      timerJob?.cancel()
      val active = pendingScheduleProposals[requestId]
      if (active == null || active === entry) {
        timeline.dismissDialog(requestId)
      }
    }
  }

  /** Forgets what the last connection's engine said about its subagents, noting when the active ones were cut off. */
  private fun clearSubagents() {
    val active = subagentRunsState.value.filter { it.status.active }
    if (active.isNotEmpty()) {
      val now = System.currentTimeMillis()
      subagentsCutOffState.update { cutOff -> cutOff + active.associate { it.toolCallId to now } }
    }
    subagentRunsState.value = emptyList()
    subagentsStandingAsideState.value = false
    liveSubagents.clear()
  }

  private fun onEvent(event: JSONObject) {
    timeline.apply(event)
    when (event.optString("type")) {
      // Each turn adds a response and tool results to the context; compaction shrinks it.
      "turn_end", "compaction_end" -> refreshContextUsage()

      // The engine saves each message as its message_end goes out; a new chat's first one creates its session file.
      "message_end" -> if (event.optJSONObject("message")?.optString("role") == "user") {
        sessionFileState.value?.let(sessions::refreshIfUnlisted)
      }

      "agent_settled" -> {
        refreshContextUsage()
        sessions.refresh()
        indexRequests.trySend(Unit)
      }

      "session_info_changed" -> {
        sessionNameState.value = event.opt("name") as? String
        setExtensionTitle(null)
        sessions.refresh()
      }

      "extension_ui_request" -> extensionUi(event)

      "thinking_level_changed" -> timeline.setThinkingLevel(event.opt("level") as? String)
    }
  }

  private fun extensionUi(event: JSONObject) {
    when (event.optString("method")) {
      "setTitle" -> {
        setExtensionTitle(event.optString("title").takeIf { it.isNotBlank() })
        return
      }

      "setStatus" -> {
        setExtensionStatus(event)
        return
      }

      "setWidget" -> {
        setExtensionWidget(event)
        return
      }
    }
    // The engine sends a cancel when it stops waiting on a dialog (timeout or abort), so the dialog goes at once; the
    // timer below is only the backstop when that cancel never arrives.
    val timeout = dialogTimeoutMillis(event)?.takeIf { it > 0 } ?: return
    val id = event.optString("id")
    processScope.launch {
      delay(timeout)
      timeline.dismissDialog(id)
    }
  }

  /** The engine's reader thread is the only caller, so the count has a single writer. */
  private fun setExtensionTitle(title: String?) {
    extensionTitleChanges++
    extensionTitleState.value = title
  }

  /** Sets or, without `statusText`, clears one key's status. */
  private fun setExtensionStatus(event: JSONObject) {
    val key = event.opt("statusKey") as? String ?: return
    val text = event.opt("statusText") as? String
    synchronized(extensionUiLock) {
      extensionStatusKeysChanged += key
      val statuses = extensionStatusesState.value
      extensionStatusesState.value = if (text == null) statuses - key else statuses + (key to text)
    }
  }

  private fun setExtensionWidget(event: JSONObject) {
    synchronized(extensionUiLock) {
      extensionWidgetsState.value = withWidget(extensionWidgetsState.value, event) ?: return
      extensionWidgetKeysChanged += event.getString("widgetKey")
    }
  }

  /** The extension title, statuses and widgets [moveSession] took down, with the title's change count then. */
  private class LeftExtensionUi(
    val title: String?,
    val titleChanges: Int,
    val statuses: Map<String, String>,
    val widgets: Map<String, ExtensionWidget>,
  )

  private fun takeDownExtensionUi(): LeftExtensionUi {
    val left = synchronized(extensionUiLock) {
      extensionStatusKeysChanged.clear()
      extensionWidgetKeysChanged.clear()
      LeftExtensionUi(
        extensionTitleState.value,
        extensionTitleChanges,
        extensionStatusesState.value,
        extensionWidgetsState.value,
      ).also {
        extensionStatusesState.value = emptyMap()
        extensionWidgetsState.value = emptyMap()
      }
    }
    extensionTitleState.value = null
    return left
  }

  /** Puts back what [takeDownExtensionUi] took down, except the title or the status and widget keys the engine changed since. */
  private fun putBack(left: LeftExtensionUi) {
    if (extensionTitleChanges == left.titleChanges) extensionTitleState.value = left.title
    synchronized(extensionUiLock) {
      extensionStatusesState.value =
        left.statuses.filterKeys { it !in extensionStatusKeysChanged } + extensionStatusesState.value
      extensionWidgetsState.value =
        left.widgets.filterKeys { it !in extensionWidgetKeysChanged } + extensionWidgetsState.value
    }
  }

  /** Hands the extension UI to [SessionRepository] for the next engine on this session, whichever process that is. */
  private fun keepExtensionUi() {
    val sessionFile = sessionFileState.value ?: return
    val ui = LeftExtensionUi(
      extensionTitleState.value,
      extensionTitleChanges,
      extensionStatusesState.value,
      extensionWidgetsState.value,
    )
    keepExtensionUi(sessionFile, ui)
  }

  private fun keepExtensionUi(sessionFile: String, left: LeftExtensionUi) {
    if (extensionUiConfiguration != disabledExtensions.value) return
    sessions.extensionTitles.keep(sessionFile, left.title)
    sessions.extensionStatuses.keep(sessionFile, left.statuses.ifEmpty { null })
    sessions.extensionWidgets.keep(sessionFile, left.widgets.ifEmpty { null })
  }

  private fun refreshContextUsage() {
    contextUsageRequests.trySend(Unit)
  }

  private fun indexMessages(messages: JSONArray) {
    if (messages.length() == 0) return
    val path = sessionFileState.value ?: return
    processScope.launch { sessions.cacheMessages(path, messages) }
  }

  private fun applyState(data: JSONObject) {
    (data.opt("sessionFile") as? String)?.let { path ->
      val named = sessionFileState.value == null
      sessionFileState.value = path
      // A new chat learns its session file here, so the notices it showed before are saved now. Set first, so a notice
      // arriving meanwhile is saved by the timeline's callback instead.
      if (named) sessions.notices.put(path, timeline.savedNotices())
    }
    (data.opt("sessionId") as? String)?.let { sessionIdState.value = it }
    sessionNameState.value = data.opt("sessionName") as? String
    // With no usable model the engine (1.1.0, still in 1.5.0) reports a placeholder whose provider is "unknown" rather than
    // omitting it.
    timeline.setModel(data.optJSONObject("model")?.takeUnless { it.optString("provider") == "unknown" })
    timeline.setThinkingLevel(data.opt("thinkingLevel") as? String)
  }

  /** Best-effort `get_state` after a change the engine may have adjusted; events and the next change correct a miss. */
  private suspend fun syncState() {
    try {
      applyState(call("get_state"))
    } catch (_: RpcError) {
      // The change itself succeeded; a stale level or model label is corrected by the next get_state.
    }
  }

  /** The engine's RPC [command]; throws [RpcError]. A null [timeoutMillis] waits until the engine answers or exits. */
  suspend fun call(
    command: String,
    params: JSONObject = JSONObject(),
    timeoutMillis: Long? = RpcClient.TIMEOUT_MILLIS,
  ): JSONObject {
    val rpc = connection?.rpc ?: throw RpcError(command, RpcError.Reason.NotRunning)
    return rpc.call(command, params, timeoutMillis)
  }

  internal companion object {
    const val TAG = "OopbotAgent"

    /** Counts out [unnamedTag]s; one per process, never reused while the app runs. */
    private val unnamedTags = AtomicInteger(0)

    /** The `oopbot-background` extension's topic on OOPBoT's channel. */
    const val BACKGROUND_TOPIC = "background"

    /** The `oopbot-schedules` extension's topic on OOPBoT's channel. */
    const val SCHEDULES_TOPIC = "schedules"

    /** Dialog method rendered by `ScheduleProposalCard` above the chat composer. */
    const val SCHEDULE_PROPOSAL_METHOD = "schedule_proposal"

    /** How long [holdsEngine] stays true once nothing holds the engine; OOPBoT's channel and the engine's output arrive milliseconds apart. */
    const val HOLD_GRACE_MILLIS = 2_000L

    const val RESYNC_TIMEOUT_MILLIS = 15_000L
    const val AUTO_RECONNECT_INTERVAL_MILLIS = 60_000L
  }
}

private const val OOPBOT_VERSION = "oopbot_version"

internal fun helloVersionMismatch(hello: JSONObject, expectedVersion: String): HostRejected? {
  val reported = HostHello.from(hello).oopbotVersion?.trim()?.takeIf { it.isNotEmpty() } ?: return null
  if (reported == expectedVersion) return null
  return HostRejected(OOPBOT_VERSION, "OOPBoT engine $reported does not match required $expectedVersion.")
}

/** The `message` and `images` of the engine's `prompt` and `steer`. */
private fun messageParams(message: String, images: List<ImagePart>): JSONObject {
  val params = JSONObject().put("message", message)
  if (images.isEmpty()) return params
  val parts = images.map { JSONObject().put("type", "image").put("data", it.data).put("mimeType", it.mimeType) }
  return params.put("images", JSONArray(parts))
}

/** The engine `timestamp` of every message in a `get_messages` history. */
private fun messageTimestamps(messages: JSONArray): Set<Long> = (0 until messages.length()).mapNotNullTo(HashSet()) {
  messages.optJSONObject(it)?.optLong("timestamp")?.takeIf { timestamp -> timestamp > 0 }
}
