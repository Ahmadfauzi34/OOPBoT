package app.oopbot.ui.chat

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test

/** The stale-sheet decision matrix: only Tool, Widget and Changes dismiss when their target is gone. */
class ChatSheetTest {
  @Test
  fun targetBackedSheetsDismissOnlyWhenTheirTargetIsGone() {
    val sheets = listOf(ChatSheet.Tool("k"), ChatSheet.Widget("k"), ChatSheet.Changes)
    for (sheet in sheets) {
      assertEquals("$sheet present", false, sheetTargetGone(sheet, targetPresent = true))
      assertEquals("$sheet gone", true, sheetTargetGone(sheet, targetPresent = false))
    }
  }

  @Test
  fun dataCarryingSheetsAndDialogsNeverDismissForAMissingTarget() {
    val sheets = listOf(
      ChatSheet.Model(),
      ChatSheet.Rename,
      ChatSheet.ConfirmReload,
      ChatSheet.ConfirmArchive,
      ChatSheet.SessionInfo(JSONObject()),
      ChatSheet.Subagents,
      ChatSheet.Fork(emptyList()),
      null,
    )
    for (sheet in sheets) {
      assertEquals("$sheet present", false, sheetTargetGone(sheet, targetPresent = true))
      assertEquals("$sheet gone", false, sheetTargetGone(sheet, targetPresent = false))
    }
  }

  // E1, decided behaviour: a Widget sheet open across an engine restart dismisses when the widget is
  // cleared and does not reopen when it returns — recovery is one tap on the widget tab.
  @Test
  fun widgetSheetDismissesWhenRestartClearsTheWidget() {
    assertEquals(true, sheetTargetGone(ChatSheet.Widget("k"), targetPresent = false))
  }
}
