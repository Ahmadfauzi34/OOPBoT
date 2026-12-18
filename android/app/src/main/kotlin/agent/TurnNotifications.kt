package app.oopbot.agent

import android.app.Application
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.content.pm.ApplicationInfo
import androidx.annotation.MainThread
import androidx.core.app.NotificationCompat
import app.oopbot.R
import app.oopbot.core.model.FolderDisplay
import app.oopbot.core.model.InboxReason
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/**
 * Tells the user a chat's work ended while the chat was off screen: in the [inbox] always, and while OOPBoT is in the
 * background also as a heads-up notification naming the chat, its project and model, and the last run's reply. Work
 * ends once the run and the background tasks it waits on are over, so a run that leaves tasks running isn't announced.
 * Tapping the notification opens that chat. A chat whose session file engine hasn't named yet still alerts, under
 * the process's own tag; once the file is named, its inbox entry is added and a heads-up still showing is posted
 * again under the session file's tag, without alerting again, so its tap opens the chat. Main thread only; [scope]
 * is the main-thread scope the naming wait runs on.
 */
internal class TurnNotifications(
  application: Application,
  private val visibility: AppVisibility,
  private val inbox: ChatInbox,
  private val scope: CoroutineScope,
  private val names: () -> FolderDisplay,
) {
  private val context: Context = application
  private val strictMainThread =
    application.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0
  private val manager = context.getSystemService(NotificationManager::class.java)

  /** By chat, work that ended before engine named its session file, and the wait for that naming. */
  private val unnamed = UnnamedTurns<AgentProcess, UnnamedTurn>(scope)

  init {
    // A channel's importance is fixed once created, so the high-importance channel has a new id.
    manager.deleteNotificationChannel(LEGACY_CHANNEL)
    manager.createNotificationChannel(
      NotificationChannel(
        CHANNEL,
        context.getString(R.string.turn_notification_channel),
        NotificationManager.IMPORTANCE_HIGH,
      ),
    )
  }

  /** Tells of [process]'s result, replacing the chat's earlier one. */
  @MainThread
  fun workEnded(process: AgentProcess) {
    checkMainThread("TurnNotifications", strictMainThread)
    val processState = process.state.value
    val text = (processState as? AgentProcessState.Failed)?.message ?: lastReply(process.timeline.state.value.items)
    val reason = when (processState) {
      is AgentProcessState.Exited -> InboxReason.Exited
      is AgentProcessState.Failed -> InboxReason.Failed
      else -> InboxReason.Finished
    }
    ChatNotification.inboxEntry(process, reason, text)?.let(inbox::add)
    val postedTag = if (visibility.onScreen.value) {
      null
    } else {
      ChatNotification.tag(process).also { tag ->
        manager.notify(tag, NOTIFICATION_ID, notification(process, reason, text, alertAgain = true))
      }
    }
    if (process.sessionFile.value == null) {
      // An earlier heads-up may still be showing under its tag; a later on-screen ending must not orphan it.
      holdUntilNamed(process, reason, text, postedTag ?: unnamed.held(process)?.postedTag)
    }
  }

  /**
   * Holds [process]'s ended work until engine names its session file, then adds the inbox entry it couldn't have
   * and reposts a heads-up still showing under [postedTag] — null when none was posted — under the file's tag.
   * A chat engine never names keeps its entry only until its process closes ([processClosed] drops it and its
   * wait): a closed process will never be named, so holding it would pin the whole process for the app's life.
   */
  private fun holdUntilNamed(process: AgentProcess, reason: InboxReason, text: String?, postedTag: String?) {
    unnamed.hold(process, process.sessionFile, UnnamedTurn(reason, text, postedTag)) { held ->
      ChatNotification.inboxEntry(process, held.reason, held.text)?.let(inbox::add)
      val oldTag = held.postedTag ?: return@hold
      // Posting again would bring back a notification the user swiped away.
      if (manager.activeNotifications.none { it.tag == oldTag && it.id == NOTIFICATION_ID }) return@hold
      manager.cancel(oldTag, NOTIFICATION_ID)
      manager.notify(
        ChatNotification.tag(process),
        NOTIFICATION_ID,
        notification(process, held.reason, held.text, alertAgain = false),
      )
    }
  }

  /** [process] closed for good: its held unnamed turn and naming wait go with it. */
  @MainThread
  fun processClosed(process: AgentProcess) {
    checkMainThread("TurnNotifications", strictMainThread)
    unnamed.drop(process)
  }

  /** [process]'s ended-work notification; posted again over one still showing, it only alerts when [alertAgain]. */
  private fun notification(
    process: AgentProcess,
    reason: InboxReason,
    text: String?,
    alertAgain: Boolean,
  ): Notification {
    val outcome = context.getString(
      when (reason) {
        InboxReason.Exited -> R.string.turn_notification_exited
        InboxReason.Failed -> R.string.turn_notification_failed
        else -> R.string.turn_notification_finished
      },
    )
    return ChatNotification.builder(context, CHANNEL, process, names())
      .setContentTitle(ChatNotification.title(context, process, outcome))
      .setContentText(text)
      .setStyle(NotificationCompat.BigTextStyle().bigText(text))
      // onlyAlertOnce quiets a repost under the same tag; a repost under the session file's new tag is a new
      // notification to Android, so silence is what keeps it from alerting a second time.
      .setOnlyAlertOnce(!alertAgain)
      .setSilent(!alertAgain)
      .build()
  }

  /** The run's last reply or error, looking back no further than the user's message that started it. */
  private fun lastReply(items: List<TimelineItem>): String? {
    for (item in items.asReversed()) {
      when (item) {
        is TimelineItem.AssistantText -> if (item.markdown.isNotBlank()) return item.markdown
        is TimelineItem.Error -> return item.cause.text(context.resources)
        is TimelineItem.User -> return null
        else -> Unit
      }
    }
    return null
  }

  /** Work that ended unnamed: how it ended, what to tell, and the tag its heads-up went out under. */
  private class UnnamedTurn(val reason: InboxReason, val text: String?, val postedTag: String?)

  companion object {
    private const val CHANNEL = "finished_chats"
    private const val LEGACY_CHANNEL = "turns"
    private const val NOTIFICATION_ID = 2
  }
}

/**
 * Held turns by process, each with its wait for the session file to be named. Holding replaces any earlier
 * turn for the process; naming delivers the held turn once; [drop] — the process closed — removes the turn
 * and cancels its wait, so a chat engine never names retains nothing past its process's life.
 */
internal class UnnamedTurns<P, T>(private val scope: CoroutineScope) {
  private class Held<T>(val turn: T, val wait: Job)

  private val held = HashMap<P, Held<T>>()

  fun held(process: P): T? = held[process]?.turn

  fun hold(process: P, sessionFile: StateFlow<String?>, turn: T, onNamed: (T) -> Unit) {
    drop(process)
    val wait = scope.launch {
      sessionFile.first { it != null }
      val named = held.remove(process) ?: return@launch
      onNamed(named.turn)
    }
    held[process] = Held(turn, wait)
  }

  fun drop(process: P) {
    held.remove(process)?.wait?.cancel()
  }
}
