package io.jeph.oopbot

import android.app.Application
import io.jeph.oopbot.agent.StandbyBootReceiver
import io.jeph.oopbot.core.platform.AppStrings
import io.jeph.oopbot.schedule.ScheduleAlarmReceiver
import io.jeph.oopbot.ui.theme.LauncherIcon
import io.jeph.oopbot.ui.theme.OopbotFonts
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.launch

class OopbotApplication : Application() {
  internal lateinit var graph: AppGraph
    private set

  override fun onCreate() {
    super.onCreate()
    // The :inference process only hosts a local model and builds none of the app.
    if (getProcessName() != packageName) return
    AppStrings.init(this)
    graph = AppGraph(this)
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
