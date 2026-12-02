package io.jeph.oopbot

import android.app.Application
import io.jeph.oopbot.agent.AgentRuntimeHost
import io.jeph.oopbot.agent.KeepAlive
import io.jeph.oopbot.agent.StandbyBootReceiver
import io.jeph.oopbot.app.AppGraph
import io.jeph.oopbot.app.AppGraphOwner
import io.jeph.oopbot.core.platform.AppStrings
import io.jeph.oopbot.core.platform.KeepAliveHandle
import io.jeph.oopbot.host.TermuxWakeHost
import io.jeph.oopbot.schedule.ScheduleAlarmReceiver
import io.jeph.oopbot.schedule.ScheduleRepository
import io.jeph.oopbot.schedule.ScheduleRunner
import io.jeph.oopbot.schedule.ScheduleRuntimeHost
import io.jeph.oopbot.ui.UiGraph
import io.jeph.oopbot.ui.UiGraphOwner
import io.jeph.oopbot.ui.schedules.ScheduleFormat
import io.jeph.oopbot.ui.sidebar.folderNames
import io.jeph.oopbot.ui.theme.LauncherIcon
import io.jeph.oopbot.ui.theme.OopbotFonts
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.launch

class OopbotApplication :
  Application(),
  AppGraphOwner,
  UiGraphOwner,
  AgentRuntimeHost,
  TermuxWakeHost,
  ScheduleRuntimeHost {
  override lateinit var graph: AppGraph
    private set

  override lateinit var uiGraph: UiGraph
    private set

  override val keepAlive: KeepAlive get() = graph.keepAlive

  override val standbyAllowed: Boolean
    get() = graph.preferences.setupComplete.value && graph.preferences.backgroundStandby.value

  override val chatsBusy: Boolean get() = graph.registry.busy.value

  override val chatsWaitingOnBackground: Boolean get() = graph.registry.waitingOnBackground.value

  override val chatsHolding: Boolean get() = graph.registry.holding.value

  override val terminalsBusy: Boolean get() = graph.terminals.busy.value

  override fun abortAllChats() = graph.registry.abortAll()

  override fun syncStandby(reason: String) = graph.syncStandby(reason)

  override fun ensureStandbyHoldForRestart() = graph.ensureStandbyHoldForRestart()

  override val wakeKeepAlive: KeepAliveHandle get() = graph.keepAlive

  override val setupComplete: Boolean get() = graph.preferences.setupComplete.value

  override val scheduleScope: CoroutineScope get() = graph.scope

  override val scheduleKeepAlive: KeepAliveHandle get() = graph.keepAlive

  override val scheduleRepository: ScheduleRepository get() = graph.scheduleRepository

  override val scheduleRunner: ScheduleRunner get() = graph.scheduleRunner

  override fun onCreate() {
    super.onCreate()
    // The :inference process only hosts a local model and builds none of the app.
    if (getProcessName() != packageName) return
    AppStrings.init(this)
    graph = AppGraph(
      application = this,
      onSessionsDeleted = { deleted ->
        if (::uiGraph.isInitialized) uiGraph.chatViews.forget(deleted)
      },
      folderDisplay = { it.folderNames() },
      scheduleProposalSummaryFormatter = { proposal, nowMillis, zone ->
        ScheduleFormat.formatProposalSummary(proposal, resources, nowMillis, zone)
      },
    )
    uiGraph = UiGraph(graph)
    // Started with the process rather than the activity, so the fonts are usually loaded by the first frame.
    graph.scope.launch(Dispatchers.Default) { OopbotFonts.preload(this@OopbotApplication) }
    graph.scope.launch(Dispatchers.IO) { LauncherIcon.follow(this@OopbotApplication, graph.preferences.theme) }
    graph.scope.launch(Dispatchers.IO) {
      StandbyBootReceiver.follow(
        this@OopbotApplication,
        combine(graph.preferences.backgroundStandby, graph.preferences.setupComplete) { standby, done ->
          standby && done
        },
      )
    }
    graph.scope.launch(Dispatchers.IO) {
      ScheduleAlarmReceiver.follow(this@OopbotApplication, graph.scheduleRepository.hasEnabledJobs)
    }
  }
}
