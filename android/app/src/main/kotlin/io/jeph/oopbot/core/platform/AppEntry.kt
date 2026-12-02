package io.jeph.oopbot.core.platform

import android.content.Context
import android.content.Intent

/**
 * Class-name and launch-Intent constants for the manifest's root `MainActivity`, keeping lower layers
 * (`agent/`, `termux/`, `ui/theme/`) decoupled from the root package.
 */
internal object AppEntry {
  const val BASE_PACKAGE = "io.jeph.oopbot"
  const val MAIN_ACTIVITY_CLASS = "$BASE_PACKAGE.MainActivity"

  fun mainActivityIntent(context: Context): Intent = Intent().setClassName(context, MAIN_ACTIVITY_CLASS)
}
