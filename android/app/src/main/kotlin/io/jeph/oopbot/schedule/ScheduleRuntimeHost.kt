package io.jeph.oopbot.schedule

import android.app.Application
import android.content.Context
import io.jeph.oopbot.core.platform.KeepAliveHandle
import java.util.Collections
import java.util.WeakHashMap
import kotlinx.coroutines.CoroutineScope

/**
 * Narrow runtime host attached by the root `OopbotApplication` so [ScheduleAlarmReceiver] can dispatch due
 * jobs and resync alarms without importing `(root)`.
 */
internal interface ScheduleRuntimeHost {
  val setupComplete: Boolean
  val scheduleScope: CoroutineScope
  val scheduleKeepAlive: KeepAliveHandle
  val scheduleRepository: ScheduleRepository
  val scheduleRunner: ScheduleRunner

  companion object {
    private val hosts = Collections.synchronizedMap(WeakHashMap<Application, ScheduleRuntimeHost>())

    fun attach(application: Application, host: ScheduleRuntimeHost) {
      hosts[application] = host
    }

    fun of(context: Context): ScheduleRuntimeHost = checkNotNull(hosts[context.applicationContext as Application]) {
      "ScheduleRuntimeHost not attached to ${context.applicationContext}"
    }
  }
}
