package io.jeph.oopbot.ui.schedules

import android.os.Build
import androidx.compose.runtime.Immutable

internal enum class ExactAlarmMode {
  Off,
  Active,
  NeedsPermission,
}

/** Immutable UI state describing opt-in exact-alarm status across preference, OS grant, and Android API level. */
@Immutable
internal data class ExactAlarmStatus(
  val preferExact: Boolean,
  val permissionGranted: Boolean,
  val needsSystemSettings: Boolean,
) {
  val mode: ExactAlarmMode
    get() = when {
      !preferExact -> ExactAlarmMode.Off
      permissionGranted -> ExactAlarmMode.Active
      else -> ExactAlarmMode.NeedsPermission
    }

  companion object {
    fun evaluate(
      preferExact: Boolean,
      canScheduleExact: Boolean,
      sdkInt: Int = Build.VERSION.SDK_INT,
    ): ExactAlarmStatus {
      val requiresGrant = sdkInt >= Build.VERSION_CODES.S
      val granted = !requiresGrant || canScheduleExact
      return ExactAlarmStatus(
        preferExact = preferExact,
        permissionGranted = granted,
        needsSystemSettings = requiresGrant && preferExact && !granted,
      )
    }
  }
}

@Immutable
internal data class ExactTimingControls(
  val status: ExactAlarmStatus,
  val onToggle: (Boolean) -> Unit,
  val onOpenSettings: () -> Unit,
)
