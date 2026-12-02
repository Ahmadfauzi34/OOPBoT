package io.jeph.oopbot.core.platform

/**
 * Narrow foreground-service keep-alive lease interface so lower layers (such as `host/`, `termux/`, `data/`, and
 * `schedule/`) can acquire an Active keep-alive hold without depending on `agent/KeepAlive`.
 */
internal fun interface KeepAliveHandle {
  /** Holds `AgentService` in Active mode (foreground + partial wake lock) until the returned handle is closed. */
  fun acquire(reason: String): AutoCloseable
}
