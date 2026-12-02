package io.jeph.oopbot.agent

/**
 * Narrow runtime host implemented by the root `OopbotApplication` so AndroidManifest components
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
}
