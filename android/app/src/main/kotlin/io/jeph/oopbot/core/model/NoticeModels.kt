package io.jeph.oopbot.core.model

import androidx.compose.runtime.Immutable

/** A notice of OOPBoT's own among a session's saved notices; it's shown in the app's language, whenever that changed. */
enum class AppNotice {
  /** The connection to Termux dropped without word of Pi exiting. */
  ConnectionLost,
}

/** An extension notice's `notifyType`; Pi's terminal UI shows any other type as [Info]. */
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
 * An extension notice as saved with its session, placed back after the message whose Pi `timestamp` is [after], or
 * first when it came before any message or that message is no longer in the history (a compaction drops the oldest).
 * One that came [afterRun], once the run that message ended had finished, follows that run's footer. A notice of
 * OOPBoT's own has its [appNotice] and no [message].
 */
@Immutable
data class SavedNotice(
  val level: NoticeLevel,
  val message: String,
  val after: Long?,
  val afterRun: Boolean,
  val appNotice: AppNotice? = null,
)
