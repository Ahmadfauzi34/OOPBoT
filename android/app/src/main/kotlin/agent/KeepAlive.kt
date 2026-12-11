package app.oopbot.agent

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.util.Log
import app.oopbot.core.platform.KeepAliveHandle
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.CompletableDeferred

/** Power tier requested by [KeepAlive] on [AgentService]. */
internal enum class KeepAliveMode {
  /** Service stopped; OS may sleep or reclaim the process freely. */
  Off,

  /** Foreground service alive ("semi-alive") with NO wake lock so CPU can Doze normally. */
  Standby,

  /** Foreground service alive WITH a partial wake lock during active burst work. */
  Active,
}

/**
 * Reference-counted hold on [AgentService] with two tiers:
 * - [acquire] ([KeepAliveMode.Active]): foreground service + partial wake lock during active turns, terminal
 *   commands, sign-in, installs, backups, or local-model inference.
 * - [acquireStandby] ([KeepAliveMode.Standby]): foreground service WITHOUT a wake lock so OOPBoT stays ready
 *   in the background (waiting on background tasks, schedules, or external wakeups) with minimal battery impact.
 */
internal class KeepAlive internal constructor(
  // First so the updater stays the trailing lambda at every call site.
  private val retryScheduler: ((Long, () -> Unit) -> Unit)? = null,
  private val updater: (KeepAliveMode, String) -> Boolean,
) : KeepAliveHandle {
  constructor(context: Context) : this(
    retryScheduler = { delayMillis, block ->
      Handler(Looper.getMainLooper()).postDelayed(block, delayMillis)
    },
    updater = { mode, _ -> AgentService.update(context.applicationContext, mode) },
  )

  private val lock = Any()
  private var activeHolders = 0
  private var standbyHolders = 0
  private var draining = false
  private var drainDone: CompletableDeferred<Unit>? = null
  private var pendingSync = false
  private var pendingForce = false
  private var pendingReason = ""
  private var appliedGeneration = 0L

  /** A delayed [sync] retry is already waiting to run, so a further failure schedules no second one. */
  private var retryScheduled = false

  /** Desired mode derived from current holds; updated synchronously before service IPC completes. */
  @Volatile
  var mode: KeepAliveMode = KeepAliveMode.Off
    private set

  /** Last mode successfully accepted by [updater] (or reported running/stopped by [AgentService]). */
  @Volatile
  var appliedMode: KeepAliveMode = KeepAliveMode.Off
    private set

  /** Holds [AgentService] in [KeepAliveMode.Active] (foreground + partial wake lock) until closed. */
  override fun acquire(reason: String): AutoCloseable = hold(active = true, reason = reason, dispatch = true)

  /**
   * Holds [AgentService] in [KeepAliveMode.Standby] (foreground, no wake lock) until closed.
   * Pass [dispatch] = false when [AgentService] is already starting itself (e.g. `START_STICKY` null-intent restart).
   */
  fun acquireStandby(reason: String, dispatch: Boolean = true): AutoCloseable =
    hold(active = false, reason = reason, dispatch = dispatch)

  /**
   * Retries applying [mode] when a prior [updater] call failed ([appliedMode] != [mode]).
   * When [force] is true and [mode] is non-Off, re-applies [mode] even if already applied (e.g. to refresh
   * `START_STICKY` / `START_NOT_STICKY` policy on [AgentService] while staying Active).
   */
  fun sync(reason: String, force: Boolean = false) {
    val shouldDrain = synchronized(lock) {
      if (mode == appliedMode && (!force || mode == KeepAliveMode.Off)) return
      scheduleLocked(reason, force)
    }
    if (shouldDrain) drain()
  }

  /**
   * Returns true if [KeepAliveMode.Active] is currently desired and applied. If another thread is mid-[drain] while
   * `Active` is desired, suspends until that drain finishes before checking [appliedMode], preventing false-positive
   * background launch refusals while still failing fast if `updater(Active)` was refused by Android.
   */
  suspend fun awaitActiveApplied(): Boolean {
    while (true) {
      val waiter = synchronized(lock) {
        if (mode != KeepAliveMode.Active) return false
        if (appliedMode == KeepAliveMode.Active) return true
        if (!draining) return false
        drainDone
      } ?: return false
      waiter.await()
    }
  }

  /** Notes that [AgentService] entered [runningMode] (for example, on a `START_STICKY` null-intent restart). */
  internal fun noteRunning(runningMode: KeepAliveMode) {
    synchronized(lock) {
      if (mode == runningMode) {
        appliedMode = runningMode
        appliedGeneration += 1
      }
    }
  }

  /** Notes that [AgentService] stopped or was destroyed so future [sync] calls can restart it if still desired. */
  internal fun noteStopped() {
    synchronized(lock) {
      appliedMode = KeepAliveMode.Off
      appliedGeneration += 1
    }
  }

  private fun hold(active: Boolean, reason: String, dispatch: Boolean): AutoCloseable {
    val shouldDrain = synchronized(lock) {
      if (active) activeHolders += 1 else standbyHolders += 1
      val changed = recomputeDesiredLocked()
      if (dispatch && (changed || mode != appliedMode)) {
        scheduleLocked(reason, force = false)
      } else {
        false
      }
    }
    if (shouldDrain) drain()
    val released = AtomicBoolean(false)
    return AutoCloseable {
      if (released.compareAndSet(false, true)) {
        val drainOnRelease = synchronized(lock) {
          if (active) activeHolders -= 1 else standbyHolders -= 1
          val changed = recomputeDesiredLocked()
          if (changed || mode != appliedMode) {
            scheduleLocked(reason, force = false)
          } else {
            false
          }
        }
        if (drainOnRelease) drain()
      }
    }
  }

  private fun recomputeDesiredLocked(): Boolean {
    val desired = when {
      activeHolders > 0 -> KeepAliveMode.Active
      standbyHolders > 0 -> KeepAliveMode.Standby
      else -> KeepAliveMode.Off
    }
    if (desired == mode) return false
    mode = desired
    return true
  }

  private fun scheduleLocked(reason: String, force: Boolean): Boolean {
    pendingSync = true
    pendingForce = pendingForce || force
    pendingReason = reason
    if (draining) return false
    draining = true
    drainDone = CompletableDeferred()
    return true
  }

  private fun drain() {
    var completed = false
    try {
      while (true) {
        var toComplete: CompletableDeferred<Unit>? = null
        val step = synchronized(lock) {
          val next = nextStepLocked()
          if (next == null) {
            draining = false
            toComplete = drainDone
            drainDone = null
          }
          next
        }
        if (step == null) {
          toComplete?.complete(Unit)
          break
        }
        val ok = updater(step.mode, step.reason)
        var retryReason: String? = null
        synchronized(lock) {
          if (ok) {
            if (appliedGeneration == step.generation) {
              appliedMode = step.mode
              if (mode != appliedMode) {
                pendingSync = true
              } else {
                retryScheduled = false
              }
            }
          } else {
            Log.w(TAG, "Keep-alive (${step.reason}, mode=${step.mode}) not applied; Android may stop OOPBoT")
            // A refused transition is retried once, after a delay, instead of spinning inside this drain:
            // the refusal (a background foreground-service start) only lifts with time or a foreground return.
            if (!retryScheduled && retryScheduler != null) {
              retryScheduled = true
              retryReason = step.reason
            }
          }
        }
        retryReason?.let { reason -> retryScheduler?.invoke(RETRY_DELAY_MILLIS) { onRetryDue(reason) } }
      }
      completed = true
    } finally {
      if (!completed) {
        val toComplete = synchronized(lock) {
          draining = false
          drainDone.also { drainDone = null }
        }
        toComplete?.complete(Unit)
      }
    }
  }

  /**
   * Runs a scheduled [sync] retry after [updater] refused a transition. Skips the retry when the mode
   * already converged meanwhile (a later drain, `noteRunning`, or `noteStopped` applied it), so a stale
   * retry never re-applies a mode nobody wants anymore.
   */
  private fun onRetryDue(reason: String) {
    val due = synchronized(lock) {
      val due = retryScheduled && mode != appliedMode
      retryScheduled = false
      due
    }
    if (due) sync(reason)
  }

  private fun nextStepLocked(): DrainStep? {
    if (!pendingSync) return null
    pendingSync = false
    val target = mode
    val force = pendingForce
    val reason = pendingReason
    pendingForce = false
    if (target == appliedMode && (!force || target == KeepAliveMode.Off)) return null
    return DrainStep(target, reason, appliedGeneration)
  }

  private data class DrainStep(val mode: KeepAliveMode, val reason: String, val generation: Long)

  private companion object {
    const val TAG = "OOPBoT"

    /** Delay before retrying a refused keep-alive transition (see the failure branch in [drain]). */
    const val RETRY_DELAY_MILLIS = 5_000L
  }
}
