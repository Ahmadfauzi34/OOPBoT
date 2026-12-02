package app.oopbot.ui.schedules

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.oopbot.R
import app.oopbot.app.appGraph
import app.oopbot.core.model.ChatLocation
import app.oopbot.core.model.OverlapPolicy
import app.oopbot.core.model.ScheduleRun
import app.oopbot.core.model.ScheduleRunStatus
import app.oopbot.core.model.ScheduledJob
import app.oopbot.ui.components.HeaderBar
import app.oopbot.ui.components.HeaderButton
import app.oopbot.ui.components.SnackbarStack
import app.oopbot.ui.components.SnackbarStackState
import app.oopbot.ui.settings.Chevron
import app.oopbot.ui.settings.SectionLabel
import app.oopbot.ui.settings.SettingsDivider
import app.oopbot.ui.settings.SettingsItemWidth
import app.oopbot.ui.settings.SettingsRow
import app.oopbot.ui.settings.SettingsSection
import app.oopbot.ui.settings.SettingsSwitch
import app.oopbot.ui.settings.SmallButton
import app.oopbot.ui.sidebar.rememberFolderNames
import app.oopbot.ui.theme.OopbotTokens
import app.oopbot.ui.theme.oopbotColors
import java.time.ZoneId
import kotlinx.coroutines.launch

/** Shows one scheduled job's details, live run history (latest 50), Run now/Edit controls, and chat deep-links. */
@Composable
internal fun ScheduleRunsScreen(
  jobId: String,
  onBack: () -> Unit,
  onEdit: (String) -> Unit,
  onOpenChat: (ChatLocation) -> Unit,
) {
  val context = LocalContext.current
  val graph = context.appGraph
  val jobs by graph.scheduleRepository.jobs.collectAsStateWithLifecycle()
  val hydrated by graph.scheduleRepository.hydrated.collectAsStateWithLifecycle()
  val job = remember(jobs, jobId) { jobs.firstOrNull { it.id == jobId } }
  val folders = rememberFolderNames()
  val snackbar = remember { SnackbarStackState() }
  val scope = rememberCoroutineScope()
  val nowMillis = rememberMinuteClockMillis()
  var runs by remember { mutableStateOf<List<ScheduleRun>>(emptyList()) }

  // Keyed narrowly to this job's run/update fields so edits to unrelated jobs never re-query SQLite.
  LaunchedEffect(jobId, job?.lastRunAt, job?.lastStatus, job?.updatedAt) {
    runs = if (job != null) graph.scheduleRepository.listRuns(jobId) else emptyList()
  }

  Box(modifier = Modifier.fillMaxSize().background(oopbotColors.surface0)) {
    Column(modifier = Modifier.fillMaxSize()) {
      ScheduleRunsHeader(
        title = job?.name ?: stringResource(R.string.schedules_title),
        hasJob = job != null,
        onBack = onBack,
        onEdit = { onEdit(jobId) },
      )
      when {
        job != null -> ScheduleRunsList(
          job = job,
          workspaceName = folders.name(job.cwd),
          runs = runs,
          nowMillis = nowMillis,
          onToggle = { enabled ->
            scope.launch { toggleScheduleEnabled(context, graph, snackbar, job, enabled, onEdit) }
          },
          onRunNow = { scope.launch { runScheduleNow(context, graph, snackbar, job) } },
          onOpenChat = { run ->
            val location = resolveRunChatLocation(run, job.cwd) { path ->
              graph.sessionRepository.sessions.value.firstOrNull { it.path == path }?.cwd
            }
            if (location != null) onOpenChat(location)
          },
        )

        hydrated -> MissingScheduleState()
      }
    }
    SnackbarStack(
      snackbar,
      Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(OopbotTokens.Spacing.s16),
    )
  }
}

@Composable
private fun ScheduleRunsHeader(title: String, hasJob: Boolean, onBack: () -> Unit, onEdit: () -> Unit) {
  HeaderBar(
    title = title,
    leading = {
      HeaderButton(
        icon = R.drawable.ic_lucide_chevron_left,
        contentDescription = stringResource(R.string.settings_back),
        onClick = onBack,
      )
    },
    trailing = {
      if (hasJob) {
        HeaderButton(
          icon = R.drawable.ic_lucide_pencil,
          contentDescription = stringResource(R.string.schedules_edit),
          onClick = onEdit,
        )
      }
    },
  )
}

@Composable
private fun MissingScheduleState() {
  Box(modifier = Modifier.fillMaxSize().padding(OopbotTokens.Spacing.s24), contentAlignment = Alignment.Center) {
    Text(
      text = stringResource(R.string.schedule_runs_missing),
      color = oopbotColors.foregroundMuted,
      fontSize = OopbotTokens.FontSize.base,
    )
  }
}

@Composable
private fun ScheduleRunsList(
  job: ScheduledJob,
  workspaceName: String,
  runs: List<ScheduleRun>,
  nowMillis: Long,
  onToggle: (Boolean) -> Unit,
  onRunNow: () -> Unit,
  onOpenChat: (ScheduleRun) -> Unit,
) {
  val spacing = OopbotTokens.Spacing
  LazyColumn(
    modifier = Modifier.fillMaxSize().navigationBarsPadding(),
    contentPadding = PaddingValues(horizontal = spacing.s16, vertical = spacing.s16),
    horizontalAlignment = Alignment.CenterHorizontally,
    verticalArrangement = Arrangement.spacedBy(spacing.s12),
  ) {
    item(key = "summary", contentType = "summary") {
      ScheduleSummaryCard(
        job = job,
        workspaceName = workspaceName,
        nowMillis = nowMillis,
        onToggle = onToggle,
        onRunNow = onRunNow,
      )
    }
    item(key = "history-header", contentType = "header") {
      SectionLabel(
        text = stringResource(R.string.schedule_runs_section_history),
        modifier = SettingsItemWidth,
      )
    }
    if (runs.isEmpty()) {
      item(key = "empty-runs", contentType = "empty") {
        Box(
          modifier = SettingsItemWidth
            .clip(RoundedCornerShape(OopbotTokens.Radius.xl))
            .background(oopbotColors.surface1)
            .padding(spacing.s16),
        ) {
          Text(
            text = stringResource(R.string.schedule_runs_empty),
            color = oopbotColors.foregroundMuted,
            fontSize = OopbotTokens.FontSize.sm,
          )
        }
      }
    } else {
      items(items = runs, key = { it.id }, contentType = { "run" }) { run ->
        ScheduleRunRow(run = run, nowMillis = nowMillis, onOpenChat = onOpenChat)
      }
    }
  }
}

@Composable
private fun ScheduleSummaryCard(
  job: ScheduledJob,
  workspaceName: String,
  nowMillis: Long,
  onToggle: (Boolean) -> Unit,
  onRunNow: () -> Unit,
) {
  val context = LocalContext.current
  val zone = ZoneId.systemDefault()
  val specLabel = ScheduleFormat.formatSpec(job.spec, context.resources, nowMillis, zone)
  val nextText = if (job.enabled && job.nextRunAt != null) {
    stringResource(R.string.schedules_next_short, ScheduleFormat.formatTimestamp(job.nextRunAt, nowMillis, zone))
  } else {
    stringResource(R.string.schedules_paused)
  }
  val canRunNow = !(job.lastStatus == ScheduleRunStatus.Running && job.overlapPolicy == OverlapPolicy.Skip)

  SettingsSection(title = stringResource(R.string.schedule_runs_section_details), modifier = SettingsItemWidth) {
    SettingsRow(
      title = specLabel,
      subtitle = workspaceName + stringResource(R.string.separator_dot) + nextText,
    ) {
      SmallButton(label = stringResource(R.string.schedules_run_now), onClick = onRunNow, enabled = canRunNow)
    }
    SettingsDivider()
    SettingsRow(
      title = stringResource(R.string.schedule_runs_enabled),
      modifier = Modifier.toggleable(value = job.enabled, role = Role.Switch, onValueChange = onToggle),
    ) {
      SettingsSwitch(checked = job.enabled)
    }
    SettingsDivider()
    Text(
      text = job.prompt,
      modifier = Modifier.padding(OopbotTokens.Spacing.s16),
      color = oopbotColors.foregroundMuted,
      fontSize = OopbotTokens.FontSize.sm,
      maxLines = 4,
      overflow = TextOverflow.Ellipsis,
    )
  }
}

@Composable
private fun ScheduleRunRow(run: ScheduleRun, nowMillis: Long, onOpenChat: (ScheduleRun) -> Unit) {
  val context = LocalContext.current
  val colors = oopbotColors
  val spacing = OopbotTokens.Spacing
  val zone = ZoneId.systemDefault()
  val timeText = ScheduleFormat.formatTimestamp(run.startedAt, nowMillis, zone)
  val durationText = ScheduleFormat.formatDuration(run.startedAt, run.finishedAt, context.resources)
  val metaText = if (durationText != null) {
    timeText + stringResource(R.string.separator_dot) + durationText
  } else {
    timeText
  }
  val sessionPath = run.sessionPath
  val detail = run.error ?: run.summary
  val detailColor = if (run.error != null) colors.destructive else colors.foregroundMuted

  Row(
    modifier = SettingsItemWidth
      .clip(RoundedCornerShape(OopbotTokens.Radius.xl))
      .background(colors.surface1)
      .then(if (sessionPath != null) Modifier.clickable { onOpenChat(run) } else Modifier)
      .padding(spacing.s16),
    verticalAlignment = Alignment.CenterVertically,
    horizontalArrangement = Arrangement.spacedBy(spacing.s12),
  ) {
    Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(spacing.s6)) {
      Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(spacing.s8),
      ) {
        ScheduleStatusChip(status = run.status)
        Text(
          text = metaText,
          color = colors.foregroundMuted,
          fontSize = OopbotTokens.FontSize.meta,
          maxLines = 1,
        )
      }
      if (!detail.isNullOrBlank()) {
        Text(
          text = detail,
          color = detailColor,
          fontSize = OopbotTokens.FontSize.sm,
          maxLines = 3,
          overflow = TextOverflow.Ellipsis,
        )
      }
    }
    if (sessionPath != null) {
      Chevron()
    }
  }
}

/**
 * Resolves the [ChatLocation] for opening a historical [run]: prefers the run's persisted `cwd`, falling back to the
 * indexed session's `cwd` (for legacy pre-v3 runs) and finally [fallbackJobCwd].
 */
internal fun resolveRunChatLocation(
  run: ScheduleRun,
  fallbackJobCwd: String,
  indexedSessionCwd: (String) -> String? = { null },
): ChatLocation? {
  val sessionPath = run.sessionPath?.takeIf { it.isNotBlank() } ?: return null
  val cwd = run.cwd?.takeIf { it.isNotBlank() }
    ?: indexedSessionCwd(sessionPath)?.takeIf { it.isNotBlank() }
    ?: fallbackJobCwd
  return ChatLocation(cwd = cwd, sessionPath = sessionPath)
}
