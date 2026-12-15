package app.oopbot.ui.chat

import app.oopbot.agent.ChatTimeline
import app.oopbot.agent.StepFigure
import app.oopbot.agent.TimelineItem
import app.oopbot.agent.ToolStatus
import org.json.JSONArray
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
      tool("write", "b.kt", status = ToolStatus.Running, hadResult = false),
      tool("edit", "c.kt", status = ToolStatus.Pending, hadResult = false),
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
  fun settledCallWithoutResultIsNotAnEdit() {
    // settle() turns an unfinished call Done without a result; it must not look edited.
    val items = listOf(tool("edit", "a.kt", output = null, hadResult = false))
    assertEquals(emptyList<EditedFile>(), editedFiles(items))
  }

  @Test
  fun seededCallWithoutToolResultIsNotAnEdit() {
    // A call reseeded from history with no toolResult entry has the same shape — Done, no result, hadResult false —
    // and the same answer: the file was not shown as edited.
    val items = listOf(tool("edit", "a.kt", output = null, hadResult = false))
    assertEquals(emptyList<EditedFile>(), editedFiles(items))
  }

  @Test
  fun partialUpdateThenSettledIsNotAnEdit() {
    // A partial update writes output while the call still runs; when the engine then dies, settle() makes it Done
    // without a result. Output arrived, a result did not — the file must not look edited.
    val items = listOf(tool("edit", "a.kt", output = "menunggu izin", hadResult = false))
    assertEquals(emptyList<EditedFile>(), editedFiles(items))
  }

  @Test
  fun seededHistoryWithToolResultListsTheEdit() {
    // The seed half of hadResult, driven through the real seed(): a toolCall reseeded with its toolResult went
    // through finished, so the file lists.
    val timeline = ChatTimeline { 1_000L }
    timeline.seed(
      JSONArray(
        """[{"role":"user","content":"go","timestamp":5},
          {"role":"assistant","stopReason":"toolUse","timestamp":6,"durationMs":3,
            "content":[{"type":"toolCall","id":"c1","name":"edit","arguments":{"path":"a.kt"}}]},
          {"role":"toolResult","toolCallId":"c1","toolName":"edit","isError":false,
            "content":[{"type":"text","text":"ok"}],"timestamp":7}]""",
      ),
    )
    assertEquals(listOf("a.kt"), editedFiles(timeline.state.value.items).map { it.path })
  }

  @Test
  fun seededHistoryWithoutToolResultListsNothing() {
    // And without the toolResult the same history lists nothing: the seeded call never finished.
    val timeline = ChatTimeline { 1_000L }
    timeline.seed(
      JSONArray(
        """[{"role":"user","content":"go","timestamp":5},
          {"role":"assistant","stopReason":"toolUse","timestamp":6,"durationMs":3,
            "content":[{"type":"toolCall","id":"c1","name":"edit","arguments":{"path":"a.kt"}}]}]""",
      ),
    )
    assertEquals(emptyList<EditedFile>(), editedFiles(timeline.state.value.items))
  }

  @Test
  fun partialUpdateThenEngineExitLeavesNoRow() {
    // The R-M1 falsifier, driven through the live events: an edit waits for permission, gets a partial update, then
    // the engine dies before the permission comes. settle() makes it Done, but hadResult stays false.
    val timeline = ChatTimeline { 1_000L }
    timeline.apply(JSONObject("""{"type":"agent_start"}"""))
    timeline.apply(
      JSONObject(
        """{"type":"tool_execution_start","toolCallId":"c1","toolName":"edit","args":{"path":"a.kt"}}""",
      ),
    )
    timeline.apply(
      JSONObject(
        """{"type":"tool_execution_update","toolCallId":"c1","toolName":"edit",
          "partialResult":{"content":[{"type":"text","text":"menunggu izin"}]}}""",
      ),
    )
    timeline.showExit(1, "crash")
    assertEquals(emptyList<EditedFile>(), editedFiles(timeline.state.value.items))
  }

  @Test
  fun finishedEditWithEmptyOutputIsListed() {
    // The guard is "a result arrived" (hadResult), not "a non-empty result": an empty output still counts.
    val files = editedFiles(listOf(tool("edit", "a.kt", output = "")))
    assertEquals(listOf("a.kt"), files.map { it.path })
  }

  @Test
  fun bashWriteWithPathLeavesNoRow() {
    // bash can write a file, but it is out of scope for this list even when its args carry a path.
    val items = listOf(tool("bash", "a.kt"))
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

  @Test
  fun messageEndRebuildKeepsFinishedEditListed() {
    // The D1 pin: a finished edit is rebuilt by message_end for the same assistant message, and replaceMessage
    // must carry its hadResult across, or the file drops from the list. The last step's order is synthetic: the
    // engine emits message_end before tool_execution_end. This pins the merge contract, not a live sequence.
    val timeline = ChatTimeline { 1_000L }
    timeline.apply(JSONObject("""{"type":"agent_start"}"""))
    timeline.apply(
      JSONObject("""{"type":"message_start","message":{"role":"assistant","timestamp":5}}"""),
    )
    timeline.apply(
      JSONObject(
        """{"type":"message_update","assistantMessageEvent":
          {"type":"toolcall_start","contentIndex":0,"id":"c1","toolName":"edit"}}""",
      ),
    )
    timeline.apply(
      JSONObject(
        """{"type":"message_update","assistantMessageEvent":
          {"type":"toolcall_end","contentIndex":0,
           "toolCall":{"id":"c1","name":"edit","arguments":{"path":"a.kt"}}}}""",
      ),
    )
    timeline.apply(
      JSONObject(
        """{"type":"tool_execution_start","toolCallId":"c1","toolName":"edit","args":{"path":"a.kt"}}""",
      ),
    )
    timeline.apply(
      JSONObject(
        """{"type":"tool_execution_end","toolCallId":"c1","toolName":"edit","isError":false,
          "result":{"content":[{"type":"text","text":"ok"}]}}""",
      ),
    )
    timeline.apply(
      JSONObject(
        """{"type":"message_end","message":{"role":"assistant","timestamp":6,
          "content":[{"type":"toolCall","id":"c1","name":"edit","arguments":{"path":"a.kt"}}]}}""",
      ),
    )
    assertEquals(listOf("a.kt"), editedFiles(timeline.state.value.items).map { it.path })
  }

  @Test
  fun sameFileSpelledDifferentlyListsTwoRows() {
    // Known limit (L3): dedup compares the raw path string, so the same file spelled two ways lists twice.
    val items = listOf(tool("edit", "a.kt"), tool("edit", "./a.kt"))
    assertEquals(listOf("./a.kt", "a.kt"), editedFiles(items).map { it.path })
  }

  @Test
  fun compactClearsTheList() {
    // A compaction replaces the history: reseeding with what came back clears the list, by design (L4).
    val timeline = ChatTimeline { 1_000L }
    timeline.seed(
      JSONArray(
        """[{"role":"user","content":"go","timestamp":5},
          {"role":"assistant","stopReason":"toolUse","timestamp":6,"durationMs":3,
            "content":[{"type":"toolCall","id":"c1","name":"edit","arguments":{"path":"a.kt"}}]},
          {"role":"toolResult","toolCallId":"c1","toolName":"edit","isError":false,
            "content":[{"type":"text","text":"ok"}],"timestamp":7}]""",
      ),
    )
    assertEquals(listOf("a.kt"), editedFiles(timeline.state.value.items).map { it.path })
    timeline.seed(JSONArray("""[{"role":"user","content":"lanjut","timestamp":9}]"""))
    assertEquals(emptyList<EditedFile>(), editedFiles(timeline.state.value.items))
  }

  @Test
  fun diffPairsComeFromTheEditAndWriteArguments() {
    val edit = tool("edit", "a.kt").copy(
      args = JSONObject().put("path", "a.kt")
        .put("edits", JSONArray().put(JSONObject().put("oldText", "lama").put("newText", "baru"))),
    )
    val write = tool("write", "b.kt").copy(
      args = JSONObject().put("path", "b.kt").put("content", "isi\nfile"),
    )
    val files = editedFiles(listOf(edit, write))
    assertEquals(listOf("lama" to "baru"), files.single { it.path == "a.kt" }.diff)
    assertEquals(listOf(null to "isi\nfile"), files.single { it.path == "b.kt" }.diff)
  }

  @Test
  fun capDiffCutsAcrossPairsAndCountsWhatItHid() {
    val diff = listOf("a\nb" to "c", null to "d\ne\nf")
    val (shown, hidden) = capDiff(diff, maxLines = 4)
    assertEquals(listOf("a\nb" to "c", null to "d"), shown)
    assertEquals(2, hidden)
    val (all, none) = capDiff(diff, maxLines = 300)
    assertEquals(diff, all)
    assertEquals(0, none)
  }

  @Test
  fun capDiffCountsTrailingBlankLinesButNotTheFinalTerminator() {
    // One trailing newline ends the last line; the ones before it are blank lines and stay.
    val (shown, hidden) = capDiff(listOf(null to "a\n\n\n"), maxLines = 300)
    assertEquals(listOf(null to "a\n\n"), shown)
    assertEquals(0, hidden)
    val (crlf, crlfHidden) = capDiff(listOf(null to "a\r\nb\r\n"), maxLines = 300)
    assertEquals(listOf(null to "a\nb"), crlf)
    assertEquals(0, crlfHidden)
    // The blank lines are real lines against the cap, and hiding them is counted.
    val (capped, cappedHidden) = capDiff(listOf(null to "a\n\n\n"), maxLines = 2)
    assertEquals(listOf(null to "a\n"), capped)
    assertEquals(1, cappedHidden)
  }

  @Test
  fun aSingleBlankLineIsASideThatShows() {
    // Content of exactly one blank line: counted once, and the shown side stays present (""), not absent,
    // so the expanded diff renders its one empty row instead of an empty box.
    val write = tool("write", "blank.txt").copy(
      args = JSONObject().put("path", "blank.txt").put("content", "\n"),
    )
    assertEquals(listOf(null to "\n"), editedFiles(listOf(write)).single().diff)
    val (shown, hidden) = capDiff(listOf(null to "\n"), maxLines = 300)
    assertEquals(listOf(null to ""), shown)
    assertEquals(0, hidden)
  }

  // The default fixture is a finished call, so hadResult defaults to true: only withResult sets it, and a finished
  // call went through withResult.
  private fun tool(
    name: String,
    path: String,
    lines: StepFigure? = null,
    isError: Boolean = false,
    status: ToolStatus = ToolStatus.Done,
    output: String? = "Edited",
    hadResult: Boolean = true,
  ): TimelineItem.ToolCall {
    val index = counter++
    val args = if (path.isEmpty()) JSONObject() else JSONObject().put("path", path)
    return TimelineItem.ToolCall(
      key = "m$index",
      id = "c$index",
      toolName = name,
      args = args,
      output = output,
      isError = isError,
      status = status,
      figure = lines,
      hadResult = hadResult,
    )
  }

  private var counter = 0
}
