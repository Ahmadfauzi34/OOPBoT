package app.oopbot.ui.settings

import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.oopbot.R
import app.oopbot.app.AppGraph
import app.oopbot.host.HostClient
import app.oopbot.host.HostRejected
import app.oopbot.termux.TermuxInstall
import app.oopbot.ui.components.SimmeringPot
import app.oopbot.ui.schedules.ScheduleFormat
import app.oopbot.ui.schedules.rememberMinuteClockMillis
import app.oopbot.ui.theme.OopbotTokens
import app.oopbot.ui.theme.oopbotColors
import java.io.IOException
import java.time.ZoneId
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Termux version lookup state so Settings doesn't block composition on PackageManager IPC. */
private sealed interface TermuxVersion {
  data object Loading : TermuxVersion

  data class Loaded(val version: String?) : TermuxVersion
}

/** Outcome of the last "Reinstall OOPBoT engine" run on this screen. */
private sealed interface ReinstallOutcome {
  data class Installed(val version: String) : ReinstallOutcome

  data class Failed(val message: String) : ReinstallOutcome
}

/**
 * The agent and the Termux it runs in: their versions, the running agents page, the permissions page, and reinstalling
 * the pinned engine runtime.
 */
@Composable
internal fun AgentSection(
  graph: AppGraph,
  onOpenRunningAgents: () -> Unit,
  onOpenSchedules: () -> Unit,
  onOpenPermissions: () -> Unit,
) {
  val hostClient = graph.hostClient
  val status = rememberAgentStatus(hostClient)
  val installing by hostClient.installing.collectAsStateWithLifecycle()
  var progressLine by remember { mutableStateOf<String?>(null) }
  var outcome by remember { mutableStateOf<ReinstallOutcome?>(null) }
  val failed = stringResource(R.string.provider_failed)
  val reinstall = {
    progressLine = null
    outcome = null
    // App scope: leaving Settings must not abort a half-finished npm install.
    graph.scope.launch {
      outcome = try {
        val keepAlive = graph.keepAlive.acquire("engine install")
        val version = keepAlive.use { hostClient.ensure(reinstall = true) { line -> progressLine = line } }
        ReinstallOutcome.Installed(version)
      } catch (failure: IOException) {
        ReinstallOutcome.Failed(failure.message ?: failed)
      } catch (rejected: HostRejected) {
        ReinstallOutcome.Failed(rejected.error)
      }
    }
  }
  SettingsSection(title = stringResource(R.string.settings_section_agent)) {
    SettingsRow(title = stringResource(R.string.settings_termux), subtitle = status)
    SettingsDivider()
    SettingsRow(
      title = stringResource(R.string.settings_running_agents),
      subtitle = stringResource(R.string.settings_running_agents_summary),
      onClick = onOpenRunningAgents,
    ) {
      Chevron()
    }
    SettingsDivider()
    SchedulesLinkRow(graph = graph, onOpenSchedules = onOpenSchedules)
    SettingsDivider()
    SettingsRow(
      title = stringResource(R.string.settings_permissions),
      subtitle = stringResource(R.string.settings_permissions_summary),
      onClick = onOpenPermissions,
    ) {
      Chevron()
    }
    SettingsDivider()
    ReinstallRow(
      installing = installing,
      expectedVersion = hostClient.expectedOopbotVersion,
      progressLine = progressLine,
      outcome = outcome,
      onReinstall = { reinstall() },
    )
  }
}

@Composable
private fun SchedulesLinkRow(graph: AppGraph, onOpenSchedules: () -> Unit) {
  val context = LocalContext.current
  val jobs by graph.scheduleRepository.jobs.collectAsStateWithLifecycle()
  val nowMillis = rememberMinuteClockMillis()
  val summary = ScheduleFormat.formatSettingsSummary(
    jobs = jobs,
    resources = context.resources,
    nowMillis = nowMillis,
    zoneId = ZoneId.systemDefault(),
  )
  SettingsRow(
    title = stringResource(R.string.settings_schedules),
    subtitle = summary,
    onClick = onOpenSchedules,
  ) {
    Chevron()
  }
}

@Composable
private fun rememberAgentStatus(hostClient: HostClient): String {
  val context = LocalContext.current
  val termuxVersion by produceState<TermuxVersion>(TermuxVersion.Loading, context) {
    value = TermuxVersion.Loaded(withContext(Dispatchers.IO) { TermuxInstall.version(context) })
  }
  val hello by hostClient.lastHello.collectAsStateWithLifecycle()
  val notInstalled = stringResource(R.string.settings_termux_not_installed)
  return listOfNotNull(
    when (val current = termuxVersion) {
      TermuxVersion.Loading -> null
      is TermuxVersion.Loaded -> current.version ?: notInstalled
    },
    hello?.let { current ->
      current.oopbotVersion?.let { stringResource(R.string.settings_oopbot_version, it) }
        ?: stringResource(R.string.settings_engine_missing)
    },
  ).joinToString(stringResource(R.string.separator_dot))
}

@Composable
private fun ReinstallRow(
  installing: Boolean,
  expectedVersion: String,
  progressLine: String?,
  outcome: ReinstallOutcome?,
  onReinstall: () -> Unit,
) {
  val subtitle =
    when {
      installing -> stringResource(R.string.settings_reinstall_running, expectedVersion)
      outcome is ReinstallOutcome.Installed -> stringResource(R.string.settings_reinstall_done, outcome.version)
      else -> null
    }
  SettingsRow(
    title = stringResource(R.string.settings_reinstall_engine),
    subtitle = subtitle,
    enabled = !installing,
    onClick = onReinstall,
  ) {
    if (installing) SimmeringPot()
  }
  if (installing && progressLine != null) SettingsProgressLine(progressLine)
  if (outcome is ReinstallOutcome.Failed && !installing) {
    SettingsCaption(
      text = outcome.message,
      modifier = Modifier.padding(start = OopbotTokens.Spacing.s12, bottom = OopbotTokens.Spacing.s12),
      color = oopbotColors.destructive,
    )
  }
}
