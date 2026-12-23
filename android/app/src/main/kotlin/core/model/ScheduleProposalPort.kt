package app.oopbot.core.model

import androidx.compose.runtime.Immutable
import java.time.ZoneId
import org.json.JSONObject

/**
 * Compose-stable schedule proposal details carried by `ExtensionUiRequest` (`method = "schedule_proposal"`).
 */
@Immutable
data class ScheduleProposalUi(
  val name: String,
  val cwd: String,
  val prompt: String,
  val kind: String,
  val everyMinutes: Int?,
  val cronExpression: String?,
  val onceTriggerAtMillis: Long?,
  val timezone: String,
  val reuseSession: Boolean,
  val overlapPolicy: String,
  val misfirePolicy: String,
  val maxRunSeconds: Int,
)

/**
 * Narrow approval persistence surface injected from the composition root so agent unit tests do not depend directly
 * on SQLite or Android `AlarmManager`.
 */
internal interface ScheduleProposalApprover {
  suspend fun createJob(draft: NewScheduledJob): ScheduledJob

  suspend fun deleteJob(jobId: String)

  /** Jobs belonging to the chat owning [activeSessionPath]; other chats' jobs are never returned. */
  suspend fun listJobsForSession(activeSessionPath: String): List<ScheduledJob>

  /** Deletes [jobId] only when it belongs to that chat; null when unknown or another chat's. */
  suspend fun cancelJobForSession(jobId: String, activeSessionPath: String): ScheduledJob?
}

/** Validated schedule proposal held by `AgentProcess` while awaiting explicit user approval. */
internal interface PendingScheduleDraft {
  val uiModel: ScheduleProposalUi

  fun summary(nowMillis: Long, zoneId: ZoneId): String

  fun toNewScheduledJob(approvalNowMillis: Long, activeSessionFile: String?): ScheduleJobBuildOutcome
}

internal sealed interface ScheduleJobBuildOutcome {
  data class Ready(val draft: NewScheduledJob) : ScheduleJobBuildOutcome

  data class Invalid(val error: String) : ScheduleJobBuildOutcome
}

internal sealed interface ScheduleProposalParseOutcome {
  data class Valid(val proposal: PendingScheduleDraft) : ScheduleProposalParseOutcome

  data class Invalid(val error: String) : ScheduleProposalParseOutcome
}

/**
 * Port bridging `agent/AgentProcess` to the `schedule/` parser and persistence approver without creating an
 * `agent <-> schedule` package cycle.
 */
internal interface ScheduleProposalHandler {
  val approver: ScheduleProposalApprover

  fun parse(
    proposalJson: JSONObject,
    processCwd: String,
    knownWorkspaces: Collection<String>,
    nowMillis: Long,
    systemZoneId: ZoneId,
  ): ScheduleProposalParseOutcome
}
