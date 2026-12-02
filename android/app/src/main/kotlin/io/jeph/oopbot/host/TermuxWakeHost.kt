package io.jeph.oopbot.host

import io.jeph.oopbot.core.platform.KeepAliveHandle

/**
 * Narrow runtime host implemented by the root `OopbotApplication` so [TermuxWaker] can hold Active keep-alive
 * while waking Termux without importing `(root)`.
 */
internal interface TermuxWakeHost {
  val wakeKeepAlive: KeepAliveHandle
}
