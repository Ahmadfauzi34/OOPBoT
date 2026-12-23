package app.oopbot.agent

/**
 * The state idle parking decides from, as the app knows it. Parking ends a chat's engine and reopens it later from its
 * session file, so anything that lives only in the engine and is still owed work blocks it: a running turn, queued
 * steering/follow-up messages, and background tasks — running, or finished with a wakeup that has not run yet (the app
 * sees those as one count, so they are one blocker here, hold grace included). A scheduled wakeup is not a blocker: its
 * alarm reopens a parked chat, so parking loses nothing it owes.
 */
internal data class IdleParkState(
  /** A pane shows the chat; a shown chat keeps its engine however idle it is. */
  val shown: Boolean,
  /** How long the chat must stay parkable before it parks; null is [app.oopbot.core.model.IdleStop.Never]. */
  val idleParkMillis: Long?,
  /** A turn is running. */
  val turnActive: Boolean,
  /** Steering or follow-up messages wait in the engine's queue for a later turn. */
  val queuedWork: Boolean,
  /** Background tasks run, or a finished task's wakeup has not run yet. */
  val backgroundOrWakeupAlive: Boolean,
) {
  /** No blocker stands; only the idle delay (or making room) decides. */
  val parkable: Boolean get() = !shown && !turnActive && !queuedWork && !backgroundOrWakeupAlive
}

/**
 * How long until [state]'s chat parks for idleness: its idle delay while nothing blocks, null while a blocker stands or
 * the delay is Never. The caller waits the delay out and re-decides, so a blocker arriving meanwhile cancels the park.
 */
internal fun idleParkDelayMillis(state: IdleParkState): Long? = if (state.parkable) state.idleParkMillis else null

/**
 * Whether [state]'s chat may park at once to make room for another, whatever its idle delay: the blockers are the same,
 * only the waiting is skipped, so making room never discards work the engine still owes.
 */
internal fun canParkToMakeRoom(state: IdleParkState): Boolean = state.parkable

/** This process's park blockers as they stand now; [idleParkMillis] is the delay in force, null for Never or making room. */
internal fun ManagedProcess.idleParkState(shown: Boolean, idleParkMillis: Long?): IdleParkState = IdleParkState(
  shown = shown,
  idleParkMillis = idleParkMillis,
  turnActive = busy.value,
  queuedWork = queuedWork.value,
  // holdsEngine folds in the hold grace, so the handoff between a turn and a background wakeup never reads as idle.
  backgroundOrWakeupAlive = waitingOnBackground.value || holdsEngine.value,
)
