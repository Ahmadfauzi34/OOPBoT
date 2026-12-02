package io.jeph.oopbot.ui.schedules

import android.content.Context
import android.os.PowerManager
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.jeph.oopbot.R
import io.jeph.oopbot.app.AppGraph
import io.jeph.oopbot.app.appGraph
import io.jeph.oopbot.core.model.OverlapPolicy
import io.jeph.oopbot.core.model.ScheduleRunStatus
import io.jeph.oopbot.core.model.ScheduledJob
import io.jeph.oopbot.data.OopbotSqlException
import io.jeph.oopbot.schedule.AlarmScheduler
import io.jeph.oopbot.schedule.RunNowOutcome
import io.jeph.oopbot.termux.TermuxInstall
import io.jeph.oopbot.ui.LocalTransitionSettled
import io.jeph.oopbot.ui.components.HeaderBar
import io.jeph.oopbot.ui.components.HeaderButton
import io.jeph.oopbot.ui.components.LucideIcon
import io.jeph.oopbot.ui.components.RoundIconButton
import io.jeph.oopbot.ui.components.SimmeringPot
import io.jeph.oopbot.ui.components.SnackbarStack
import io.jeph.oopbot.ui.components.SnackbarStackState
import io.jeph.oopbot.ui.settings.SettingsItemWidth
import io.jeph.oopbot.ui.settings.SettingsSwitch
import io.jeph.oopbot.ui.settings.SmallButton
import io.jeph.oopbot.ui.sidebar.FolderNames
import io.jeph.oopbot.ui.sidebar.rememberFolderNames
import io.jeph.oopbot.ui.theme.OopbotTokens
import io.jeph.oopbot.ui.theme.oopbotColors
import java.time.ZoneId
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private const val MINUTE_MILLIS = 60_000L

@Immutable
private data class ScheduleEnvironmentHealth(
  val batteryOptimized: Boolean = false,
  val isPlayTermux: Boolean = false,
  val canScheduleExact: Boolean = true,
)

@Immutable
private data class ScheduleListActions(
  val onAdd: () -> Unit,
  val onEdit: (String) -> Unit,
  val onOpenRuns: (String) -> Unit,
  val onOpenPermissions: () -> Unit,
  val onToggle: (ScheduledJob, Boolean) -> Unit,
  val onRunNow: (ScheduledJob) -> Unit,
)

/** Lists persistent scheduled agent jobs with quick enable toggles, Run now, Edit, and contextual health hints. */
@Composable
internal fun SchedulesScreen(
  onBack: () -> Unit,
  onAdd: () -> Unit,
  onEdit: (String) -> Unit,
  onOpenRuns: (String) -> Unit,
  onOpenPermissions: () -> Unit,
) {
  val context = LocalContext.current
  val graph = context.appGraph
  val jobs by graph.scheduleRepository.jobs.collectAsStateWithLifecycle()
  val hydrated by graph.scheduleRepository.hydrated.collectAsStateWithLifecycle()
  val preferExact by graph.preferences.exactScheduleAlarms.collectAsStateWithLifecycle()
  val folders = rememberFolderNames()
  val snackbar = remember { SnackbarStackState() }
  val scope = rememberCoroutineScope()
  val nowMillis = rememberMinuteClockMillis()
  val health = rememberEnvironmentHealth(context, graph.alarmScheduler)
  val exactTiming = ExactTimingControls(
    status = ExactAlarmStatus.evaluate(preferExact, health.canScheduleExact),
    onToggle = graph.preferences::setExactScheduleAlarms,
    onOpenSettings = { openExactAlarmSettings(context, snackbar, scope) },
  )
  val actions = ScheduleListActions(
    onAdd = onAdd,
    onEdit = onEdit,
    onOpenRuns = onOpenRuns,
    onOpenPermissions = onOpenPermissions,
    onToggle = { job, enabled ->
      scope.launch { toggleScheduleEnabled(context, graph, snackbar, job, enabled, onEdit) }
    },
    onRunNow = { job -> scope.launch { runScheduleNow(context, graph, snackbar, job) } },
  )

  Box(modifier = Modifier.fillMaxSize().background(oopbotColors.surface0)) {
    Column(modifier = Modifier.fillMaxSize()) {
      HeaderBar(
        title = stringResource(R.string.schedules_title),
        leading = {
          HeaderButton(R.drawable.ic_lucide_chevron_left, stringResource(R.string.settings_back), onClick = onBack)
        },
        trailing = {
          HeaderButton(R.drawable.ic_lucide_plus, stringResource(R.string.schedules_add), onClick = onAdd)
        },
      )
      if (hydrated || jobs.isNotEmpty()) {
        SchedulesBody(jobs, folders, health, nowMillis, exactTiming, actions)
      }
    }
    SnackbarStack(
      snackbar,
      Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(OopbotTokens.Spacing.s16),
    )
  }
}

@Composable
private fun SchedulesBody(
  jobs: List<ScheduledJob>,
  folders: FolderNames,
  health: ScheduleEnvironmentHealth,
  nowMillis: Long,
  exactTiming: ExactTimingControls,
  actions: ScheduleListActions,
) {
  val hasActiveJobs = jobs.any { it.enabled }
  val spacing = OopbotTokens.Spacing
  LazyColumn(
    modifier = Modifier.fillMaxSize().navigationBarsPadding(),
    contentPadding = PaddingValues(horizontal = spacing.s16, vertical = spacing.s16),
    horizontalAlignment = Alignment.CenterHorizontally,
    verticalArrangement = Arrangement.spacedBy(spacing.s12),
  ) {
    if (hasActiveJobs && health.batteryOptimized) {
      item(key = "battery-banner", contentType = "banner") {
        ContextualBanner(
          icon = R.drawable.ic_lucide_battery_charging,
          title = stringResource(R.string.schedules_battery_banner_title),
          body = stringResource(R.string.schedules_battery_banner_body),
          actionLabel = stringResource(R.string.schedules_battery_banner_action),
          onAction = actions.onOpenPermissions,
        )
      }
    }
    if (hasActiveJobs && health.isPlayTermux) {
      item(key = "play-banner", contentType = "banner") {
        ContextualBanner(
          icon = R.drawable.ic_lucide_info,
          title = stringResource(R.string.schedules_play_banner_title),
          body = stringResource(R.string.schedules_play_banner_body),
        )
      }
    }
    if (jobs.isEmpty()) {
      item(key = "empty-schedules", contentType = "empty") { EmptySchedulesView(onAdd = actions.onAdd) }
    } else {
      items(items = jobs, key = { it.id }, contentType = { "schedule" }) { job ->
        ScheduleJobCard(
          job = job,
          workspaceName = folders.name(job.cwd),
          nowMillis = nowMillis,
          onOpenRuns = { actions.onOpenRuns(job.id) },
          onEdit = { actions.onEdit(job.id) },
          onToggle = { enabled -> actions.onToggle(job, enabled) },
          onRunNow = { actions.onRunNow(job) },
        )
      }
    }
    item(key = "exact-timing", contentType = "exact-timing") { ExactTimingSection(controls = exactTiming) }
  }
}

@Composable
private fun EmptySchedulesView(onAdd: () -> Unit) {
  val colors = oopbotColors
  val spacing = OopbotTokens.Spacing
  Column(
    modifier = SettingsItemWidth
      .clip(RoundedCornerShape(OopbotTokens.Radius.xl))
      .background(colors.surface1)
      .padding(spacing.s24),
    horizontalAlignment = Alignment.CenterHorizontally,
    verticalArrangement = Arrangement.spacedBy(spacing.s12),
  ) {
    Box(
      modifier = Modifier.size(48.dp).clip(CircleShape).background(colors.surface2),
      contentAlignment = Alignment.Center,
    ) {
      LucideIcon(icon = R.drawable.ic_lucide_bell, contentDescription = null, tint = colors.foregroundMuted)
    }
    Text(
      text = stringResource(R.string.schedules_empty_title),
      color = colors.foreground,
      fontSize = OopbotTokens.FontSize.lg,
      fontWeight = FontWeight.SemiBold,
    )
    Text(
      text = stringResource(R.string.schedules_empty_body),
      color = colors.foregroundMuted,
      fontSize = OopbotTokens.FontSize.sm,
    )
    Spacer(modifier = Modifier.height(spacing.s4))
    SmallButton(label = stringResource(R.string.schedules_add), onClick = onAdd)
  }
}

@Composable
private fun ContextualBanner(
  icon: Int,
  title: String,
  body: String,
  actionLabel: String? = null,
  onAction: (() -> Unit)? = null,
) {
  val colors = oopbotColors
  val spacing = OopbotTokens.Spacing
  Row(
    modifier = SettingsItemWidth
      .clip(RoundedCornerShape(OopbotTokens.Radius.xl))
      .background(colors.surface1)
      .padding(spacing.s16),
    horizontalArrangement = Arrangement.spacedBy(spacing.s12),
    verticalAlignment = Alignment.Top,
  ) {
    LucideIcon(
      icon = icon,
      contentDescription = null,
      modifier = Modifier.padding(top = spacing.s2),
      tint = colors.accent,
    )
    Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(spacing.s4)) {
      Text(
        text = title,
        color = colors.foreground,
        fontSize = OopbotTokens.FontSize.base,
        fontWeight = FontWeight.SemiBold,
      )
      Text(text = body, color = colors.foregroundMuted, fontSize = OopbotTokens.FontSize.sm)
      if (actionLabel != null && onAction != null) {
        Box(modifier = Modifier.padding(top = spacing.s4)) {
          SmallButton(label = actionLabel, onClick = onAction)
        }
      }
    }
  }
}

@Composable
private fun ScheduleJobCard(
  job: ScheduledJob,
  workspaceName: String,
  nowMillis: Long,
  onOpenRuns: () -> Unit,
  onEdit: () -> Unit,
  onToggle: (Boolean) -> Unit,
  onRunNow: () -> Unit,
) {
  val context = LocalContext.current
  val colors = oopbotColors
  val spacing = OopbotTokens.Spacing
  val zone = ZoneId.systemDefault()
  val specSummary = ScheduleFormat.formatSpec(job.spec, context.resources, nowMillis, zone)
  val nextLabel = if (job.enabled && job.nextRunAt != null) {
    stringResource(R.string.schedules_next_short, ScheduleFormat.formatTimestamp(job.nextRunAt, nowMillis, zone))
  } else {
    stringResource(R.string.schedules_paused)
  }

  Column(
    modifier = SettingsItemWidth
      .clip(RoundedCornerShape(OopbotTokens.Radius.xl))
      .background(colors.surface1)
      .clickable(onClick = onOpenRuns)
      .padding(spacing.s16),
    verticalArrangement = Arrangement.spacedBy(spacing.s8),
  ) {
    Row(
      modifier = Modifier.fillMaxWidth(),
      verticalAlignment = Alignment.CenterVertically,
      horizontalArrangement = Arrangement.spacedBy(spacing.s12),
    ) {
      Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(spacing.s2)) {
        Text(
          text = job.name,
          color = colors.foreground,
          fontSize = OopbotTokens.FontSize.base,
          fontWeight = FontWeight.SemiBold,
          maxLines = 1,
          overflow = TextOverflow.Ellipsis,
        )
        Text(
          text = specSummary + stringResource(R.string.separator_dot) + workspaceName,
          color = colors.foregroundMuted,
          fontSize = OopbotTokens.FontSize.sm,
          maxLines = 1,
          overflow = TextOverflow.Ellipsis,
        )
      }
      SettingsSwitch(checked = job.enabled, onCheckedChange = onToggle)
    }
    ScheduleJobCardFooter(job = job, nextLabel = nextLabel, onRunNow = onRunNow, onEdit = onEdit)
  }
}

@Composable
private fun ScheduleJobCardFooter(job: ScheduledJob, nextLabel: String, onRunNow: () -> Unit, onEdit: () -> Unit) {
  val colors = oopbotColors
  val canRunNow = !(job.lastStatus == ScheduleRunStatus.Running && job.overlapPolicy == OverlapPolicy.Skip)
  Row(
    modifier = Modifier.fillMaxWidth(),
    verticalAlignment = Alignment.CenterVertically,
    horizontalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s8),
  ) {
    ScheduleStatusChip(status = job.lastStatus)
    Text(
      text = nextLabel,
      modifier = Modifier.weight(1f),
      color = colors.foregroundMuted,
      fontSize = OopbotTokens.FontSize.meta,
      maxLines = 1,
      overflow = TextOverflow.Ellipsis,
    )
    SmallButton(label = stringResource(R.string.schedules_run_now), onClick = onRunNow, enabled = canRunNow)
    RoundIconButton(
      icon = R.drawable.ic_lucide_pencil,
      contentDescription = stringResource(R.string.schedules_edit),
      onClick = onEdit,
      modifier = Modifier.size(32.dp),
      background = colors.surface2,
      tint = colors.foreground,
    )
  }
}

@Composable
internal fun ScheduleStatusChip(status: ScheduleRunStatus) {
  val colors = oopbotColors
  val spacing = OopbotTokens.Spacing
  val (tint, bg) = when (status) {
    ScheduleRunStatus.Running -> colors.accent to colors.surface2

    ScheduleRunStatus.Succeeded -> colors.accent to colors.surface2

    ScheduleRunStatus.Failed, ScheduleRunStatus.TimedOut -> colors.destructive to colors.dangerSoft

    ScheduleRunStatus.Never, ScheduleRunStatus.Skipped, ScheduleRunStatus.Missed ->
      colors.foregroundMuted to colors.surface2
  }
  Row(
    modifier = Modifier
      .clip(CircleShape)
      .background(bg)
      .padding(horizontal = spacing.s8, vertical = spacing.s2),
    verticalAlignment = Alignment.CenterVertically,
    horizontalArrangement = Arrangement.spacedBy(spacing.s4),
  ) {
    if (status == ScheduleRunStatus.Running) {
      SimmeringPot(tint = tint)
    }
    Text(
      text = stringResource(ScheduleFormat.statusLabelRes(status)),
      color = tint,
      fontSize = OopbotTokens.FontSize.meta,
      fontWeight = FontWeight.Medium,
      maxLines = 1,
    )
  }
}

/** Wall-clock millis updated once per minute boundary so relative schedule times and Once expiry stay fresh. */
@Composable
internal fun rememberMinuteClockMillis(): Long {
  val now by produceState(initialValue = System.currentTimeMillis()) {
    while (true) {
      val current = System.currentTimeMillis()
      value = current
      delay(MINUTE_MILLIS - (current % MINUTE_MILLIS))
    }
  }
  return now
}

internal suspend fun toggleScheduleEnabled(
  context: Context,
  graph: AppGraph,
  snackbar: SnackbarStackState,
  job: ScheduledJob,
  enabled: Boolean,
  onEdit: (String) -> Unit,
) {
  val result = graph.scope.async(Dispatchers.IO) {
    try {
      Result.success(graph.scheduleRepository.setEnabled(job.id, enabled))
    } catch (error: OopbotSqlException) {
      Result.failure(error)
    }
  }.await()
  if (result.isFailure) {
    snackbar.show(context.getString(R.string.schedules_action_failed))
    return
  }
  val updated = result.getOrNull()
  if (enabled && updated != null && !updated.enabled) {
    val openEditor = snackbar.show(
      message = context.getString(R.string.schedules_once_past_hint),
      actionLabel = context.getString(R.string.schedules_once_past_action),
    )
    if (openEditor) onEdit(job.id)
  }
}

internal suspend fun runScheduleNow(
  context: Context,
  graph: AppGraph,
  snackbar: SnackbarStackState,
  job: ScheduledJob,
) {
  val message = when (graph.scheduleRunner.runNow(job.id)) {
    RunNowOutcome.Started -> context.getString(R.string.schedules_run_started, job.name)
    RunNowOutcome.Queued -> context.getString(R.string.schedules_run_queued, job.name)
    RunNowOutcome.Skipped -> context.getString(R.string.schedules_run_already_running, job.name)
    RunNowOutcome.NotFound -> context.getString(R.string.schedules_run_not_found)
  }
  snackbar.show(message)
}

@Composable
private fun rememberEnvironmentHealth(context: Context, alarmScheduler: AlarmScheduler): ScheduleEnvironmentHealth {
  val settled = LocalTransitionSettled.current
  val lifecycle = LocalLifecycleOwner.current.lifecycle
  val initialCanExact = remember(alarmScheduler) { alarmScheduler.canScheduleExactAlarms() }
  var resumeTick by remember { mutableIntStateOf(0) }
  DisposableEffect(lifecycle) {
    val observer = LifecycleEventObserver { _, event ->
      if (event == Lifecycle.Event.ON_RESUME) resumeTick++
    }
    lifecycle.addObserver(observer)
    onDispose { lifecycle.removeObserver(observer) }
  }
  val initial = remember(initialCanExact) { ScheduleEnvironmentHealth(canScheduleExact = initialCanExact) }
  val state by produceState(initial, context, alarmScheduler, settled, resumeTick) {
    if (!settled) return@produceState
    value = withContext(Dispatchers.IO) {
      val power = context.getSystemService(PowerManager::class.java)
      val appExempt = power.isIgnoringBatteryOptimizations(context.packageName)
      val termuxStatus = TermuxInstall.status(context)
      val termuxExempt = TermuxInstall.termuxBackgroundAllowed(context)
      ScheduleEnvironmentHealth(
        batteryOptimized = !appExempt || !termuxExempt,
        isPlayTermux = termuxStatus.isPlay,
        canScheduleExact = alarmScheduler.canScheduleExactAlarms(),
      )
    }
  }
  return state
}
