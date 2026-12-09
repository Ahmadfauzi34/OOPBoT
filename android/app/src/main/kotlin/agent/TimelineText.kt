package app.oopbot.agent

import android.content.res.Resources
import androidx.annotation.StringRes
import app.oopbot.R
import app.oopbot.core.model.AppNotice

@get:StringRes
val NoticeKind.text: Int
  get() = when (this) {
    NoticeKind.Retrying -> R.string.chat_notice_retrying
    NoticeKind.Compacting -> R.string.chat_notice_compacting
    NoticeKind.Compacted -> R.string.chat_notice_compacted
  }

@get:StringRes
val AppNotice.text: Int
  get() = when (this) {
    AppNotice.ConnectionLost -> R.string.chat_notice_connection_lost
  }

/** The error's line in the chat and in its notification: the engine's reason, or OOPBoT's when the engine gave none. */
fun ErrorCause.text(resources: Resources): String = when (this) {
  is ErrorCause.Request -> message ?: resources.getString(R.string.chat_error_request_failed)
  is ErrorCause.Compaction -> message ?: resources.getString(R.string.chat_error_compaction_failed)
  is ErrorCause.Extension -> resources.getString(R.string.chat_error_extension, path, error)
}
