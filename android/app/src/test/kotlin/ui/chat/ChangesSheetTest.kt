package app.oopbot.ui.chat

import android.app.Application
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import app.oopbot.core.model.AppTheme
import app.oopbot.ui.theme.OopbotTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/**
 * E3 layer-2 spike: the leaf Changes sheet under Robolectric. One expand/collapse case is the harness
 * falsifier — it proves resources, the modal sheet and AnimatedVisibility all run in a JVM test; the
 * assertions are on callbacks and text nodes, never on the sheet having vanished or on animation frames.
 * Boundary: the file's extension is one no grammar knows, so diff highlighting stays plain — the native
 * tree-sitter path is outside what a JVM test can load, and this harness does not cover it.
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
// Plain Application: the real one starts background work (ModelStore -> OpenClProbe native load) a JVM test cannot host.
@Config(application = Application::class)
class ChangesSheetTest {
  @get:Rule
  val compose = createComposeRule()

  @Test
  fun chevronExpandsTheDiffInPlaceAndCollapsesItAgain() {
    // An extension no grammar knows: highlighting stays plain instead of loading the native tree-sitter.
    val file = EditedFile(
      key = "k1",
      path = "src/notes.zzz",
      figure = null,
      diff = listOf("old line" to "new line"),
    )
    var opened = 0
    compose.setContent {
      OopbotTheme(AppTheme.Stone) {
        ChangesSheet(files = listOf(file), onOpenTool = { opened++ }, onDismiss = {})
      }
    }

    compose.onNodeWithText("src/notes.zzz").assertIsDisplayed()
    compose.onNodeWithText("new line", substring = true).assertDoesNotExist()

    // L2: collapsed state is announced, and the clickable node is at least 48dp tall.
    val chevron = compose.onNodeWithContentDescription("Show diff").fetchSemanticsNode()
    assertEquals("Collapsed", chevron.config[SemanticsProperties.StateDescription])
    val density = compose.density
    assertTrue(with(density) { chevron.boundsInRoot.height.toDp() } >= 48.dp)

    compose.onNodeWithContentDescription("Show diff").performClick()
    val expandedChevron = compose.onNodeWithContentDescription("Hide diff").fetchSemanticsNode()
    assertEquals("Expanded", expandedChevron.config[SemanticsProperties.StateDescription])
    // Diff lines render with a "+ "/"- " marker, so text matching is by substring. Exists, not displayed: the expanded diff can sit below the sheet's visible fold in the test window,
    // and AnimatedVisibility composes it over frames, so wait for the nodes rather than sampling once.
    compose.waitUntil(timeoutMillis = 5_000) {
      compose.onAllNodesWithText("new line", substring = true).fetchSemanticsNodes().isNotEmpty()
    }
    compose.onNodeWithText("old line", substring = true).assertExists()

    compose.onNodeWithContentDescription("Hide diff").performClick()
    compose.waitForIdle()
    compose.onNodeWithText("new line", substring = true).assertDoesNotExist()

    // Tapping the file name toggles the diff too; long-press opens the tool call.
    compose.onNodeWithText("src/notes.zzz").performClick()
    compose.waitUntil(timeoutMillis = 5_000) {
      compose.onAllNodesWithText("new line", substring = true).fetchSemanticsNodes().isNotEmpty()
    }
    assertEquals(0, opened)
    compose.onNodeWithText("src/notes.zzz").performTouchInput { longClick(durationMillis = 1_000) }
    compose.waitForIdle()
    assertEquals(1, opened)
  }
}
