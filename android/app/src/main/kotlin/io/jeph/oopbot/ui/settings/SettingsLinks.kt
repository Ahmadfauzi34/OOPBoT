package io.jeph.oopbot.ui.settings

import androidx.compose.runtime.Immutable

/** Navigation destinations reachable from [SettingsScreen]. */
@Immutable
internal data class SettingsLinks(
  val onOpenProviders: () -> Unit,
  val onOpenRunningAgents: () -> Unit,
  val onOpenSchedules: () -> Unit,
  val onOpenPermissions: () -> Unit,
  val onOpenRemoteHosts: () -> Unit,
  val onOpenBackups: () -> Unit,
  val onOpenLicenses: () -> Unit,
)
