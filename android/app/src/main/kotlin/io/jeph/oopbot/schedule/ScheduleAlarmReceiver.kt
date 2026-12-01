package io.jeph.oopbot.schedule

import android.annotation.SuppressLint
import android.app.AlarmManager
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import io.jeph.oopbot.appGraph
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch

/**
 * Receives wake alarms from [AlarmScheduler] and system clock/boot/permission broadcasts to re-arm schedules.
 *
 * Disabled by default in `AndroidManifest.xml` and dynamically enabled via [follow] only when at least one enabled
 * schedule exists, so reboot/time/permission broadcasts never cold-start OOPBoT for users without active schedules.
 */
class ScheduleAlarmReceiver : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent?) {
    val action = intent?.action ?: return
    if (action !in HANDLED_ACTIONS) return
    val graph = context.applicationContext.appGraph
    when (action) {
      ACTION_RUN_DUE -> {
        if (!graph.preferences.setupComplete.value) return
        // Acquire Active FGS synchronously inside AlarmManager's broadcast exemption window before goAsync() so
        // PendingResult can never leak if acquire() throws; hold goAsync strictly across claimDueJobs + alarm re-arm.
        val hold = graph.keepAlive.acquire("scheduled job")
        val pendingResult = goAsync()
        graph.scheduleRunner.dispatchDueJobs(
          initialHold = hold,
          onDispatched = { pendingResult?.finish() },
        )
      }

      Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED -> {
        val pendingResult = goAsync()
        graph.scope.launch(Dispatchers.IO) {
          try {
            graph.scheduleRepository.resyncAfterBoot()
          } finally {
            pendingResult?.finish()
          }
        }
      }

      ACTION_EXACT_ALARM_STATE_CHANGED -> {
        val pendingResult = goAsync()
        graph.scope.launch(Dispatchers.IO) {
          try {
            graph.scheduleRepository.resyncAlarm()
          } finally {
            pendingResult?.finish()
          }
        }
      }

      Intent.ACTION_TIME_CHANGED, Intent.ACTION_TIMEZONE_CHANGED -> {
        val timezoneChanged = action == Intent.ACTION_TIMEZONE_CHANGED
        val pendingResult = goAsync()
        graph.scope.launch(Dispatchers.IO) {
          try {
            graph.scheduleRepository.recomputeForClockChange(timezoneChanged = timezoneChanged)
          } finally {
            pendingResult?.finish()
          }
        }
      }
    }
  }

  companion object {
    const val ACTION_RUN_DUE = "io.jeph.oopbot.action.RUN_DUE_SCHEDULES"

    @SuppressLint("InlinedApi")
    private const val ACTION_EXACT_ALARM_STATE_CHANGED =
      AlarmManager.ACTION_SCHEDULE_EXACT_ALARM_PERMISSION_STATE_CHANGED

    private val HANDLED_ACTIONS = setOf(
      ACTION_RUN_DUE,
      Intent.ACTION_BOOT_COMPLETED,
      Intent.ACTION_MY_PACKAGE_REPLACED,
      ACTION_EXACT_ALARM_STATE_CHANGED,
      Intent.ACTION_TIME_CHANGED,
      Intent.ACTION_TIMEZONE_CHANGED,
    )

    /** Follows [enabled] until cancelled. PackageManager calls block, so call off the main thread. */
    suspend fun follow(context: Context, enabled: Flow<Boolean>) {
      enabled.distinctUntilChanged().collect { syncEnabled(context, it) }
    }

    internal fun syncEnabled(context: Context, enabled: Boolean) {
      val component = ComponentName(context, ScheduleAlarmReceiver::class.java)
      val wanted = if (enabled) {
        PackageManager.COMPONENT_ENABLED_STATE_ENABLED
      } else {
        PackageManager.COMPONENT_ENABLED_STATE_DEFAULT
      }
      val pm = context.packageManager
      if (pm.getComponentEnabledSetting(component) == wanted) return
      pm.setComponentEnabledSetting(component, wanted, PackageManager.DONT_KILL_APP)
    }
  }
}
