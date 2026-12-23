package app.oopbot.schedule

import app.oopbot.core.model.MisfirePolicy
import app.oopbot.core.model.NewScheduledJob
import app.oopbot.core.model.OverlapPolicy
import app.oopbot.core.model.PendingScheduleDraft
import app.oopbot.core.model.ScheduleJobBuildOutcome
import app.oopbot.core.model.ScheduleKind
import app.oopbot.core.model.ScheduleProposalApprover
import app.oopbot.core.model.ScheduleProposalHandler
import app.oopbot.core.model.ScheduleProposalParseOutcome
import app.oopbot.core.model.ScheduleProposalUi
import app.oopbot.core.model.ScheduleSpec
import java.time.DateTimeException
import java.time.Instant
import java.time.LocalDateTime
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.ZonedDateTime
import java.time.format.DateTimeParseException
import org.json.JSONObject

/**
 * Default [ScheduleProposalHandler] wiring [ScheduleProposalParser] and [ScheduleProposalApprover] for
 * [app.oopbot.agent.AgentProcess] without exposing `schedule/` types to `agent/`.
 */
internal class DefaultScheduleProposalHandler(
  override val approver: ScheduleProposalApprover,
  private val summaryFormatter: (ParsedScheduleProposal, Long, ZoneId) -> String = { proposal, _, _ ->
    "${proposal.name} · ${proposal.specSummaryFallback()}"
  },
) : ScheduleProposalHandler {
  override fun parse(
    proposalJson: JSONObject,
    processCwd: String,
    knownWorkspaces: Collection<String>,
    nowMillis: Long,
    systemZoneId: ZoneId,
  ): ScheduleProposalParseOutcome = when (
    val result = ScheduleProposalParser.parse(proposalJson, processCwd, knownWorkspaces, nowMillis, systemZoneId)
  ) {
    is ScheduleProposalParseResult.Invalid -> ScheduleProposalParseOutcome.Invalid(result.error)

    is ScheduleProposalParseResult.Valid -> {
      val parsed = result.proposal
      ScheduleProposalParseOutcome.Valid(
        object : PendingScheduleDraft {
          override val uiModel: ScheduleProposalUi = parsed.toUiModel()

          override fun summary(nowMillis: Long, zoneId: ZoneId): String = summaryFormatter(parsed, nowMillis, zoneId)

          override fun toNewScheduledJob(approvalNowMillis: Long, activeSessionFile: String?): ScheduleJobBuildOutcome =
            when (val built = parsed.toNewScheduledJob(approvalNowMillis, activeSessionFile)) {
              is ScheduleJobBuildResult.Ready -> ScheduleJobBuildOutcome.Ready(built.draft)
              is ScheduleJobBuildResult.Invalid -> ScheduleJobBuildOutcome.Invalid(built.error)
            }
        },
      )
    }
  }
}

/** Validated trigger spec awaiting user approval; [Interval] defers `anchorMillis` until Allow is tapped. */
internal sealed interface ParsedScheduleSpec {
  data class Interval(val everyMinutes: Int) : ParsedScheduleSpec

  data class Cron(val expression: String, val zoneId: String) : ParsedScheduleSpec

  data class Once(val triggerAtMillis: Long) : ParsedScheduleSpec
}

/** Fully validated schedule proposal held while awaiting explicit user approval. */
internal data class ParsedScheduleProposal(
  val name: String,
  val prompt: String,
  val cwd: String,
  val spec: ParsedScheduleSpec,
  val timezone: String,
  val reuseSession: Boolean,
  val overlapPolicy: OverlapPolicy,
  val misfirePolicy: MisfirePolicy,
  val maxRunSeconds: Int,
) {
  /** Converts to an `@Immutable` Compose-stable UI payload for `ScheduleProposalCard`. */
  fun toUiModel(): ScheduleProposalUi = ScheduleProposalUi(
    name = name,
    cwd = cwd,
    prompt = prompt,
    kind = when (spec) {
      is ParsedScheduleSpec.Interval -> ScheduleKind.Interval.wire
      is ParsedScheduleSpec.Cron -> ScheduleKind.Cron.wire
      is ParsedScheduleSpec.Once -> ScheduleKind.Once.wire
    },
    everyMinutes = (spec as? ParsedScheduleSpec.Interval)?.everyMinutes,
    cronExpression = (spec as? ParsedScheduleSpec.Cron)?.expression,
    onceTriggerAtMillis = (spec as? ParsedScheduleSpec.Once)?.triggerAtMillis,
    timezone = timezone,
    reuseSession = reuseSession,
    overlapPolicy = overlapPolicy.wire,
    misfirePolicy = misfirePolicy.wire,
    maxRunSeconds = maxRunSeconds,
  )

  /**
   * Builds a [NewScheduledJob] at user-approval time [approvalNowMillis]:
   * - Re-verifies `Once` trigger is still strictly in the future.
   * - Anchors `Interval` to [approvalNowMillis] so a long wait before tapping Allow does not immediately misfire.
   * - Binds `sessionPath` to [activeSessionFile] when [reuseSession] is true (failing if no session file exists yet).
   * - Always records [activeSessionFile] as creator, so the creating chat can later list/cancel its own schedule
   *   even when runs open a fresh chat.
   */
  fun toNewScheduledJob(approvalNowMillis: Long, activeSessionFile: String?): ScheduleJobBuildResult {
    val resolvedSession = if (reuseSession) {
      activeSessionFile?.takeIf { it.isNotBlank() }
        ?: return ScheduleJobBuildResult.Invalid("Cannot reuse session before a session file is active")
    } else {
      null
    }
    val finalSpec = when (spec) {
      is ParsedScheduleSpec.Once -> {
        if (spec.triggerAtMillis <= approvalNowMillis) {
          return ScheduleJobBuildResult.Invalid("Scheduled one-shot time has already passed")
        }
        ScheduleSpec.Once(spec.triggerAtMillis)
      }

      is ParsedScheduleSpec.Interval -> ScheduleSpec.Interval(
        everyMinutes = spec.everyMinutes,
        anchorMillis = approvalNowMillis,
      )

      is ParsedScheduleSpec.Cron -> ScheduleSpec.Cron(
        expression = spec.expression,
        zoneId = spec.zoneId,
      )
    }
    return ScheduleJobBuildResult.Ready(
      NewScheduledJob(
        name = name,
        cwd = cwd,
        sessionPath = resolvedSession,
        creatorSessionPath = activeSessionFile?.takeIf { it.isNotBlank() },
        prompt = prompt,
        spec = finalSpec,
        timezone = timezone,
        enabled = true,
        overlapPolicy = overlapPolicy,
        misfirePolicy = misfirePolicy,
        maxRunSeconds = maxRunSeconds,
      ),
    )
  }

  /** Concise non-localized fallback summary for dialog notifications when Android resources are unavailable. */
  fun specSummaryFallback(): String = when (spec) {
    is ParsedScheduleSpec.Interval -> "Every ${spec.everyMinutes} min"
    is ParsedScheduleSpec.Cron -> spec.expression
    is ParsedScheduleSpec.Once -> Instant.ofEpochMilli(spec.triggerAtMillis).atZone(ZoneId.of(timezone)).toString()
  }
}

internal sealed interface ScheduleJobBuildResult {
  data class Ready(val draft: NewScheduledJob) : ScheduleJobBuildResult

  data class Invalid(val error: String) : ScheduleJobBuildResult
}

internal sealed interface ScheduleProposalParseResult {
  data class Valid(val proposal: ParsedScheduleProposal) : ScheduleProposalParseResult

  data class Invalid(val error: String) : ScheduleProposalParseResult
}

/**
 * Pure-Kotlin parser and guardrail validator for `oopbot_channel` topic `"schedules"` proposals from Rust.
 */
@Suppress("ReturnCount")
internal object ScheduleProposalParser {
  private const val MAX_NAME_CHARS = 120
  private const val DEFAULT_MAX_RUN_MINUTES = 15
  private const val MIN_MAX_RUN_MINUTES = 1
  private const val MAX_MAX_RUN_MINUTES = 60
  private const val SECONDS_PER_MINUTE = 60

  fun parse(
    proposalJson: JSONObject,
    processCwd: String,
    knownWorkspaces: Collection<String>,
    nowMillis: Long,
    systemZoneId: ZoneId = ZoneId.systemDefault(),
  ): ScheduleProposalParseResult {
    val name = proposalJson.optCleanString("name")
      ?: return ScheduleProposalParseResult.Invalid("Schedule name must not be blank")
    if (name.length > MAX_NAME_CHARS) {
      return ScheduleProposalParseResult.Invalid("Schedule name must be at most $MAX_NAME_CHARS characters")
    }
    val prompt = proposalJson.optCleanString("prompt")
      ?: return ScheduleProposalParseResult.Invalid("Schedule prompt must not be blank")
    val reuseSession = parseReuseSession(proposalJson)
      ?: return ScheduleProposalParseResult.Invalid("Invalid targetChat/reuseSession setting")
    val rawCwd = proposalJson.optCleanString("cwd")
    val effectiveCwd = resolveWorkspaceCwd(rawCwd, processCwd, knownWorkspaces, reuseSession)
      ?: return ScheduleProposalParseResult.Invalid(cwdErrorMessage(rawCwd, processCwd, reuseSession))
    val zone = resolveTimezone(proposalJson.optCleanString("timezone"), systemZoneId)
      ?: return ScheduleProposalParseResult.Invalid("Invalid timezone: '${proposalJson.optCleanString("timezone")}'")
    val spec = when (val parsedSpec = parseSpec(proposalJson, zone, nowMillis)) {
      is SpecResult.Invalid -> return ScheduleProposalParseResult.Invalid(parsedSpec.error)
      is SpecResult.Valid -> parsedSpec.spec
    }
    val overlapPolicy = parseOverlapPolicy(proposalJson.optCleanString("overlapPolicy"))
      ?: return ScheduleProposalParseResult.Invalid("Invalid overlapPolicy")
    val misfirePolicy = parseMisfirePolicy(proposalJson.optCleanString("misfirePolicy"))
      ?: return ScheduleProposalParseResult.Invalid("Invalid misfirePolicy")
    val maxRunSeconds = parseMaxRunSeconds(proposalJson)
      ?: return ScheduleProposalParseResult.Invalid(
        "maxRunMinutes must be an integer between $MIN_MAX_RUN_MINUTES and $MAX_MAX_RUN_MINUTES",
      )
    return ScheduleProposalParseResult.Valid(
      ParsedScheduleProposal(
        name = name,
        prompt = prompt,
        cwd = effectiveCwd,
        spec = spec,
        timezone = zone.id,
        reuseSession = reuseSession,
        overlapPolicy = overlapPolicy,
        misfirePolicy = misfirePolicy,
        maxRunSeconds = maxRunSeconds,
      ),
    )
  }

  private fun parseReuseSession(proposalJson: JSONObject): Boolean? {
    val rawTarget = proposalJson.opt("targetChat")
    val targetChat = when {
      rawTarget == null || rawTarget === JSONObject.NULL -> null

      rawTarget !is String -> return null

      else -> when (rawTarget.trim().lowercase()) {
        "current" -> true
        "new" -> false
        else -> return null
      }
    }
    val rawReuse = proposalJson.opt("reuseSession")
    val reuseSession = when {
      rawReuse == null || rawReuse === JSONObject.NULL -> null
      rawReuse is Boolean -> rawReuse
      else -> return null
    }
    if (targetChat != null && reuseSession != null && targetChat != reuseSession) return null
    return targetChat ?: reuseSession ?: false
  }

  private fun resolveWorkspaceCwd(
    rawCwd: String?,
    processCwd: String,
    knownWorkspaces: Collection<String>,
    reuseSession: Boolean,
  ): String? {
    val normalizedProcess = normalizePath(processCwd)
    if (rawCwd == null || rawCwd == ".") {
      return processCwd
    }
    val normalizedCandidate = normalizePath(rawCwd)
    if (normalizedCandidate == normalizedProcess) {
      return processCwd
    }
    if (reuseSession) return null
    val matchedWorkspace = knownWorkspaces.firstOrNull { normalizePath(it) == normalizedCandidate }
    return matchedWorkspace?.takeIf { isValidWorkspacePath(normalizedCandidate) }
  }

  private fun cwdErrorMessage(rawCwd: String?, processCwd: String, reuseSession: Boolean): String {
    val normalizedCandidate = rawCwd?.let(::normalizePath)
    if (reuseSession && normalizedCandidate != null && normalizedCandidate != normalizePath(processCwd)) {
      return "reuseSession cannot be true when cwd differs from the current chat workspace"
    }
    return "Workspace cwd must match the active chat workspace or a registered workspace"
  }

  private fun isValidWorkspacePath(path: String): Boolean = path.startsWith("/") || path.contains(":")

  private fun normalizePath(raw: String): String {
    val trimmed = raw.trim()
    return if (trimmed == "/") "/" else trimmed.trimEnd('/')
  }

  private fun resolveTimezone(rawTimezone: String?, systemZoneId: ZoneId): ZoneId? {
    if (rawTimezone == null) return systemZoneId
    return try {
      ZoneId.of(rawTimezone)
    } catch (_: DateTimeException) {
      null
    }
  }

  private sealed interface SpecResult {
    data class Valid(val spec: ParsedScheduleSpec) : SpecResult

    data class Invalid(val error: String) : SpecResult
  }

  private fun parseSpec(proposalJson: JSONObject, zone: ZoneId, nowMillis: Long): SpecResult {
    val kind = proposalJson.optCleanString("kind")?.lowercase()
      ?: return SpecResult.Invalid("Schedule kind is required ('interval', 'cron', or 'once')")
    return when (kind) {
      "interval" -> parseIntervalSpec(proposalJson)
      "cron" -> parseCronSpec(proposalJson, zone)
      "once" -> parseOnceSpec(proposalJson, zone, nowMillis)
      else -> SpecResult.Invalid("Unsupported schedule kind: '$kind'")
    }
  }

  private fun parseIntervalSpec(proposalJson: JSONObject): SpecResult {
    val minutes = proposalJson.optStrictInt("everyMinutes")
      ?: return SpecResult.Invalid(
        "everyMinutes must be an integer in " +
          "${ScheduleSpec.MIN_INTERVAL_MINUTES}..${ScheduleSpec.MAX_INTERVAL_MINUTES}",
      )
    if (minutes !in ScheduleSpec.MIN_INTERVAL_MINUTES..ScheduleSpec.MAX_INTERVAL_MINUTES) {
      return SpecResult.Invalid(
        "everyMinutes out of bounds ($minutes); expected " +
          "${ScheduleSpec.MIN_INTERVAL_MINUTES}..${ScheduleSpec.MAX_INTERVAL_MINUTES}",
      )
    }
    return SpecResult.Valid(ParsedScheduleSpec.Interval(everyMinutes = minutes))
  }

  private fun parseCronSpec(proposalJson: JSONObject, zone: ZoneId): SpecResult {
    val expression = proposalJson.optCleanString("expression")
      ?: return SpecResult.Invalid("Cron expression is required")
    return try {
      val spec = ScheduleSpec.Cron(expression = expression, zoneId = zone.id)
      ScheduleCalculator.validate(spec, zone.id)
      SpecResult.Valid(ParsedScheduleSpec.Cron(expression = expression, zoneId = zone.id))
    } catch (error: IllegalArgumentException) {
      SpecResult.Invalid(error.message ?: "Invalid cron expression")
    } catch (error: DateTimeException) {
      SpecResult.Invalid(error.message ?: "Invalid cron timezone")
    }
  }

  private fun parseOnceSpec(proposalJson: JSONObject, zone: ZoneId, nowMillis: Long): SpecResult {
    val rawTrigger = proposalJson.optCleanString("triggerAt")
      ?: return SpecResult.Invalid("ISO-8601 triggerAt is required for one-shot schedules")
    val triggerAtMillis = parseIsoTriggerMillis(rawTrigger, zone)
      ?: return SpecResult.Invalid("Invalid ISO-8601 triggerAt: '$rawTrigger'")
    if (triggerAtMillis <= nowMillis) {
      return SpecResult.Invalid("Scheduled one-shot time must be in the future")
    }
    return SpecResult.Valid(ParsedScheduleSpec.Once(triggerAtMillis = triggerAtMillis))
  }

  internal fun parseIsoTriggerMillis(raw: String, zone: ZoneId): Long? {
    val trimmed = raw.trim()
    return tryParse { Instant.parse(trimmed).toEpochMilli() }
      ?: tryParse { OffsetDateTime.parse(trimmed).toInstant().toEpochMilli() }
      ?: tryParse { ZonedDateTime.parse(trimmed).toInstant().toEpochMilli() }
      ?: tryParse { LocalDateTime.parse(trimmed).atZone(zone).toInstant().toEpochMilli() }
  }

  private inline fun tryParse(block: () -> Long): Long? = try {
    block()
  } catch (_: DateTimeParseException) {
    null
  } catch (_: DateTimeException) {
    null
  }

  private fun parseOverlapPolicy(raw: String?): OverlapPolicy? = when (raw?.lowercase()) {
    null, "skip" -> OverlapPolicy.Skip
    "queue" -> OverlapPolicy.Queue
    else -> null
  }

  private fun parseMisfirePolicy(raw: String?): MisfirePolicy? = when (raw?.lowercase()) {
    null, "skip" -> MisfirePolicy.Skip
    "run_once" -> MisfirePolicy.RunOnce
    else -> null
  }

  private fun parseMaxRunSeconds(proposalJson: JSONObject): Int? {
    val raw = proposalJson.opt("maxRunMinutes")
    if (raw == null || raw === JSONObject.NULL) {
      return DEFAULT_MAX_RUN_MINUTES * SECONDS_PER_MINUTE
    }
    val minutes = proposalJson.optStrictInt("maxRunMinutes") ?: return null
    if (minutes !in MIN_MAX_RUN_MINUTES..MAX_MAX_RUN_MINUTES) return null
    val seconds = minutes * SECONDS_PER_MINUTE
    return seconds.takeIf { it in ScheduleSpec.MIN_MAX_RUN_SECONDS..ScheduleSpec.MAX_MAX_RUN_SECONDS }
  }

  private fun JSONObject.optCleanString(key: String): String? {
    val raw = opt(key) as? String ?: return null
    return raw.trim().takeIf { it.isNotEmpty() }
  }

  private fun JSONObject.optStrictInt(key: String): Int? {
    val raw = opt(key)
    return if (raw is Int) {
      raw
    } else if (raw is Long && raw in Int.MIN_VALUE..Int.MAX_VALUE) {
      raw.toInt()
    } else {
      null
    }
  }
}
