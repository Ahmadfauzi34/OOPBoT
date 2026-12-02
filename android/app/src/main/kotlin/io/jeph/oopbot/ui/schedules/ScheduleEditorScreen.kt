package io.jeph.oopbot.ui.schedules

import android.content.Context
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.jeph.oopbot.R
import io.jeph.oopbot.app.AppGraph
import io.jeph.oopbot.app.appGraph
import io.jeph.oopbot.core.model.ScheduledJob
import io.jeph.oopbot.data.OopbotSqlException
import io.jeph.oopbot.ui.chat.ConfirmDialog
import io.jeph.oopbot.ui.components.LucideIcon
import io.jeph.oopbot.ui.components.SnackbarStackState
import io.jeph.oopbot.ui.settings.SectionLabel
import io.jeph.oopbot.ui.settings.SettingsCaption
import io.jeph.oopbot.ui.settings.SettingsPage
import io.jeph.oopbot.ui.settings.SettingsRow
import io.jeph.oopbot.ui.settings.SettingsSaveButton
import io.jeph.oopbot.ui.settings.SettingsSection
import io.jeph.oopbot.ui.sidebar.FolderNames
import io.jeph.oopbot.ui.sidebar.rememberFolderNames
import io.jeph.oopbot.ui.theme.OopbotTokens
import io.jeph.oopbot.ui.theme.oopbotColors
import java.time.DateTimeException
import java.time.ZoneId
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.launch

/** Create (`jobId == null`) or edit (`jobId != null`) a persistent [ScheduledJob]. */
@Composable
internal fun ScheduleEditorScreen(jobId: String?, onBack: () -> Unit, onSaved: () -> Unit, onDeleted: () -> Unit) {
  val context = LocalContext.current
  val graph = context.appGraph
  val workspaces by graph.preferences.workspaces.collectAsStateWithLifecycle()
  val folders = rememberFolderNames()
  val snackbar = remember { SnackbarStackState() }
  val scope = rememberCoroutineScope()
  val zoneId = ZoneId.systemDefault()
  val state = rememberScheduleEditorState(jobId, workspaces.firstOrNull().orEmpty(), graph)
  val title = stringResource(
    if (jobId == null) R.string.schedule_editor_new_title else R.string.schedule_editor_edit_title,
  )
  val nowMillis = rememberMinuteClockMillis()
  val canSave = !state.saving && !state.deleting && state.draft.validate(nowMillis, zoneId) == null

  SettingsPage(title = title, onBack = onBack, snackbar = snackbar) {
    if (!state.hydrated) return@SettingsPage
    if (state.missingJob) {
      SettingsCaption(text = stringResource(R.string.schedule_runs_missing))
      return@SettingsPage
    }
    ScheduleEditorBody(state.draft, workspaces, folders, nowMillis, zoneId, state.saveError) { updated ->
      state.draft = updated
      state.saveError = null
    }
    SettingsSaveButton(
      label = stringResource(R.string.schedule_editor_save),
      saving = state.saving,
      enabled = canSave,
      onClick = { scope.launch { state.save(context, graph, snackbar, zoneId, onSaved, onDeleted) } },
    )
    if (state.existingJob != null) {
      DeleteScheduleRow(
        enabled = !state.saving && !state.deleting,
        onDelete = { state.confirmDelete = true },
      )
    }
  }

  val targetToDelete = state.existingJob
  if (state.confirmDelete && targetToDelete != null) {
    DeleteScheduleDialog(
      job = targetToDelete,
      onConfirm = {
        state.confirmDelete = false
        scope.launch { state.delete(context, graph, snackbar, onDeleted) }
      },
      onDismiss = { state.confirmDelete = false },
    )
  }
}

@Stable
private class ScheduleEditorState(
  private val draftState: MutableState<ScheduleDraft>,
  private val draftSeededState: MutableState<Boolean>,
  initiallyHydrated: Boolean,
) {
  var existingJob by mutableStateOf<ScheduledJob?>(null)
  var missingJob by mutableStateOf(false)
  var hydrated by mutableStateOf(initiallyHydrated)
  var saving by mutableStateOf(false)
  var deleting by mutableStateOf(false)
  var confirmDelete by mutableStateOf(false)
  var saveError by mutableStateOf<String?>(null)

  var draft: ScheduleDraft
    get() = draftState.value
    set(value) {
      draftState.value = value
    }

  var draftSeeded: Boolean
    get() = draftSeededState.value
    set(value) {
      draftSeededState.value = value
    }

  suspend fun save(
    context: Context,
    graph: AppGraph,
    snackbar: SnackbarStackState,
    zoneId: ZoneId,
    onSaved: () -> Unit,
    onDeleted: () -> Unit,
  ) {
    if (saving || deleting) return
    val currentNow = System.currentTimeMillis()
    val error = draft.validate(currentNow, zoneId)
    if (error != null) {
      saveError = formatDraftError(context, error)
      return
    }
    saving = true
    saveError = null
    val fallbackError = context.getString(R.string.schedule_editor_save_failed)
    when (val outcome = persistDraft(graph, existingJob, draft, currentNow, zoneId, fallbackError)) {
      PersistOutcome.Saved -> onSaved()

      PersistOutcome.AlreadyDeleted -> {
        snackbar.show(context.getString(R.string.schedules_deleted_notice))
        onDeleted()
      }

      is PersistOutcome.Failed -> {
        saveError = outcome.message
        saving = false
      }
    }
  }

  suspend fun delete(context: Context, graph: AppGraph, snackbar: SnackbarStackState, onDeleted: () -> Unit) {
    val jobId = existingJob?.id ?: return
    if (saving || deleting) return
    deleting = true
    val deleted = graph.scope.async(Dispatchers.IO) {
      try {
        graph.scheduleRepository.deleteJob(jobId)
        true
      } catch (_: OopbotSqlException) {
        false
      }
    }.await()
    if (deleted) {
      onDeleted()
    } else {
      deleting = false
      snackbar.show(context.getString(R.string.schedules_action_failed))
    }
  }
}

@Composable
private fun rememberScheduleEditorState(jobId: String?, defaultCwd: String, graph: AppGraph): ScheduleEditorState {
  val draftState = rememberSaveable(jobId, stateSaver = ScheduleDraft.Saver) {
    mutableStateOf(ScheduleDraft.empty(defaultCwd, System.currentTimeMillis()))
  }
  val draftSeededState = rememberSaveable(jobId) { mutableStateOf(jobId == null) }
  val state = remember(jobId) {
    ScheduleEditorState(draftState, draftSeededState, initiallyHydrated = jobId == null)
  }
  LaunchedEffect(jobId) {
    if (jobId == null) return@LaunchedEffect
    val loaded = loadEditableJob(graph, jobId)
    if (loaded == null) {
      state.missingJob = true
    } else {
      state.existingJob = loaded.first
      // Preserve unsaved user edits restored via rememberSaveable after rotation/config change.
      if (!state.draftSeeded) {
        state.draft = loaded.second
        state.draftSeeded = true
      }
    }
    state.hydrated = true
  }
  return state
}

private suspend fun loadEditableJob(graph: AppGraph, jobId: String): Pair<ScheduledJob, ScheduleDraft>? {
  graph.scheduleRepository.ensureInitialized()
  val loaded = graph.scheduleRepository.getJob(jobId) ?: return null
  val latestSession = if (loaded.sessionPath == null) {
    val runPaths = graph.scheduleRepository.listRuns(jobId).mapNotNull { it.sessionPath }
    val sessionCwdByPath = graph.sessionRepository.sessions.value.associate { it.path to it.cwd }
    ScheduleDraft.resolveReusableSession(loaded.cwd, runPaths, sessionCwdByPath)
  } else {
    null
  }
  val draft = ScheduleDraft.fromJob(
    job = loaded,
    nowMillis = System.currentTimeMillis(),
    latestRunSessionPath = latestSession,
  )
  return loaded to draft
}

@Composable
private fun DeleteScheduleDialog(job: ScheduledJob, onConfirm: () -> Unit, onDismiss: () -> Unit) {
  ConfirmDialog(
    title = stringResource(R.string.schedule_editor_delete_title),
    text = stringResource(R.string.schedule_editor_delete_body, job.name),
    confirmLabel = stringResource(R.string.schedule_editor_delete_confirm),
    destructive = true,
    onConfirm = onConfirm,
    onDismiss = onDismiss,
  )
}

@Composable
private fun ScheduleEditorBody(
  draft: ScheduleDraft,
  workspaces: List<String>,
  folders: FolderNames,
  nowMillis: Long,
  zoneId: ZoneId,
  saveError: String?,
  onChange: (ScheduleDraft) -> Unit,
) {
  SectionLabel(stringResource(R.string.schedule_editor_section_task))
  TaskEditorSection(draft = draft, workspaces = workspaces, folders = folders, onChange = onChange)
  Spacer(modifier = Modifier.height(OopbotTokens.Spacing.s8))
  SectionLabel(stringResource(R.string.schedule_editor_section_when))
  RecurrenceEditorSection(draft = draft, nowMillis = nowMillis, zoneId = zoneId, onChange = onChange)
  Spacer(modifier = Modifier.height(OopbotTokens.Spacing.s8))
  AdvancedEditorSection(draft = draft, onChange = onChange)
  if (saveError != null) {
    SettingsCaption(text = saveError, color = oopbotColors.destructive)
  }
  Spacer(modifier = Modifier.height(OopbotTokens.Spacing.s8))
}

@Composable
private fun DeleteScheduleRow(enabled: Boolean, onDelete: () -> Unit) {
  SettingsSection(title = null) {
    SettingsRow(
      title = stringResource(R.string.schedule_editor_delete),
      titleColor = if (enabled) oopbotColors.destructive else oopbotColors.foregroundMuted,
      onClick = if (enabled) onDelete else null,
      leading = {
        LucideIcon(
          icon = R.drawable.ic_lucide_trash_2,
          contentDescription = null,
          tint = if (enabled) oopbotColors.destructive else oopbotColors.foregroundMuted,
        )
      },
    )
  }
}

private sealed interface PersistOutcome {
  data object Saved : PersistOutcome

  data object AlreadyDeleted : PersistOutcome

  data class Failed(val message: String) : PersistOutcome
}

private suspend fun persistDraft(
  graph: AppGraph,
  existing: ScheduledJob?,
  draft: ScheduleDraft,
  nowMillis: Long,
  zoneId: ZoneId,
  fallbackError: String,
): PersistOutcome = graph.scope.async(Dispatchers.IO) {
  try {
    if (existing == null) {
      graph.scheduleRepository.createJob(draft.toNewJob(nowMillis, zoneId))
      PersistOutcome.Saved
    } else {
      val updated = graph.scheduleRepository.updateJob(draft.applyTo(existing, nowMillis, zoneId))
      if (updated == null) PersistOutcome.AlreadyDeleted else PersistOutcome.Saved
    }
  } catch (error: IllegalArgumentException) {
    PersistOutcome.Failed(error.message?.takeIf { it.isNotBlank() } ?: fallbackError)
  } catch (error: DateTimeException) {
    PersistOutcome.Failed(error.message?.takeIf { it.isNotBlank() } ?: fallbackError)
  } catch (error: OopbotSqlException) {
    PersistOutcome.Failed(error.message?.takeIf { it.isNotBlank() } ?: fallbackError)
  }
}.await()

private fun formatDraftError(context: Context, error: ScheduleDraftError): String = when (error) {
  ScheduleDraftError.NameBlank -> context.getString(R.string.schedule_error_name_blank)
  ScheduleDraftError.CwdBlank -> context.getString(R.string.schedule_error_cwd_blank)
  ScheduleDraftError.PromptBlank -> context.getString(R.string.schedule_error_prompt_blank)
  ScheduleDraftError.IntervalOutOfBounds -> context.getString(R.string.schedule_error_interval_bounds)
  is ScheduleDraftError.CronInvalid -> context.getString(R.string.schedule_error_cron_invalid, error.detail)
  ScheduleDraftError.OnceInPast -> context.getString(R.string.schedule_error_once_past)
}
