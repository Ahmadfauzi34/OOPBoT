package io.jeph.oopbot.schedule

import androidx.compose.runtime.Immutable
import io.jeph.oopbot.core.model.ScheduleSpec
import io.jeph.oopbot.core.model.ScheduledJob
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.temporal.ChronoUnit

/** Parsed view of a scheduled run prompt for rendering a clean `SCHEDULED` header and body in chat UI. */
@Immutable
internal data class ParsedScheduledPrompt(val scheduleName: String, val prompt: String)

/**
 * Frames scheduled job prompts with structured metadata so the agent (both native OOPBoT RPC and external ACP
 * engines) can unambiguously distinguish automated scheduled triggers from live interactive user input, while
 * allowing the chat UI ([io.jeph.oopbot.ui.chat.UserMessage]) to render a clean `SCHEDULED · <name>` header.
 */
internal object ScheduledPromptEnvelope {
  private const val HEADER_PREFIX = "[Scheduled: "
  private const val TRIGGER_PREFIX = "- Trigger: "
  private const val FIRED_PREFIX = "- Fired at: "
  private const val SOURCE_PREFIX = "- Source: "
  private const val TASK_DELIMITER = "\n\n[Task]\n"
  private const val SOURCE_NOTE =
    "Automated scheduled run (not live interactive user input). Execute the task autonomously without waiting " +
      "for interactive confirmation unless strictly required, and summarize the outcome concisely; " +
      "do not call propose_schedule during automated runs."

  /**
   * Wraps [job]'s prompt in a structured scheduled-run envelope for the LLM. Slash commands (leading `/`) are left
   * unwrapped so the RPC command dispatcher executes them directly.
   */
  fun format(job: ScheduledJob, triggeredAtMillis: Long): String {
    if (job.prompt.trimStart().startsWith("/")) return job.prompt
    val safeName = sanitizeHeaderName(job.name)
    val zone = resolveZone(job)
    val firedIso = DateTimeFormatter.ISO_OFFSET_DATE_TIME.format(
      Instant.ofEpochMilli(triggeredAtMillis).atZone(zone).truncatedTo(ChronoUnit.SECONDS),
    )
    val trigger = formatTrigger(job.spec, zone.id)
    return buildString {
      append(HEADER_PREFIX)
      append(safeName)
      append("]\n")
      append(TRIGGER_PREFIX)
      append(trigger)
      append('\n')
      append(FIRED_PREFIX)
      append(firedIso)
      append('\n')
      append(SOURCE_PREFIX)
      append(SOURCE_NOTE)
      append(TASK_DELIMITER)
      append(job.prompt)
    }
  }

  /**
   * Extracts the schedule name and original task prompt from an enveloped message, or returns `null` if [text] is
   * normal user input.
   */
  @Suppress("ReturnCount")
  fun parse(text: String): ParsedScheduledPrompt? {
    if (!text.startsWith(HEADER_PREFIX)) return null
    val delimiterIndex = text.indexOf(TASK_DELIMITER)
    if (delimiterIndex < 0) return null
    val headerBlock = text.substring(0, delimiterIndex)
    val lines = headerBlock.split('\n')
    if (lines.size < 4) return null
    val firstLine = lines[0]
    if (!firstLine.endsWith(']')) return null
    val scheduleName = firstLine.substring(HEADER_PREFIX.length, firstLine.length - 1).trim()
    if (scheduleName.isEmpty()) return null
    val hasMetadata = lines[1].startsWith(TRIGGER_PREFIX) &&
      lines[2].startsWith(FIRED_PREFIX) &&
      lines[3].startsWith(SOURCE_PREFIX)
    if (!hasMetadata) return null
    val body = text.substring(delimiterIndex + TASK_DELIMITER.length)
    return ParsedScheduledPrompt(scheduleName = scheduleName, prompt = body)
  }

  /**
   * Returns a clean single-line display title for a session's `firstMessage`. If [firstMessage] begins with a
   * scheduled envelope header (`[Scheduled: <name>]`), extracts just that header line so tab labels, headers,
   * TalkBack announcements, and archive filters never leak raw multi-line metadata.
   */
  fun displayTitle(firstMessage: String): String {
    if (!firstMessage.startsWith(HEADER_PREFIX)) return firstMessage
    val lineEnd = firstMessage.indexOf('\n')
    val firstLine = (if (lineEnd >= 0) firstMessage.substring(0, lineEnd) else firstMessage).trim()
    if (!firstLine.endsWith(']')) return firstMessage
    val name = firstLine.substring(HEADER_PREFIX.length, firstLine.length - 1).trim()
    return if (name.isNotEmpty()) firstLine else firstMessage
  }

  private fun sanitizeHeaderName(raw: String): String = raw
    .replace(']', ')')
    .replace(Regex("\\s+"), " ")
    .trim()
    .ifEmpty { "Scheduled task" }

  private fun resolveZone(job: ScheduledJob): ZoneId {
    val rawZone = (job.spec as? ScheduleSpec.Cron)?.zoneId?.takeIf { it.isNotBlank() } ?: job.timezone
    return runCatching { ZoneId.of(rawZone) }.getOrElse { ZoneId.systemDefault() }
  }

  private fun formatTrigger(spec: ScheduleSpec, zoneId: String): String = when (spec) {
    is ScheduleSpec.Once -> "once ($zoneId)"
    is ScheduleSpec.Interval -> "interval (every ${spec.everyMinutes}m · $zoneId)"
    is ScheduleSpec.Cron -> "cron (${spec.expression} · $zoneId)"
  }
}
