package app.oopbot.ui.settings

import app.oopbot.host.BackupCredentialsBoundState
import org.junit.Assert.assertEquals
import org.junit.Test

/** D1 bound caption: five named states, wire unreadable distinct from degraded foreign values. */
class BackupsBoundCaptionTest {
  @Test
  fun `each bound state captions distinctly`() {
    assertEquals(
      BackupBoundCaption.KNOWN,
      BackupBoundCaption.of(BackupCredentialsBoundState.KNOWN, degraded = false),
    )
    assertEquals(
      BackupBoundCaption.UNKNOWN_LEGACY,
      BackupBoundCaption.of(BackupCredentialsBoundState.UNKNOWN_LEGACY, degraded = false),
    )
    assertEquals(
      BackupBoundCaption.ABSENT_LEGACY,
      BackupBoundCaption.of(BackupCredentialsBoundState.ABSENT_LEGACY, degraded = false),
    )
    assertEquals(
      BackupBoundCaption.UNREADABLE,
      BackupBoundCaption.of(BackupCredentialsBoundState.UNREADABLE, degraded = false),
    )
    assertEquals(
      BackupBoundCaption.UNREADABLE_DEGRADED,
      BackupBoundCaption.of(BackupCredentialsBoundState.UNREADABLE, degraded = true),
    )
    assertEquals(5, BackupBoundCaption.entries.toSet().size)
  }

  @Test
  fun `degraded never captions as known or legacy`() {
    for (state in BackupCredentialsBoundState.entries) {
      assertEquals(
        "state=$state",
        BackupBoundCaption.UNREADABLE_DEGRADED,
        BackupBoundCaption.of(state, degraded = true),
      )
    }
  }
}
