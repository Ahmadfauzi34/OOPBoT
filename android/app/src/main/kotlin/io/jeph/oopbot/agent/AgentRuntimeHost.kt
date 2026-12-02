package io.jeph.oopbot.agent

import android.app.Application
import android.content.Context
import java.util.Collections
import java.util.WeakHashMap

/**
 * Narrow runtime host attached by the root `OopbotApplication` so AndroidManifest components
 * ([AgentService], [StandbyBootReceiver]) can coordinate keep-alive and standby state without importing `(root)`.
 */
internal interface AgentRuntimeHost {
  val keepAlive: KeepAlive
  val standbyAllowed: Boolean
  val chatsBusy: Boolean
  val chatsWaitingOnBackground: Boolean
  val chatsHolding: Boolean
  val terminalsBusy: Boolean

  fun abortAllChats()

  fun syncStandby(reason: String)

  fun ensureStandbyHoldForRestart()

  companion object {
    private val hosts = Collections.synchronizedMap(WeakHashMap<Application, AgentRuntimeHost>())

    fun attach(application: Application, host: AgentRuntimeHost) {
      hosts[application] = host
    }

    fun of(context: Context): AgentRuntimeHost = checkNotNull(hosts[context.applicationContext as Application]) {
      "AgentRuntimeHost not attached to ${context.applicationContext}"
    }
  }
}
