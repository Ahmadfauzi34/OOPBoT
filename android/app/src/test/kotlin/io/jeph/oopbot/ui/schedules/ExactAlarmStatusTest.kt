package io.jeph.oopbot.ui.schedules

import android.os.Build
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ExactAlarmStatusTest {
  @Test
  fun evaluatesOffActiveAndNeedsPermissionOnApi31Plus() {
    val off = ExactAlarmStatus.evaluate(
      preferExact = false,
      canScheduleExact = false,
      sdkInt = Build.VERSION_CODES.S,
    )
    assertEquals(ExactAlarmMode.Off, off.mode)
    assertFalse(off.needsSystemSettings)
    assertFalse(off.permissionGranted)

    val needsPerm = ExactAlarmStatus.evaluate(
      preferExact = true,
      canScheduleExact = false,
      sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
    )
    assertEquals(ExactAlarmMode.NeedsPermission, needsPerm.mode)
    assertTrue(needsPerm.needsSystemSettings)
    assertFalse(needsPerm.permissionGranted)

    val active = ExactAlarmStatus.evaluate(
      preferExact = true,
      canScheduleExact = true,
      sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
    )
    assertEquals(ExactAlarmMode.Active, active.mode)
    assertFalse(active.needsSystemSettings)
    assertTrue(active.permissionGranted)
  }

  @Test
  fun preApi31NeverRequiresSystemPermissionSettings() {
    val activeLegacy = ExactAlarmStatus.evaluate(
      preferExact = true,
      canScheduleExact = false,
      sdkInt = Build.VERSION_CODES.Q,
    )
    assertEquals(ExactAlarmMode.Active, activeLegacy.mode)
    assertTrue(activeLegacy.permissionGranted)
    assertFalse(activeLegacy.needsSystemSettings)

    val offLegacy = ExactAlarmStatus.evaluate(
      preferExact = false,
      canScheduleExact = false,
      sdkInt = Build.VERSION_CODES.R,
    )
    assertEquals(ExactAlarmMode.Off, offLegacy.mode)
    assertTrue(offLegacy.permissionGranted)
    assertFalse(offLegacy.needsSystemSettings)
  }
}
