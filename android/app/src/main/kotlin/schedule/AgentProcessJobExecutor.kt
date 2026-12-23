package app.oopbot.schedule

import android.content.Context
import app.oopbot.agent.AgentProcess
import app.oopbot.agent.AgentProcessState
import app.oopbot.agent.AgentRegistry
import app.oopbot.agent.ErrorCause
import app.oopbot.agent.ProcessLaunchOptions
import app.oopbot.agent.RpcError
import app.oopbot.agent.TimelineItem
import app.oopbot.agent.TimelineState
import app.oopbot.agent.TooManyRunning
import app.oopbot.agent.text
import app.oopbot.core.model.ScheduleRunStatus
import app.oopbot.core.model.ScheduledJob
import app.oopbot.core.model.ScheduledPromptEnvelope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

/** Narrow session surface used by [AgentProcessJobExecutor] so all execution edge cases are JVM-testable. */
internal interface ScheduledAgentSession {
  val state: StateFlow<AgentProcessState>
  val busy: StateFlow<Boolean>
  val sessionFile: StateFlow<String?>
  val timelineState: StateFlow<TimelineState>
  val completedRuns: Long

  /** Sends [message] as its own turn: started now when idle, queued as a follow-up behind a running turn. */
  suspend fun promptFollowUp(message: String): String

  /** Removes [message] from the follow-up queue; false when it already left the queue. */
  suspend fun removeQueuedFollowUp(message: String): Boolean

  suspend fun abort()

  suspend fun stopBackgroundTasks()

  /** Acquires a ref-counted lease blocking agent-initiated schedule proposals during headless scheduled runs. */
  fun suppressScheduleProposals(): AutoCloseable = AutoCloseable {}
}

/** Narrow opener/cleanup surface bridging [AgentProcessJobExecutor] to [AgentRegistry]. */
internal interface ScheduledAgentOpener {
  suspend fun open(cwd: String, sessionPath: String?, options: ProcessLaunchOptions): ScheduledAgentSession

  suspend fun parkIfHidden(session: ScheduledAgentSession)
}

/**
 * Production [ScheduledJobExecutor] that wakes/reuses an [AgentProcess] through [AgentRegistry] with
 * `allowBackground = true`, sends the scheduled prompt, waits for the turn to settle, inspects timeline errors, and
 * cancels/parks cleanly on timeout or cancellation.
 */
internal class AgentProcessJobExecutor(
  private val opener: ScheduledAgentOpener,
  private val errorText: (ErrorCause) -> String,
  private val connectTimeoutMillis: Long = CONNECT_TIMEOUT_MILLIS,
  private val turnStartGraceMillis: Long = TURN_START_GRACE_MILLIS,
  private val clock: () -> Long = System::currentTimeMillis,
) : ScheduledJobExecutor {
  constructor(registry: AgentRegistry<AgentProcess>, context: Context) : this(
    opener = RegistryAgentOpener(registry),
    errorText = { cause -> cause.text(context.applicationContext.resources) },
  )

  override suspend fun execute(job: ScheduledJob, onSessionPath: (String) -> Unit): JobExecutionResult {
    val session = try {
      opener.open(
        cwd = job.cwd,
        sessionPath = job.sessionPath,
        options = ProcessLaunchOptions(allowBackground = true, engineOverride = job.engine),
      )
    } catch (error: TooManyRunning) {
      return JobExecutionResult(
        status = ScheduleRunStatus.Skipped,
        sessionPath = job.sessionPath,
        error = runCatching { error.message }.getOrElse { "Too many running agents (${error.open}/${error.limit})" },
      )
    }

    val turn = ScheduledTurn()
    return try {
      session.sessionFile.value?.let(onSessionPath)
      session.suppressScheduleProposals().use {
        runOnSession(session, job, onSessionPath, turn)
      }
    } catch (cancelled: CancellationException) {
      withContext(NonCancellable) {
        abortSession(session, turn)
      }
      throw cancelled
    } finally {
      // Runs before CancellationException/TimeoutCancellationException unwinds so TimedOut preserves sessionPath.
      session.sessionFile.value?.let(onSessionPath)
    }
  }

  private suspend fun runOnSession(
    session: ScheduledAgentSession,
    job: ScheduledJob,
    onSessionPath: (String) -> Unit,
    turn: ScheduledTurn,
  ): JobExecutionResult {
    val readyState = withTimeoutOrNull(connectTimeoutMillis) {
      session.state.first { it !is AgentProcessState.Starting && it !is AgentProcessState.Installing }
    } ?: return abortAndFail(session, job, turn, ScheduleRunStatus.TimedOut, "Timed out connecting to agent")

    session.sessionFile.value?.let(onSessionPath)
    val readyError = readyStateFailure(readyState, session, job)
    if (readyError != null) return readyError

    val runsBefore = session.completedRuns
    val prePromptItemKeys = session.timelineState.value.items.mapTo(HashSet()) { it.key }
    val outgoingPrompt = ScheduledPromptEnvelope.format(job, clock())
    turn.sent(outgoingPrompt, prePromptItemKeys)
    val disposition = try {
      session.promptFollowUp(outgoingPrompt)
    } catch (error: RpcError) {
      return JobExecutionResult(
        status = ScheduleRunStatus.Failed,
        sessionPath = session.sessionFile.value ?: job.sessionPath,
        error = error.message,
      )
    }

    turn.disposition = disposition
    if (disposition != "handled" && !awaitTurnCompletion(session, runsBefore)) {
      return abortAndFail(session, job, turn, ScheduleRunStatus.Failed, TURN_START_TIMEOUT_ERROR)
    }
    if (disposition == "queued" && !session.state.value.isTerminal() && !turn.startedOn(session)) {
      // The turn ahead ended without draining the queue (aborted, or the queue was cleared): this run
      // never started, so its result must not be read off that turn. Drop the queued prompt with it.
      runCatching { session.removeQueuedFollowUp(outgoingPrompt) }
      return JobExecutionResult(
        status = ScheduleRunStatus.Failed,
        sessionPath = session.sessionFile.value ?: job.sessionPath,
        error = QUEUED_TURN_NEVER_RAN_ERROR,
      )
    }
    return buildFinalResult(session, job, prePromptItemKeys, outgoingPrompt)
  }

  private fun readyStateFailure(
    readyState: AgentProcessState,
    session: ScheduledAgentSession,
    job: ScheduledJob,
  ): JobExecutionResult? = when (readyState) {
    AgentProcessState.Ready -> null

    is AgentProcessState.Failed -> JobExecutionResult(
      status = ScheduleRunStatus.Failed,
      sessionPath = session.sessionFile.value ?: job.sessionPath,
      error = readyState.message,
    )

    is AgentProcessState.Exited -> JobExecutionResult(
      status = ScheduleRunStatus.Failed,
      sessionPath = session.sessionFile.value ?: job.sessionPath,
      error = readyState.stderr.ifBlank { "Agent exited (code=${readyState.code ?: "unknown"})" },
    )

    AgentProcessState.Starting, is AgentProcessState.Installing -> JobExecutionResult(
      status = ScheduleRunStatus.Failed,
      sessionPath = session.sessionFile.value ?: job.sessionPath,
      error = "Agent did not become ready",
    )
  }

  private fun buildFinalResult(
    session: ScheduledAgentSession,
    job: ScheduledJob,
    prePromptItemKeys: Set<String>,
    outgoingPrompt: String,
  ): JobExecutionResult {
    val finalSession = session.sessionFile.value ?: job.sessionPath
    return when (val finalState = session.state.value) {
      is AgentProcessState.Failed -> JobExecutionResult(
        status = ScheduleRunStatus.Failed,
        sessionPath = finalSession,
        error = finalState.message,
      )

      is AgentProcessState.Exited -> JobExecutionResult(
        status = ScheduleRunStatus.Failed,
        sessionPath = finalSession,
        error = finalState.stderr.ifBlank { "Agent exited mid-run (code=${finalState.code ?: "unknown"})" },
      )

      else -> when (
        val outcome = extractTurnOutcome(session.timelineState.value.items, prePromptItemKeys, outgoingPrompt)
      ) {
        is TurnOutcome.Error -> JobExecutionResult(
          status = ScheduleRunStatus.Failed,
          sessionPath = finalSession,
          error = outcome.message,
        )

        is TurnOutcome.Success -> JobExecutionResult(
          status = ScheduleRunStatus.Succeeded,
          sessionPath = finalSession,
          summary = outcome.summary,
        )
      }
    }
  }

  /**
   * Waits for the prompted turn to begin (`busy == true`), settle (`completedRuns > runsBefore`), or reach a terminal
   * process state, ignoring non-turn events (such as pre-turn compaction or queue updates). Returns `false` if the turn
   * never starts within [turnStartGraceMillis].
   */
  private suspend fun awaitTurnCompletion(session: ScheduledAgentSession, runsBefore: Long): Boolean {
    val startFlow = combine(session.busy, session.state, session.timelineState) { busy, state, _ ->
      busy to state
    }
    val started = withTimeoutOrNull(turnStartGraceMillis) {
      startFlow.first { (busy, state) ->
        busy || session.completedRuns > runsBefore || state.isTerminal()
      }
    } ?: return false

    if (session.busy.value && !started.second.isTerminal()) {
      combine(session.busy, session.state) { busy, state -> busy to state }.first { (busy, state) ->
        !busy || state.isTerminal()
      }
    }
    return true
  }

  private suspend fun abortAndFail(
    session: ScheduledAgentSession,
    job: ScheduledJob,
    turn: ScheduledTurn,
    status: ScheduleRunStatus,
    error: String,
  ): JobExecutionResult {
    withContext(NonCancellable) {
      abortSession(session, turn)
    }
    return JobExecutionResult(
      status = status,
      sessionPath = session.sessionFile.value ?: job.sessionPath,
      error = error,
    )
  }

  /**
   * Stops only what this run owns. A prompt still queued behind a user turn is removed from the queue and
   * the user turn (and its background tasks) keeps running; aborting then would kill the user's work, not
   * the schedule's. Abort happens only when the scheduled turn itself is the running one: it started
   * outright, or it left the queue and its prompt item is on the timeline.
   */
  private suspend fun abortSession(session: ScheduledAgentSession, turn: ScheduledTurn) {
    val currentState = session.state.value
    if (currentState is AgentProcessState.Starting || currentState is AgentProcessState.Installing) {
      runCatching { opener.parkIfHidden(session) }
      return
    }
    val prompt = turn.prompt ?: return
    if (turn.disposition == "handled") return
    if (turn.disposition != "started") {
      val removed = runCatching { session.removeQueuedFollowUp(prompt) }.getOrDefault(false)
      if (removed) return
      if (!turn.startedOn(session)) return
    }
    runCatching { session.abort() }
    runCatching { session.stopBackgroundTasks() }
  }

  /** What this run sent and what the engine said, so cleanup can tell its turn from a user's. */
  private class ScheduledTurn {
    var prompt: String? = null
      private set
    var prePromptItemKeys: Set<String> = emptySet()
      private set
    var disposition: String? = null

    fun sent(prompt: String, prePromptItemKeys: Set<String>) {
      this.prompt = prompt
      this.prePromptItemKeys = prePromptItemKeys
    }

    /** True once the scheduled prompt's own item is on the timeline: its turn has started. */
    fun startedOn(session: ScheduledAgentSession): Boolean = session.timelineState.value.items.any { item ->
      item is TimelineItem.User && item.key !in prePromptItemKeys && item.text == prompt
    }
  }

  private fun extractTurnOutcome(
    items: List<TimelineItem>,
    prePromptItemKeys: Set<String>,
    outgoingPrompt: String,
  ): TurnOutcome {
    // Anchor at the scheduled prompt's own timeline item when it has one: everything before it belongs to
    // the turn it queued behind, so that turn's reply or error is never attributed to this run.
    val anchor = items.indexOfLast { item ->
      item is TimelineItem.User && item.key !in prePromptItemKeys && item.text == outgoingPrompt
    }
    if (anchor >= 0) {
      val own = items.subList(anchor + 1, items.size)
      val error = own.filterIsInstance<TimelineItem.Error>().lastOrNull()
      if (error != null) return TurnOutcome.Error(errorText(error.cause).take(MAX_SUMMARY_CHARS))
      val summary = own.filterIsInstance<TimelineItem.AssistantText>()
        .lastOrNull { it.markdown.isNotBlank() }?.markdown?.take(MAX_SUMMARY_CHARS)
      return TurnOutcome.Success(summary)
    }
    var summary: String? = null
    for (item in items.asReversed()) {
      if (item.key in prePromptItemKeys) return TurnOutcome.Success(summary)
      when (item) {
        is TimelineItem.Error -> return TurnOutcome.Error(errorText(item.cause).take(MAX_SUMMARY_CHARS))

        is TimelineItem.AssistantText -> {
          if (summary == null && item.markdown.isNotBlank()) summary = item.markdown.take(MAX_SUMMARY_CHARS)
        }

        is TimelineItem.User -> return TurnOutcome.Success(summary)

        else -> Unit
      }
    }
    return TurnOutcome.Success(summary)
  }

  private fun AgentProcessState.isTerminal(): Boolean =
    this is AgentProcessState.Failed || this is AgentProcessState.Exited

  private sealed interface TurnOutcome {
    data class Success(val summary: String?) : TurnOutcome

    data class Error(val message: String) : TurnOutcome
  }

  companion object {
    const val CONNECT_TIMEOUT_MILLIS = 45_000L
    const val TURN_START_GRACE_MILLIS = 15_000L
    private const val MAX_SUMMARY_CHARS = 500
    private const val TURN_START_TIMEOUT_ERROR = "Timed out waiting for agent turn to start"
    private const val QUEUED_TURN_NEVER_RAN_ERROR =
      "Scheduled prompt queued behind a session turn that ended before it started"
  }
}

private class RegistryAgentOpener(private val registry: AgentRegistry<AgentProcess>) : ScheduledAgentOpener {
  override suspend fun open(cwd: String, sessionPath: String?, options: ProcessLaunchOptions): ScheduledAgentSession =
    withContext(Dispatchers.Main.immediate) {
      ProcessSessionAdapter(registry.open(cwd = cwd, sessionPath = sessionPath, options = options))
    }

  override suspend fun parkIfHidden(session: ScheduledAgentSession) {
    val adapter = session as? ProcessSessionAdapter ?: return
    withContext(Dispatchers.Main.immediate) {
      registry.parkIfHidden(adapter.process)
    }
  }
}

private class ProcessSessionAdapter(val process: AgentProcess) : ScheduledAgentSession {
  override val state: StateFlow<AgentProcessState> get() = process.state
  override val busy: StateFlow<Boolean> get() = process.busy
  override val sessionFile: StateFlow<String?> get() = process.sessionFile
  override val timelineState: StateFlow<TimelineState> get() = process.timeline.state
  override val completedRuns: Long get() = process.timeline.completedRuns

  override suspend fun promptFollowUp(message: String): String = process.promptFollowUp(message)

  override suspend fun removeQueuedFollowUp(message: String): Boolean = process.removeQueuedFollowUp(message)

  override suspend fun abort() = process.abort()

  override suspend fun stopBackgroundTasks() = process.stopBackgroundTasks()

  override fun suppressScheduleProposals(): AutoCloseable = process.suppressScheduleProposals()
}
