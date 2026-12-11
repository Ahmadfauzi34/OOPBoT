package app.oopbot.agent

import app.oopbot.agent.TimelineItem.ToolCall
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * The defensive-copy tests for [ChatTimeline], split out of [ChatTimelineTest] so that class stays under
 * detekt's `LargeClass` threshold: a mutated source must not change a stored model, args, or details.
 */
class ChatTimelineDeepCopyTest {
  private val now = 1_000L
  private val timeline = ChatTimeline { now }

  private val items get() = timeline.state.value.items

  private fun apply(json: String) = timeline.apply(JSONObject(json))

  @Test
  fun mutatingModelSourceAfterSetModelDoesNotChangeTimeline() {
    val model = JSONObject().put("provider", "p").put("id", "m")
    timeline.setModel(model)
    model.put("id", "changed")

    assertEquals("m", timeline.state.value.model?.optString("id"))
  }

  @Test
  fun mutatingArgsSourceAfterToolExecutionStartDoesNotChangeTimeline() {
    val args = JSONObject().put("path", "a.txt")
    timeline.apply(
      JSONObject()
        .put("type", "tool_execution_start")
        .put("toolCallId", "c1")
        .put("toolName", "read")
        .put("args", args),
    )
    args.put("path", "b.txt")

    assertEquals("a.txt", items.filterIsInstance<ToolCall>().single().args?.optString("path"))
  }

  @Test
  fun mutatingDetailsSourceAfterToolExecutionEndDoesNotChangeTimeline() {
    val details = JSONObject().put("id", "r1").put("status", "done")
    val result = JSONObject()
      .put("content", JSONArray().put(JSONObject().put("type", "text").put("text", "found it")))
      .put("details", details)
    apply("""{"type":"agent_start"}""")
    apply("""{"type":"tool_execution_start","toolCallId":"s1","toolName":"subagent","args":{"agent":"Explore"}}""")
    timeline.apply(
      JSONObject()
        .put("type", "tool_execution_end")
        .put("toolCallId", "s1")
        .put("toolName", "subagent")
        .put("isError", false)
        .put("result", result),
    )
    details.put("id", "r2")

    assertEquals("r1", items.filterIsInstance<ToolCall>().single().details?.optString("id"))
  }

  @Test
  fun mutatingToolCallSourceAfterToolcallEndDoesNotChangeTimeline() {
    val call = JSONObject()
      .put("id", "c1")
      .put("name", "bash")
      .put("arguments", JSONObject().put("command", "ls"))
    val event = JSONObject()
      .put("type", "toolcall_end")
      .put("contentIndex", 0)
      .put("toolCall", call)
    timeline.apply(
      JSONObject().put("type", "message_update").put("assistantMessageEvent", event),
    )
    call.optJSONObject("arguments")?.put("command", "rm")

    assertEquals("ls", items.filterIsInstance<ToolCall>().single().args?.optString("command"))
  }

  @Test
  fun mutatingHistorySourceAfterMessageEndDoesNotChangeTimeline() {
    val args = JSONObject().put("path", "a.txt")
    val message = JSONObject()
      .put("role", "assistant")
      .put(
        "content",
        JSONArray().put(
          JSONObject().put("type", "toolCall").put("id", "c1").put("name", "read").put("arguments", args),
        ),
      )
    apply("""{"type":"agent_start"}""")
    apply("""{"type":"message_start","message":{"role":"assistant","content":[]}}""")
    timeline.apply(JSONObject().put("type", "message_end").put("message", message))
    args.put("path", "b.txt")

    assertEquals("a.txt", items.filterIsInstance<ToolCall>().single().args?.optString("path"))
  }
}
