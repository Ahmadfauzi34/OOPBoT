package app.oopbot.ui.files

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class EntryMenuMotionTest {
  @Test
  fun closedMenuIsSmallTransparentAndRaised() {
    val motion = entryMenuMotion(0f)
    assertEquals(0.82f, motion.scale, 0.001f)
    assertEquals(0f, motion.alpha, 0.001f)
    assertEquals(-12f, motion.risePx, 0.001f)
  }

  @Test
  fun settledMenuIsFullSizeOpaqueAndInPlace() {
    val motion = entryMenuMotion(1f)
    assertEquals(1f, motion.scale, 0.001f)
    assertEquals(1f, motion.alpha, 0.001f)
    assertEquals(0f, motion.risePx, 0.001f)
  }

  @Test
  fun springOvershootGrowsPastFullSizeWithoutOverfading() {
    val motion = entryMenuMotion(1.1f)
    assertTrue(motion.scale > 1f)
    assertEquals(1f, motion.alpha, 0.001f)
    assertEquals(0f, motion.risePx, 0.001f)
  }
}
