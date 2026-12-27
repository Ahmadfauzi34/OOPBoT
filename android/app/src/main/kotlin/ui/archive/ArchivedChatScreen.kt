package app.oopbot.ui.archive

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.oopbot.R
import app.oopbot.agent.AgentProcessState
import app.oopbot.agent.ChatTimeline
import app.oopbot.agent.TimelineState
import app.oopbot.app.appGraph
import app.oopbot.core.model.ChatLocation
import app.oopbot.data.archivedMarksContain
import app.oopbot.data.sameSessionPath
import app.oopbot.host.HostRejected
import app.oopbot.host.SessionInfo
import app.oopbot.ui.LocalTransitionSettled
import app.oopbot.ui.ShellActions
import app.oopbot.ui.chat.ChatStream
import app.oopbot.ui.chat.ChatView
import app.oopbot.ui.chat.StreamSubagents
import app.oopbot.ui.chat.ToolCallSheet
import app.oopbot.ui.chat.TurnStatus
import app.oopbot.ui.components.HeaderBar
import app.oopbot.ui.components.HeaderButton
import app.oopbot.ui.components.LucideIcon
import app.oopbot.ui.components.PillButton
import app.oopbot.ui.components.SimmeringPot
import app.oopbot.ui.components.SnackbarStack
import app.oopbot.ui.components.SnackbarStackState
import app.oopbot.ui.sidebar.rememberFolderNames
import app.oopbot.ui.subagents.ChatSubagents
import app.oopbot.ui.theme.OopbotTokens
import app.oopbot.ui.theme.oopbotColors
import app.oopbot.ui.workspace.sessionTitle
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONException

private sealed interface Transcript {
  data object Loading : Transcript

  data class Loaded(val state: TimelineState) : Transcript

  data class Failed(val message: String) : Transcript
}

/**
 * The archived chat in session file [path], read from its file without starting the engine: the chat's stream with no
 * composer. Restore takes it out of the archive and reopens it as a live chat through [onRestored]; Delete removes
 * its file. A subagent's tool row opens the subagent through [onOpenSubagent], with its tool call's id. Leaves on its
 * own once the chat is no longer archived.
 */
@Composable
internal fun ArchivedChatScreen(
  path: String,
  actions: ShellActions,
  onBack: () -> Unit,
  onRestored: (ChatLocation) -> Unit,
  onOpenSubagent: (toolCallId: String) -> Unit,
) {
  val graph = LocalContext.current.appGraph
  val archived by graph.sessionArchive.archived.collectAsStateWithLifecycle()
  val marks by graph.preferences.archivedSessions.collectAsStateWithLifecycle()
  val session = archived.firstOrNull { sameSessionPath(it.session.path, path) }?.session
  val genericError = stringResource(R.string.shell_error_generic)
  val snackbar = remember { SnackbarStackState() }
  val scope = rememberCoroutineScope()
  var attempt by remember { mutableIntStateOf(0) }
  val transcript by rememberTranscript(path, attempt)
  var toolKey by remember { mutableStateOf<String?>(null) }
  var confirmingDelete by remember { mutableStateOf(false) }
  var busy by remember { mutableStateOf(false) }
  LaunchedEffect(marks) { if (!archivedMarksContain(marks, path)) onBack() }
  Column(modifier = Modifier.fillMaxSize().background(oopbotColors.surface0)) {
    TranscriptHeader(session, deleteEnabled = !busy, onBack, onDelete = { confirmingDelete = true })
    Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
      TranscriptBody(
        transcript,
        onRetry = { attempt += 1 },
        onOpenTool = { toolKey = it },
        onOpenSubagent = onOpenSubagent,
      )
      SnackbarStack(snackbar, Modifier.align(Alignment.BottomCenter).padding(OopbotTokens.Spacing.s16))
    }
    ReadOnlyBar(
      session = session,
      enabled = !busy,
      onRestore = {
        val restored = session?.let { actions.restore(listOf(it)) }.orEmpty()
        restored.firstOrNull()?.let { onRestored(ChatLocation(it.cwd, it.path)) }
      },
    )
  }
  val tool = toolKey?.let { key -> (transcript as? Transcript.Loaded)?.state?.items?.firstOrNull { it.key == key } }
  // A transcript is settled history, so no tool call has arguments still streaming.
  tool?.let { ToolCallSheet(it, streamingArguments = { null }, onDismiss = { toolKey = null }) }
  if (confirmingDelete) {
    DeleteDialog(
      count = 1,
      onConfirm = {
        confirmingDelete = false
        busy = true
        // The delete outlives this screen, which leaves once the archive no longer holds the chat.
        val result = graph.scope.async { actions.deleteArchived(listOf(path)) }
        scope.launch {
          val failure = result.await() ?: return@launch
          busy = false
          snackbar.show(failure.ifBlank { genericError })
        }
      },
      onDismiss = { confirmingDelete = false },
      subagents = session?.subagents ?: 0,
    )
  }
}

/** The chat's messages from its session file; a new [attempt] reads them again. */
@Composable
private fun rememberTranscript(path: String, attempt: Int): State<Transcript> {
  val repository = LocalContext.current.appGraph.sessionRepository
  val failedToLoad = stringResource(R.string.archive_transcript_failed)
  val settled by rememberUpdatedState(LocalTransitionSettled.current)
  return produceState<Transcript>(Transcript.Loading, path, attempt) {
    value = Transcript.Loading
    val loaded = try {
      val timeline = ChatTimeline()
      val messages = repository.messages(path)
      val saved = withContext(Dispatchers.IO) { repository.notices.load(path) }
      timeline.restoreNotices { saved }
      // Off the main thread: a long history takes a while to turn into rows.
      val state = withContext(Dispatchers.Default) {
        timeline.seed(messages)
        timeline.state.value.withStream()
      }
      Transcript.Loaded(state)
    } catch (error: IOException) {
      Transcript.Failed(error.message ?: failedToLoad)
    } catch (error: HostRejected) {
      Transcript.Failed(error.error)
    } catch (_: JSONException) {
      Transcript.Failed(failedToLoad)
    }
    snapshotFlow { settled }.first { it }
    value = loaded
  }
}

/** Back, the chat's title over its folder (on its host, for a remote one), and Delete. */
@Composable
private fun TranscriptHeader(session: SessionInfo?, deleteEnabled: Boolean, onBack: () -> Unit, onDelete: () -> Unit) {
  val names = rememberFolderNames()
  HeaderBar(
    title = session?.let { sessionTitle(it) } ?: stringResource(R.string.archive_title),
    folder = session?.let { names.path(it.cwd) },
    folderIcon = if (session != null && names.isRemote(session.cwd)) {
      R.drawable.ic_lucide_server
    } else {
      R.drawable.ic_lucide_folder
    },
    leading = {
      HeaderButton(
        icon = R.drawable.ic_lucide_chevron_left,
        contentDescription = stringResource(R.string.archive_back),
        onClick = onBack,
      )
    },
    trailing = {
      HeaderButton(
        icon = R.drawable.ic_lucide_trash_2,
        contentDescription = stringResource(R.string.archive_delete),
        onClick = onDelete,
        enabled = deleteEnabled,
        tint = oopbotColors.destructive,
      )
    },
  )
}

@Composable
private fun TranscriptBody(
  transcript: Transcript,
  onRetry: () -> Unit,
  onOpenTool: (String) -> Unit,
  onOpenSubagent: (String) -> Unit,
) {
  val colors = oopbotColors
  when (transcript) {
    Transcript.Loading -> Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { SimmeringPot() }

    is Transcript.Failed -> Column(
      modifier = Modifier.fillMaxSize().padding(OopbotTokens.Spacing.s24),
      verticalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s8, Alignment.CenterVertically),
      horizontalAlignment = Alignment.CenterHorizontally,
    ) {
      Text(text = transcript.message, color = colors.foregroundMuted, fontSize = OopbotTokens.FontSize.base)
      PillButton(label = stringResource(R.string.archive_retry), onClick = onRetry)
    }

    is Transcript.Loaded -> {
      if (transcript.state.items.isEmpty()) {
        Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
          Text(
            text = stringResource(R.string.archive_transcript_empty),
            color = colors.foregroundMuted,
            fontSize = OopbotTokens.FontSize.base,
          )
        }
        return
      }
      ChatStream(
        timeline = transcript.state,
        processState = AgentProcessState.Ready,
        view = remember { ChatView() },
        onOpenTool = onOpenTool,
        onOpenProviders = {},
        onOpenOnboarding = {},
        onRestart = {},
        lastTurn = TurnStatus.None,
        // No engine runs an archived chat, so every subagent it shows has finished, or was interrupted.
        subagents = remember(onOpenSubagent) { StreamSubagents(ChatSubagents.None, onOpenSubagent) },
      )
    }
  }
}

/**
 * In place of the composer: a card saying the chat is archived and read only, with Restore unless its folder is
 * gone.
 */
@Composable
private fun ReadOnlyBar(session: SessionInfo?, enabled: Boolean, onRestore: () -> Unit) {
  val colors = oopbotColors
  val restorable = session?.cwdExists == true
  Row(
    modifier = Modifier
      .fillMaxWidth()
      .background(colors.surface0)
      .navigationBarsPadding()
      .padding(horizontal = OopbotTokens.Spacing.s12, vertical = OopbotTokens.Spacing.s8)
      .clip(RoundedCornerShape(OopbotTokens.Radius.xxl))
      .background(colors.surface1)
      .padding(start = OopbotTokens.Spacing.s12, end = OopbotTokens.Spacing.s8, top = 10.dp, bottom = 10.dp),
    verticalAlignment = Alignment.CenterVertically,
    horizontalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s12),
  ) {
    Box(
      modifier = Modifier.size(32.dp).clip(CircleShape).background(colors.surface2),
      contentAlignment = Alignment.Center,
    ) {
      LucideIcon(icon = R.drawable.ic_lucide_archive, contentDescription = null, tint = colors.foregroundMuted)
    }
    Text(
      text = stringResource(
        if (session != null && !restorable) R.string.archive_read_only_missing else R.string.archive_read_only,
      ),
      modifier = Modifier.weight(1f),
      color = if (session != null && !restorable) colors.destructive else colors.foregroundMuted,
      fontSize = OopbotTokens.FontSize.meta,
    )
    PillButton(
      label = stringResource(R.string.archive_restore),
      onClick = onRestore,
      enabled = enabled && restorable,
      icon = R.drawable.ic_lucide_archive_restore,
    )
  }
}
