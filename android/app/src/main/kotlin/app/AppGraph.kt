package app.oopbot.app

import android.app.Application
import android.content.Context
import android.content.pm.ApplicationInfo
import android.util.Log
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import app.oopbot.agent.AgentProcess
import app.oopbot.agent.AgentProcessState
import app.oopbot.agent.AgentRegistry
import app.oopbot.agent.AgentService
import app.oopbot.agent.AppVisibility
import app.oopbot.agent.ChatInbox
import app.oopbot.agent.DialogNotifications
import app.oopbot.agent.KeepAlive
import app.oopbot.agent.KeepAliveMode
import app.oopbot.agent.TurnNotifications
import app.oopbot.core.model.FolderDisplay
import app.oopbot.core.model.NewScheduledJob
import app.oopbot.core.model.OopbotHome
import app.oopbot.core.model.SavedLayout
import app.oopbot.core.model.SavedTab
import app.oopbot.core.model.ScheduleProposalApprover
import app.oopbot.core.model.ScheduledJob
import app.oopbot.data.AccountRepository
import app.oopbot.data.BackupReceiptStore
import app.oopbot.data.ConfigBackups
import app.oopbot.data.EngineExtensionUpdate
import app.oopbot.data.ExplorerCache
import app.oopbot.data.ModelDefaults
import app.oopbot.data.NoticeStore
import app.oopbot.data.OopbotDatabase
import app.oopbot.data.OopbotSqlException
import app.oopbot.data.Preferences
import app.oopbot.data.RemoteHosts
import app.oopbot.data.RemotePasswords
import app.oopbot.data.SessionArchive
import app.oopbot.data.SessionRepository
import app.oopbot.host.FileHost
import app.oopbot.host.GitCommit
import app.oopbot.host.GitHost
import app.oopbot.host.HostClient
import app.oopbot.localmodel.LocalModels
import app.oopbot.schedule.AgentProcessJobExecutor
import app.oopbot.schedule.AlarmScheduler
import app.oopbot.schedule.DefaultScheduleProposalHandler
import app.oopbot.schedule.ParsedScheduleProposal
import app.oopbot.schedule.ScheduleRepository
import app.oopbot.schedule.ScheduleRunner
import app.oopbot.workspace.CommitTabRegistry
import app.oopbot.workspace.FileTabRegistry
import app.oopbot.workspace.OpenTabs
import app.oopbot.workspace.Panes
import app.oopbot.workspace.TerminalRegistry
import app.oopbot.workspace.WorkspaceLayout
import java.io.File
import java.time.ZoneId
import java.util.Collections
import java.util.WeakHashMap
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.merge
import kotlinx.coroutines.launch

/** The app's headless long-lived objects, built once by `OopbotApplication`. Reach it with [Context.appGraph]. */
internal class AppGraph(
  private val application: Application,
  onSessionsDeleted: (Collection<String>) -> Unit = {},
  private val folderDisplay: (AppGraph) -> FolderDisplay = { FolderDisplay { cwd -> cwd } },
  scheduleProposalSummaryFormatter: ((ParsedScheduleProposal, Long, ZoneId) -> String)? = null,
) {
  /** Lives as long as the process; main-thread confined. */
  val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

  /** A debuggable build fails loudly on main-thread contract violations; release only logs them. */
  private val debuggable = application.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0
  val keepAlive = KeepAlive(application)
  val hostClient = HostClient(
    application,
    foreground = ProcessLifecycleOwner.get().lifecycle.currentStateFlow.map { it.isAtLeast(Lifecycle.State.STARTED) },
    scope = scope,
    canLaunchInBackground = keepAlive::awaitActiveApplied,
  )
  val database = OopbotDatabase.open(application)
  val preferences = Preferences(application, database)
  val remoteHosts = RemoteHosts(hostClient, preferences, RemotePasswords.of(application), keepAlive, scope)
  val sessionRepository = SessionRepository(
    hostClient = hostClient,
    notices = NoticeStore(db = database, dir = File(application.filesDir, "notices")),
    scope = scope,
    db = database,
    onSessionsDeleted = { deleted ->
      onSessionsDeleted(deleted)
      scope.launch(Dispatchers.IO) {
        try {
          scheduleRepository.clearSessionPaths(deleted)
        } catch (error: OopbotSqlException) {
          Log.w(TAG, "Failed to unbind deleted sessions from schedules", error)
        }
      }
    },
  )
  val sessionArchive = SessionArchive(sessionRepository, preferences, scope)
  private val visibility = AppVisibility(application)

  /** The chats the user sees: those the panes show while OOPBoT is on screen and nothing covers them. */
  val chatsOnScreen = MutableStateFlow<Set<AgentProcess>>(emptySet())
  val chatInbox = ChatInbox(database, strictMainThread = debuggable)
  private val turnNotifications = TurnNotifications(application, visibility, chatInbox, scope) { folderDisplay(this) }
  val alarmScheduler = AlarmScheduler(application)
  val scheduleRepository = ScheduleRepository(
    store = database.schedules,
    alarmScheduler = alarmScheduler,
    preferExactAlarms = preferences.exactScheduleAlarms,
    scope = scope,
  )
  private val scheduleProposalApprover = object : ScheduleProposalApprover {
    override suspend fun createJob(draft: NewScheduledJob): ScheduledJob = scheduleRepository.createJob(draft)

    override suspend fun deleteJob(jobId: String) = scheduleRepository.deleteJob(jobId)

    override suspend fun listJobsForSession(activeSessionPath: String) =
      scheduleRepository.listJobsForSession(activeSessionPath)

    override suspend fun cancelJobForSession(jobId: String, activeSessionPath: String) =
      scheduleRepository.cancelJobForSession(jobId, activeSessionPath)
  }
  private val scheduleProposalHandler = if (scheduleProposalSummaryFormatter != null) {
    DefaultScheduleProposalHandler(
      approver = scheduleProposalApprover,
      summaryFormatter = scheduleProposalSummaryFormatter,
    )
  } else {
    DefaultScheduleProposalHandler(approver = scheduleProposalApprover)
  }
  val registry: AgentRegistry<AgentProcess> =
    AgentRegistry(
      scope,
      maxRunning = preferences.maxRunningChats,
      idleParkMillis = preferences.idleStop.map { it.millis },
      onProcessClosed = turnNotifications::processClosed,
      onWorkEnded = { process ->
        turnNotifications.workEnded(process)
        // The engine saves the run's messages a moment before the session list hears of them.
        process.sessionFile.value?.let { sessionArchive.touch(listOf(it)) }
      },
    ) { cwd, sessionPath, options ->
      AgentProcess(
        hostClient,
        keepAlive,
        cwd,
        sessionPath,
        scope,
        sessionRepository,
        remoteHosts,
        preferences.disabledExtensions,
        preferences.activeEngine,
        launchOptions = options,
        scheduleProposalHandler = scheduleProposalHandler,
        knownWorkspaces = preferences.workspaces,
      )
    }
  val accountRepository = AccountRepository(hostClient, registry, keepAlive)
  val configBackups = ConfigBackups(
    hostClient,
    registry,
    keepAlive,
    accountRepository,
    sessionRepository,
    scope,
    receiptStore = backupReceiptStore(application),
  )
  val piExtensionUpdate = EngineExtensionUpdate(hostClient, registry, keepAlive, sessionRepository, scope)
  val modelDefaults = ModelDefaults(hostClient)
  val panes = Panes(registry, sessionArchive::isArchived)
  val tabs = OpenTabs(panes)
  val terminals = TerminalRegistry(application, hostClient, scope, tabs)
  val fileHost = FileHost(hostClient, scope, remoteHosts::isRemote)
  val files = FileTabRegistry(fileHost, tabs)
  val gitHost = GitHost(hostClient, scope)
  val explorerCache = ExplorerCache(File(application.cacheDir, "explorer_cache"))
  val commits = CommitTabRegistry(gitHost, tabs, preferences.trustedRepositories, scope)
  val layout = WorkspaceLayout(
    tabs = tabs,
    panes = panes,
    registry = registry,
    scope = scope,
    store = object : WorkspaceLayout.Store {
      override suspend fun awaitSessionsLoaded() {
        sessionRepository.loaded.first { it }
      }

      override fun load(): SavedLayout? = preferences.savedLayout()

      override fun save(layout: SavedLayout) = preferences.setSavedLayout(layout)
    },
    restoreTab = { saved ->
      when (saved) {
        is SavedTab.Terminal -> terminals.restoredTab(saved.cwd, saved.number, saved.name)
        is SavedTab.File -> files.tabFor(saved.cwd, saved.path)
        is SavedTab.Commit -> commits.restoredTab(saved.cwd, GitCommit(saved.sha, saved.subject, saved.authorTime))
      }
    },
  )
  val localModels = LocalModels(application, scope, keepAlive, accountRepository, preferences)
  val scheduleRunner = ScheduleRunner(
    repository = scheduleRepository,
    keepAlive = keepAlive,
    executor = AgentProcessJobExecutor(registry, application),
    scope = scope,
    isSessionUsable = ::isScheduledSessionUsable,
  )

  /** The session files of the chats on screen, which the engine can name late. */
  @OptIn(ExperimentalCoroutinesApi::class)
  private val sessionFilesOnScreen = chatsOnScreen.flatMapLatest { chats ->
    if (chats.isEmpty()) flowOf(emptySet()) else combine(chats.map { it.sessionFile }) { it.filterNotNullTo(HashSet()) }
  }

  private var activeHold: AutoCloseable? = null
  private var standbyHold: AutoCloseable? = null
  private var lastStandbyPolicy: Boolean? = null

  init {
    holdWhileWorking()
    restartChatsOnceTermuxWorks()
    feedChatInbox()
    touchChatsOnScreen()
    endLocalModelLeases()
    scope.launch(Dispatchers.IO) { scheduleRepository.ensureInitialized() }
    val dialogNotifications =
      DialogNotifications(application, registry, chatsOnScreen, visibility, chatInbox) { folderDisplay(this) }
    scope.launch { dialogNotifications.watch() }
    ProcessLifecycleOwner.get().lifecycle.addObserver(
      object : DefaultLifecycleObserver {
        override fun onStart(owner: LifecycleOwner) {
          syncStandby("foreground")
          // Before setup, Termux may not be able to run the host yet.
          if (preferences.setupComplete.value) {
            sessionRepository.refresh()
            remoteHosts.refresh()
          }
          // Reconcile alarm precision on foreground return in case SCHEDULE_EXACT_ALARM was revoked without killing
          // the process (Android only broadcasts permission grants, not revocations).
          if (preferences.exactScheduleAlarms.value && scheduleRepository.jobs.value.any { it.enabled }) {
            scope.launch(Dispatchers.IO) { scheduleRepository.resyncAlarm() }
          }
          // Events may have gone missing while OOPBoT was in the background.
          for (process in registry.processes.value.values) scope.launch { process.resync() }
        }
      },
    )
  }

  /**
   * Synchronizes the current power-tier holds and retries any previously refused [KeepAlive] transition.
   * Called on foreground return and from [app.oopbot.agent.StandbyBootReceiver.onReceive] so boot FGS starts
   * execute inside the broadcast receiver exemption window instead of during `Application.onCreate`.
   */
  internal fun syncStandby(reason: String) {
    applyWorkPowerState(currentWorkPowerState(), dispatch = true)
    keepAlive.sync(reason)
  }

  /**
   * Records the Standby hold without issuing a recursive service start when [AgentService] is already restarting
   * itself via a `START_STICKY` null-intent delivery.
   */
  internal fun ensureStandbyHoldForRestart() {
    applyWorkPowerState(currentWorkPowerState(), dispatch = false)
  }

  /** Keeps [chatInbox] following the setting, the archived chats, and the chats on screen. */
  private fun feedChatInbox() {
    scope.launch { preferences.inAppNotifications.collect { chatInbox.setEnabled(it) } }
    scope.launch { preferences.archivedSessions.collect { chatInbox.setArchived(it.keys) } }
    scope.launch { sessionFilesOnScreen.collect(chatInbox::setOnScreen) }
  }

  /** Touches each chat as it comes on screen and as it leaves, so auto archive counts from when the user last saw it. */
  private fun touchChatsOnScreen() {
    scope.launch {
      var previous = emptySet<String>()
      sessionFilesOnScreen.collect { files ->
        sessionArchive.touch(previous + files)
        previous = files
      }
    }
  }

  /**
   * A host that connects after a failure fixed in Termux (a setup step, or a helper that wasn't running) proves the
   * fix, so chats that failed on it start again instead of waiting on Retry.
   */
  private fun restartChatsOnceTermuxWorks() {
    scope.launch {
      var termuxBroken = false
      hostClient.lastFailure.collect { failure ->
        if (failure != null) {
          termuxBroken = termuxBroken || failure.fixedInTermux
          return@collect
        }
        if (!termuxBroken) return@collect
        termuxBroken = false
        for (process in registry.processes.value.values) {
          val state = process.state.value
          if (state is AgentProcessState.Failed && state.failure?.fixedInTermux == true) process.restart()
        }
      }
    }
  }

  /**
   * Splits [KeepAlive] into two power tiers so OOPBoT stays reliable without draining battery:
   * - Active (foreground + partial wake lock) while a chat turn (plus its brief post-turn handoff grace when no
   *   background tasks are running) or a terminal command is running.
   * - Standby (foreground, 0 wake lock) while waiting on background tasks or when Background Standby is enabled.
   * Launched on non-immediate [Dispatchers.Main] so cold starts on boot/restart never invoke `startForegroundService`
   * synchronously inside `Application.onCreate`. Acquires new holds before releasing old ones so transitions between
   * Active and Standby never dip to Off.
   */
  private fun holdWhileWorking() {
    scope.launch(Dispatchers.Main) {
      val standbyAllowed = combine(preferences.backgroundStandby, preferences.setupComplete) { standby, done ->
        standby && done
      }
      combine(
        registry.busy,
        registry.waitingOnBackground,
        registry.holding,
        terminals.busy,
        standbyAllowed,
      ) { chatsBusy, chatsWaitingOnBackground, chatsHolding, terminalsBusy, standby ->
        WorkPowerState(chatsBusy, chatsWaitingOnBackground, chatsHolding, terminalsBusy, standby)
      }.distinctUntilChanged().collect { applyWorkPowerState(it) }
    }
  }

  private fun currentWorkPowerState(): WorkPowerState = WorkPowerState(
    chatsBusy = registry.busy.value,
    chatsWaitingOnBackground = registry.waitingOnBackground.value,
    chatsHolding = registry.holding.value,
    terminalsBusy = terminals.busy.value,
    standby = preferences.backgroundStandby.value && preferences.setupComplete.value,
  )

  private fun applyWorkPowerState(state: WorkPowerState, dispatch: Boolean = true) {
    val needsActive = state.needsActive
    val needsStandby = state.needsStandby
    val previousMode = keepAlive.mode
    if (needsActive && activeHold == null) {
      activeHold = keepAlive.acquire(state.activeReason)
    }
    if (needsStandby && standbyHold == null) {
      standbyHold = keepAlive.acquireStandby(state.standbyReason, dispatch = dispatch)
    }
    if (!needsActive) {
      activeHold?.close()
      activeHold = null
    }
    if (!needsStandby) {
      standbyHold?.close()
      standbyHold = null
    }
    val standbyPolicyChanged = lastStandbyPolicy != null && lastStandbyPolicy != state.standby
    lastStandbyPolicy = state.standby
    if (dispatch && standbyPolicyChanged && keepAlive.mode != KeepAliveMode.Off && keepAlive.mode == previousMode) {
      keepAlive.sync("background standby policy", force = true)
    }
    AgentService.refresh(application)
  }

  private data class WorkPowerState(
    val chatsBusy: Boolean,
    val chatsWaitingOnBackground: Boolean,
    val chatsHolding: Boolean,
    val terminalsBusy: Boolean,
    val standby: Boolean,
  ) {
    val needsActive: Boolean get() = chatsBusy || terminalsBusy || (chatsHolding && !chatsWaitingOnBackground)
    val needsStandby: Boolean get() = standby || (chatsWaitingOnBackground && !chatsBusy)
    val activeReason: String get() = when {
      chatsBusy -> "chats working"
      terminalsBusy -> "terminal command"
      else -> "chat handoff grace"
    }
    val standbyReason: String get() =
      if (chatsWaitingOnBackground) "waiting on background tasks" else "background standby"
  }

  /**
   * A chat keeps the local model reserved between the requests of its agent turn; when the turn ends, the model is
   * free for the next chat at once.
   */
  @OptIn(ExperimentalCoroutinesApi::class)
  private fun endLocalModelLeases() {
    scope.launch {
      registry.processes
        .flatMapLatest { processes ->
          processes.values.map { process -> process.busy.filter { !it }.map { process.sessionId.value } }.merge()
        }
        .collect { session -> session?.let(localModels.runtime::endLease) }
    }
  }

  private fun isScheduledSessionUsable(path: String, jobUpdatedAt: Long): Boolean {
    // A job bound before the system/ migration names the old spelling;
    // the index and registry only ever see the current one.
    val canonical = OopbotHome.canonicalSessionPath(path)
    return evaluateScheduledSessionUsable(
      isArchived = sessionArchive.isArchived(canonical),
      lastSyncedAt = sessionRepository.lastSyncedAt.value,
      jobUpdatedAt = jobUpdatedAt,
      inSessionIndex = sessionRepository.sessions.value.any { it.path == canonical },
      inRegistry = registry.hasSession(canonical),
    )
  }

  companion object {
    private const val TAG = "OOPBoT"
    private val graphs = Collections.synchronizedMap(WeakHashMap<Application, AppGraph>())

    fun attach(application: Application, graph: AppGraph) {
      graphs[application] = graph
    }

    fun of(context: Context): AppGraph = checkNotNull(graphs[context.applicationContext as Application]) {
      "AppGraph not attached to ${context.applicationContext}"
    }
  }
}

/**
 * Decides whether a scheduled job's bound `sessionPath` should be reused:
 * - Always `false` if archived (local Android state is authoritative even before a host sync).
 * - `true` if no live host listing has succeeded yet (`lastSyncedAt == null`, e.g. cold boot or failed initial sync),
 *   if the job was created/updated after the latest successful sync began (`jobUpdatedAt > lastSyncedAt`), or if the
 *   session is present in the synced listing or tracked by `AgentRegistry` (open or parked).
 */
internal fun evaluateScheduledSessionUsable(
  isArchived: Boolean,
  lastSyncedAt: Long?,
  jobUpdatedAt: Long,
  inSessionIndex: Boolean,
  inRegistry: Boolean,
): Boolean = when {
  isArchived -> false
  lastSyncedAt == null -> true
  jobUpdatedAt > lastSyncedAt -> true
  else -> inSessionIndex || inRegistry
}

/**
 * The durable backup receipt store (D2) over the same `oopbot` preferences file [Preferences] uses; its file-name
 * constant is private, so the name is repeated here and pinned by test. A future rename of the Preferences file
 * would leave receipts in the old `oopbot` file, still working on their own, not lost.
 */
internal fun backupReceiptStore(context: Context): BackupReceiptStore =
  BackupReceiptStore(context.getSharedPreferences("oopbot", Context.MODE_PRIVATE))

internal val Context.appGraph: AppGraph get() = AppGraph.of(this)
