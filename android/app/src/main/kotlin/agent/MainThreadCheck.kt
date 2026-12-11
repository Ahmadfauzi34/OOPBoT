package app.oopbot.agent

import android.os.Looper
import android.util.Log

/**
 * The main-thread contract of the inbox and notification classes, checked where they are entered: every caller runs
 * on the shared main scope today, so a violation is a future caller's bug. It logs always and throws only when
 * [strict] — a debuggable build — so release never crashes for an as-yet-unseen threading mistake, while development
 * and tests that opt in fail loudly at the call site.
 */
internal fun checkMainThread(owner: String, strict: Boolean) {
  if (Looper.myLooper() == Looper.getMainLooper()) return
  val message = "$owner must run on the main thread, was ${Thread.currentThread().name}"
  if (strict) error(message) else Log.w("OOPBoT", message)
}
