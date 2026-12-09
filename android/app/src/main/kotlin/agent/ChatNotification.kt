package app.oopbot.agent

import android.app.Notification
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import app.oopbot.R
import app.oopbot.core.model.ChatLocation
import app.oopbot.core.model.FolderDisplay
import app.oopbot.core.model.InboxEntry
import app.oopbot.core.model.InboxReason
import app.oopbot.core.model.ScheduledPromptEnvelope
import app.oopbot.core.platform.AppEntry

/** What OOPBoT's notifications about one chat share: their tag, title and look, and the chat a tap opens. */
internal object ChatNotification {
  private const val EXTRA_CWD = "app.oopbot.extra.CWD"
  private const val EXTRA_SESSION = "app.oopbot.extra.SESSION"

  /**
   * The tag of [process]'s notifications, one per chat: its session file, which engine names before a dialog comes up or
   * a run ends, else its folder.
   */
  fun tag(process: AgentProcess): String = process.sessionFile.value ?: process.cwd

  /** "[headline]: chat title", from the chat's name or else its first message; just [headline] for a chat with neither. */
  fun title(context: Context, process: AgentProcess, headline: String): String =
    chatTitle(process)?.let { context.getString(R.string.chat_notification_title, headline, it) } ?: headline

  /** The chat's name, or else its first message (stripping scheduled-prompt envelope metadata); null if neither. */
  internal fun chatTitle(sessionName: String?, firstUserText: String?): String? =
    sessionName?.takeIf { it.isNotBlank() }
      ?: firstUserText?.takeIf { it.isNotBlank() }?.let(ScheduledPromptEnvelope::displayTitle)

  private fun chatTitle(process: AgentProcess): String? = chatTitle(
    sessionName = process.sessionName.value,
    firstUserText = process.timeline.state.value.items.firstNotNullOfOrNull {
      (it as? TimelineItem.User)?.text?.takeIf(String::isNotBlank)
    },
  )

  /**
   * [process]'s [ChatInbox] entry for [reason], now, naming [asker] as the subagent that asked; null before engine names
   * its session file, which can't be opened.
   */
  fun inboxEntry(process: AgentProcess, reason: InboxReason, detail: String?, asker: String? = null): InboxEntry? {
    val sessionPath = process.sessionFile.value ?: return null
    return InboxEntry(
      location = ChatLocation(process.cwd, sessionPath),
      reason = reason,
      title = chatTitle(process),
      detail = detail?.takeIf { it.isNotBlank() },
      at = System.currentTimeMillis(),
      asker = asker,
    )
  }

  /**
   * A notification on [channel] about [process], with its project, named as the sidebar names it with [names], and its
   * model under the title, that opens the chat when tapped and then goes away.
   */
  fun builder(context: Context, channel: String, process: AgentProcess, names: FolderDisplay): Notification.Builder {
    val project = names.name(process.cwd)
    val model = process.timeline.state.value.model?.optString("id")?.takeIf { it.isNotBlank() }
    val open = AppEntry.mainActivityIntent(context)
      .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
    process.sessionFile.value?.let { open.putExtra(EXTRA_CWD, process.cwd).putExtra(EXTRA_SESSION, it) }
    return Notification.Builder(context, channel)
      .setSmallIcon(R.drawable.ic_launcher_foreground)
      .setSubText(listOfNotNull(project, model).joinToString(context.getString(R.string.separator_dot)))
      .setContentIntent(
        PendingIntent.getActivity(
          context,
          tag(process).hashCode(),
          open,
          PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        ),
      )
      .setAutoCancel(true)
  }

  /** The chat a tapped notification asks to open, or null for any other launch. */
  fun location(intent: Intent): ChatLocation? {
    val cwd = intent.getStringExtra(EXTRA_CWD) ?: return null
    val sessionPath = intent.getStringExtra(EXTRA_SESSION) ?: return null
    return ChatLocation(cwd, sessionPath)
  }
}
