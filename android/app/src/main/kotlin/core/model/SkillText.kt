package app.oopbot.core.model

/** The engine's expansion of `/skill:name args` (its `parseSkillBlock` format): the skill's file wrapped in a tag, then args. */
private val SKILL_BLOCK = Regex("""<skill name="([^"]+)" location="[^"]+">\n[\s\S]*?\n</skill>(?:\n\n([\s\S]+))?""")

/** A user message as typed: an expanded skill shows as its `/skill:name args` command, like the engine's terminal UI. */
internal fun typedText(text: String): String {
  val match = SKILL_BLOCK.matchEntire(text) ?: return text
  val args = match.groupValues[2].trim()
  return "/skill:${match.groupValues[1]}" + if (args.isEmpty()) "" else " $args"
}
