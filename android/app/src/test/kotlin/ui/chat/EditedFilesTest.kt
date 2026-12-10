package app.oopbot.ui.chat

import app.oopbot.agent.StepFigure
import app.oopbot.agent.TimelineItem
import app.oopbot.agent.ToolStatus
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test

/** The Changes tab's file list, from the chat's finished edit and write calls. */
class EditedFilesTest {
  @Test
  fun finishedEditsAndWritesListTheirPathsNewestFirst() {
    val items = listOf(
      tool("edit", "a.kt", lines = StepFigure.Lines(2, 1)),
      tool("write", "b.kt", lines = StepFigure.Lines(5, 0)),
      tool("edit", "a.kt", lines = StepFigure.Lines(1, 0)),
    )
    val files = editedFiles(items)
    assertEquals(listOf("a.kt", "b.kt"), files.map { it.path })
    assertEquals("m2", files[0].key)
    assertEquals(StepFigure.Lines(1, 0), files[0].figure)
  }

  @Test
  fun failedPendingAndRunningEditsChangeNothing() {
    val items = listOf(
      tool("edit", "a.kt", isError = true),
      tool("write", "b.kt", status = ToolStatus.Running),
      tool("edit", "c.kt", status = ToolStatus.Pending),
    )
    assertEquals(emptyList<EditedFile>(), editedFiles(items))
  }

  @Test
  fun otherToolsAndMissingPathsLeaveNoRow() {
    val items = listOf(
      tool("read", "a.kt"),
      tool("bash", ""),
      tool("edit", "", lines = StepFigure.Lines(1, 0)),
    )
    assertEquals(emptyList<EditedFile>(), editedFiles(items))
  }

  @Test
  fun aFailedEditDoesNotHideTheEarlierGoodOne() {
    val items = listOf(
      tool("edit", "a.kt", lines = StepFigure.Lines(1, 0)),
      tool("edit", "a.kt", isError = true),
    )
    val files = editedFiles(items)
    assertEquals(listOf("a.kt"), files.map { it.path })
    assertEquals("m0", files[0].key)
  }

  private fun tool(
    name: String,
    path: String,
    lines: StepFigure? = null,
    isError: Boolean = false,
    status: ToolStatus = ToolStatus.Done,
  ): TimelineItem.ToolCall {
    val index = counter++
    val args = if (path.isEmpty()) JSONObject() else JSONObject().put("path", path)
    return TimelineItem.ToolCall(
      key = "m$index",
      id = "c$index",
      toolName = name,
      args = args,
      output = null,
      isError = isError,
      status = status,
      figure = lines,
    )
  }

  private var counter = 0
}
