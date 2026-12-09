package app.oopbot.core.model

import androidx.compose.runtime.Immutable

/** A notice of OOPBoT's own among a session's saved notices; it's shown in the app's language, whenever that changed. */
enum class AppNotice {
  /** The connection to Termux dropped without word of the engine exiting. */
  ConnectionLost,
}

/** An extension notice's `notifyType`; the engine's terminal UI shows any other type as [Info]. */
enum class NoticeLevel {
  Info,
  Warning,
  Error,
  ;

  companion object {
    fun of(notifyType: String?): NoticeLevel = when (notifyType) {
      "warning" -> Warning
      "error" -> Error
      else -> Info
    }
  }
}

/**
 * An extension notice as saved with its session, placed back after the message whose engine `timestamp` is [after], or
 * first when it came before any message or that message is no longer in the history (a compaction drops the oldest).
 * One that came [afterRun], once the run that message ended had finished, follows that run's footer. A notice of
 * OOPBoT's own has its [appNotice] and no [message].
 *
 * [after] alone cannot tell the messages of one turn apart: the engine stamps every assistant message of a turn with the
 * turn's start time, so several messages share one timestamp and a notice anchored only by [after] lands after the
 * turn's last message on reload, even when it showed above that message live. [afterKey] fixes that by naming the
 * message the notice followed — the key (`m<seq>`) of the last message that already had a row when the notice
 * arrived — and placement prefers it over [after]. The key is only trusted while the message it names still ends
 * no later than that timestamp's last row, so a key reused by a later message after a mid-turn compaction falls
 * back to the timestamp instead of following the wrong message. A notice saved before this field existed has
 * no key and falls back to the timestamp, which still misplaces it after a turn's later messages; that is the
 * accepted migration limit, not a regression.
 */
@Immutable
data class SavedNotice(
  val level: NoticeLevel,
  val message: String,
  val after: Long?,
  val afterRun: Boolean,
  val appNotice: AppNotice? = null,
  val afterKey: String? = null,
)
