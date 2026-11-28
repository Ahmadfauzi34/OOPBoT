package io.jeph.oopbot.ui

import org.junit.Assert.assertEquals
import org.junit.Test

class AppNavigatorTest {
  @Test
  fun anArchivedSubagentSurvivesBeingSavedWhateverItsPathHolds() {
    val stack = listOf(
      Destination.Main,
      Destination.Archive,
      Destination.ArchivedChat("/s/a b:c.jsonl"),
      Destination.ArchivedSubagent("/s/a b:c.jsonl", "call_1|fc_2"),
    )

    val restored = AppNavigator.Saver.restore(stack.map(AppNavigator::key))

    assertEquals(stack, restored?.stack?.value)
  }

  @Test
  fun scheduleDestinationsSurviveSaverRoundTrip() {
    val stack = listOf(
      Destination.Main,
      Destination.Settings,
      Destination.Schedules,
      Destination.ScheduleEditor(null),
      Destination.ScheduleEditor("job-123"),
      Destination.ScheduleRuns("job-123"),
    )

    val restored = AppNavigator.Saver.restore(stack.map(AppNavigator::key))

    assertEquals(stack, restored?.stack?.value)
  }
}
