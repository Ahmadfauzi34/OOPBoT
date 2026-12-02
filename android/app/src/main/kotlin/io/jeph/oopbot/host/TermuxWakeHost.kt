package io.jeph.oopbot.host

import android.app.Application
import android.content.Context
import io.jeph.oopbot.core.platform.KeepAliveHandle
import java.util.Collections
import java.util.WeakHashMap

/**
 * Narrow runtime host attached by the root `OopbotApplication` so [TermuxWaker] can hold Active keep-alive
 * while waking Termux without importing `(root)`.
 */
internal fun interface TermuxWakeHost {
  fun wakeKeepAlive(): KeepAliveHandle

  companion object {
    private val hosts = Collections.synchronizedMap(WeakHashMap<Application, TermuxWakeHost>())

    fun attach(application: Application, host: TermuxWakeHost) {
      hosts[application] = host
    }

    fun of(context: Context): TermuxWakeHost = checkNotNull(hosts[context.applicationContext as Application]) {
      "TermuxWakeHost not attached to ${context.applicationContext}"
    }
  }
}
