package io.jeph.oopbot.schedule

import io.jeph.oopbot.core.platform.KeepAliveHandle
import kotlinx.coroutines.CoroutineScope

/**
 * Narrow runtime host implemented by the root `OopbotApplication` so [ScheduleAlarmReceiver] can dispatch due
 * jobs and resync alarms without importing `(root)`.
 */
internal interface ScheduleRuntimeHost {
  val setupComplete: Boolean
  val scheduleScope: CoroutineScope
  val scheduleKeepAlive: KeepAliveHandle
  val scheduleRepository: ScheduleRepository
  val scheduleRunner: ScheduleRunner
}
