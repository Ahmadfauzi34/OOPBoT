package app.oopbot.core.platform

/**
 * Narrow agent-pool lifecycle contract so `data/` repositories (`AccountRepository`, `ConfigBackups`,
 * `EngineExtensionUpdate`, `Preferences`) can trigger reloads or read pool bounds without depending on `agent/`.
 */
internal interface AgentPoolControl {
  fun reloadIdle()

  suspend fun stopAll()

  fun restartShown()

  companion object {
    val RUNNING_LIMITS = 2..16
    const val DEFAULT_MAX_RUNNING = 6
  }
}
