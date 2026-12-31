package app.oopbot.data

import app.oopbot.core.platform.AgentPoolControl
import app.oopbot.core.platform.KeepAliveHandle
import app.oopbot.host.Backups
import app.oopbot.host.HostClient
import app.oopbot.host.HostRejected
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** A backup or restore under way, with the latest line of its progress. */
internal sealed interface BackupTask {
  val progress: String?

  data class Creating(override val progress: String? = null) : BackupTask

  data class Restoring(val name: String, override val progress: String? = null) : BackupTask
}

/** How the last backup or restore ended; [Failed.message] is null when the host gave no reason. */
internal sealed interface BackupOutcome {
  data object Created : BackupOutcome

  data object Restored : BackupOutcome

  data class Failed(val message: String?) : BackupOutcome
}

/**
 * The last create/restore receipts (D2), seeded from the durable store when one is wired.
 * [writeFailed] names each slot whose synchronous store write failed this session: the snapshot
 * still shows what happened, but it is not durable — named per slot, never silent, and a later
 * successful write to the other slot does not clear it.
 */
internal data class BackupReceipts(
  val create: BackupReceiptSlot,
  val restore: BackupReceiptSlot,
  val writeFailed: Set<BackupReceiptKind> = emptySet(),
) {
  fun slot(kind: BackupReceiptKind): BackupReceiptSlot = when (kind) {
    BackupReceiptKind.CREATE -> create
    BackupReceiptKind.RESTORE -> restore
  }

  fun withSlot(kind: BackupReceiptKind, slot: BackupReceiptSlot, failed: Boolean): BackupReceipts {
    val writeFailed = if (failed) writeFailed + kind else writeFailed - kind
    return when (kind) {
      BackupReceiptKind.CREATE -> copy(create = slot, writeFailed = writeFailed)
      BackupReceiptKind.RESTORE -> copy(restore = slot, writeFailed = writeFailed)
    }
  }
}

/**
 * Records create/restore receipts into [store] when one is wired (D2; AppGraph passes the real
 * store, a null [store] keeps receipts in this session's snapshot only). The running marker is
 * written before the operation and replaced by the terminal receipt, so a process death
 * mid-operation reads back as unknown instead of reviving the previous receipt. Store writes are
 * synchronous `commit()`s; callers run them off the main thread.
 */
internal class BackupReceiptRecorder(private val store: BackupReceiptStore?, private val now: () -> Long) {
  private val receiptsState = MutableStateFlow(
    BackupReceipts(
      create = store?.read(BackupReceiptKind.CREATE) ?: BackupReceiptSlot.Absent,
      restore = store?.read(BackupReceiptKind.RESTORE) ?: BackupReceiptSlot.Absent,
    ),
  )

  val receipts: StateFlow<BackupReceipts> = receiptsState.asStateFlow()

  /**
   * Marks [kind] running before its operation starts. Returns false only when a wired store
   * refused the marker: the caller must not run the operation, or a process death mid-operation
   * would revive the old receipt as the last one.
   */
  @Suppress("TooGenericExceptionCaught") // A throwing store write is named, never silent.
  fun markRunning(kind: BackupReceiptKind, backupName: String?): Boolean {
    val startedAt = now()
    val name = validBackupName(backupName)
    val write = try {
      store?.markRunning(kind, startedAt, name)
    } catch (_: Throwable) {
      BackupReceiptWrite.Failed
    }
    if (write == BackupReceiptWrite.Failed) {
      // The old slot stays as it was; only the failure is named. The caller aborts, so no
      // running marker may claim an operation that never started.
      receiptsState.update { it.copy(writeFailed = it.writeFailed + kind) }
      return false
    }
    val seq = (write as? BackupReceiptWrite.Written)?.seq ?: nextSessionSeq(kind)
    receiptsState.update {
      it.withSlot(
        kind,
        BackupReceiptSlot.Running(seq, startedAt, name),
        failed = false,
      )
    }
    return true
  }

  /**
   * Writes the terminal receipt, replacing the running marker. A refused write keeps the
   * terminal in the session snapshot with [BackupReceipts.writeFailed] named; the operation's
   * own outcome is the caller's and does not change.
   */
  @Suppress("TooGenericExceptionCaught") // A throwing store write is named, never silent.
  fun writeTerminal(kind: BackupReceiptKind, receipt: BackupReceiptTerminal) {
    // Cleaned at this boundary whatever the builder gave (formal #77): the snapshot matches
    // what the store writes and reads back, foreign name/version records as not recorded.
    val clean = cleanBackupReceiptTerminal(receipt)
    val write = try {
      store?.writeTerminal(kind, clean)
    } catch (_: Throwable) {
      BackupReceiptWrite.Failed
    }
    val seq = (write as? BackupReceiptWrite.Written)?.seq ?: nextSessionSeq(kind)
    receiptsState.update {
      it.withSlot(
        kind,
        BackupReceiptSlot.Terminal(
          seq = seq,
          status = clean.status,
          codes = clean.codes,
          boundState = clean.boundState,
          skipCount = clean.skipCount,
          retainedPaths = clean.retainedPaths,
          backupName = clean.backupName,
          engineVersion = clean.engineVersion,
          apkVersion = clean.apkVersion,
          finishedAt = clean.finishedAt,
          acked = false,
          degradedFields = clean.degradedFields,
        ),
        failed = write == BackupReceiptWrite.Failed,
      )
    }
  }

  /**
   * Marks a terminal receipt seen without deleting it: prominence drops, the record stays. A refused
   * store write leaves the receipt prominent and names the slot in [BackupReceipts.writeFailed];
   * acking a non-terminal slot changes nothing but that naming when a wired store refuses.
   */
  fun ack(kind: BackupReceiptKind) {
    val current = receiptsState.value.slot(kind)
    if (current !is BackupReceiptSlot.Terminal) {
      if (ackWrite(kind) == BackupReceiptWrite.Failed) {
        receiptsState.update { it.copy(writeFailed = it.writeFailed + kind) }
      }
      return
    }
    if (ackWrite(kind) == BackupReceiptWrite.Failed) {
      receiptsState.update { it.copy(writeFailed = it.writeFailed + kind) }
      return
    }
    receiptsState.update { receipts ->
      val slot = receipts.slot(kind)
      if (slot is BackupReceiptSlot.Terminal && slot.seq == current.seq) {
        receipts.withSlot(kind, slot.copy(acked = true), failed = false)
      } else {
        receipts
      }
    }
  }

  @Suppress("TooGenericExceptionCaught") // A throwing store write is named, never silent.
  private fun ackWrite(kind: BackupReceiptKind): BackupReceiptWrite? =
    try {
      store?.ack(kind)
    } catch (_: Throwable) {
      BackupReceiptWrite.Failed
    }

  /** Session-local sequence when no store assigns one; a wired store's sequence wins when written. */
  private fun nextSessionSeq(kind: BackupReceiptKind): Long = when (val slot = receiptsState.value.slot(kind)) {
    is BackupReceiptSlot.Running -> slot.seq + 1
    is BackupReceiptSlot.Terminal -> slot.seq + 1
    else -> 1
  }
}

/** A backup name the host itself would accept (`validate_backup_path`), else not recorded. */
internal fun validBackupName(name: String?): String? = name?.takeIf {
  it.length <= BackupReceiptStore.MAX_TEXT_LENGTH && !it.startsWith('.') && it.endsWith(".tar.gz") &&
    it.none { char -> char == '/' || char == '\\' || char.isISOControl() }
}

/** A plain release version (`0.5.49`, optional `-`/`+` suffix), else not recorded. */
internal fun validVersion(version: String?): String? = version?.takeIf {
  it.length <= BackupReceiptStore.MAX_TEXT_LENGTH && VERSION_PATTERN.matches(it)
}

private val VERSION_PATTERN = Regex("""\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?""")

/**
 * Backups of the engine's configuration, kept in Termux. Backups and restores run in [scope], so leaving the screen that
 * started one neither cancels it nor loses its outcome; one runs at a time. A restore replaces the configuration but
 * never the sessions, so every chat's engine is stopped first and the chats on screen start again afterwards with the
 * restored settings. Each operation records a durable receipt (D2) when [receiptStore] is wired, as AppGraph wires
 * it; the default null keeps receipts session-only. Main thread only.
 */
@Suppress("LongParameterList") // AppGraph wires each dependency in by hand, as the app has no DI container.
internal class ConfigBackups(
  private val hostClient: HostClient,
  private val registry: AgentPoolControl,
  private val keepAlive: KeepAliveHandle,
  private val accounts: AccountRepository,
  private val sessions: SessionRepository,
  private val scope: CoroutineScope,
  receiptStore: BackupReceiptStore? = null,
) {
  private val recorder = BackupReceiptRecorder(receiptStore, System::currentTimeMillis)

  // Terminal built before a refresh cancellation rethrows; run() records it instead of uncoded.
  private var cancelledTerminal: BackupReceiptTerminal? = null
  private val taskState = MutableStateFlow<BackupTask?>(null)
  private val outcomeState = MutableStateFlow<BackupOutcome?>(null)

  /** The backup or restore under way, if any. */
  val task: StateFlow<BackupTask?> = taskState.asStateFlow()

  val outcome: StateFlow<BackupOutcome?> = outcomeState.asStateFlow()

  /** The last create/restore receipts, seeded from the durable store when wired (D2). */
  val receipts: StateFlow<BackupReceipts> = recorder.receipts

  /** Marks the last [kind] receipt seen; the record stays, only its prominence drops (D2). */
  fun ackReceipt(kind: BackupReceiptKind) {
    scope.launch(Dispatchers.IO) { recorder.ack(kind) }
  }

  /** Throws [HostFailure][app.oopbot.host.HostFailure] or [HostRejected]. */
  suspend fun list(): Backups = hostClient.backups()

  /** Throws [HostFailure][app.oopbot.host.HostFailure] or [HostRejected]. */
  suspend fun delete(name: String) = hostClient.deleteBackup(name)

  fun create() = run(BackupTask.Creating(), BackupReceiptKind.CREATE, null) {
    val (created, report) = keepAlive.acquire("backing up").use { hostClient.createBackup(::progress) }
    BackupOutcome.Created to
      created.info.receiptTerminal(System.currentTimeMillis(), report, created.credentialsSkipped)
  }

  @Suppress("TooGenericExceptionCaught") // Any refresh failure is coded; cancellation rethrows.
  fun restore(name: String) = run(BackupTask.Restoring(name), BackupReceiptKind.RESTORE, name) {
    val (outcome, report) = keepAlive.acquire("restoring").use {
      registry.stopAll()
      try {
        hostClient.restoreBackup(name, ::progress)
      } finally {
        // Also after a failed restore, which leaves the configuration as it was, so the chats work again.
        withContext(NonCancellable) { registry.restartShown() }
      }
    }
    // Code every refresh producer; messages join, none replaces another. Cancellation keeps
    // the collected failures in the terminal instead of dropping them.
    val failures = mutableListOf<String>()
    try {
      swallowedRefreshFailure(accounts.refresh())?.let { failures += it }
      try {
        sessions.listNow()
      } catch (failure: Exception) {
        if (failure is CancellationException) throw failure
        failures += refreshFailureText(failure)
      }
    } catch (cancelled: CancellationException) {
      failures += (cancelled as? RefreshCancelledException)?.collected ?: "refresh failed"
      val refreshFailure = failures.distinct().joinToString("; ")
      cancelledTerminal =
        restoreOutcomeTerminal(name, System.currentTimeMillis(), report, outcome, refreshFailure).second
      throw cancelled
    }
    val refreshFailure = failures.distinct().joinToString("; ").ifEmpty { null }
    restoreOutcomeTerminal(name, System.currentTimeMillis(), report, outcome, refreshFailure)
  }

  private fun progress(line: String) {
    taskState.update { task ->
      when (task) {
        is BackupTask.Creating -> task.copy(progress = line)
        is BackupTask.Restoring -> task.copy(progress = line)
        null -> null
      }
    }
  }

  @Suppress("TooGenericExceptionCaught") // Terminal receipt must land on any failure.
  private fun run(
    task: BackupTask,
    kind: BackupReceiptKind,
    backupName: String?,
    work: suspend () -> Pair<BackupOutcome, BackupReceiptTerminal>,
  ) {
    if (taskState.value != null) return
    taskState.value = task
    outcomeState.value = null
    scope.launch {
      outcomeState.value = try {
        if (!withContext(Dispatchers.IO) { recorder.markRunning(kind, backupName) }) {
          // No durable running marker: run nothing, but record the refused start as ERROR.
          recordFailure(kind, backupName, null)
          BackupOutcome.Failed(null)
        } else {
          val (outcome, terminal) = work()
          withContext(Dispatchers.IO) { recorder.writeTerminal(kind, terminal) }
          outcome
        }
      } catch (failure: CancellationException) {
        recordFailure(kind, backupName, null)
        throw failure
      } catch (rejected: HostRejected) {
        recordFailure(kind, backupName, rejected)
        BackupOutcome.Failed(rejected.error)
      } catch (failure: Exception) {
        recordFailure(kind, backupName, null)
        BackupOutcome.Failed(failure.message)
      } catch (failure: Throwable) {
        recordFailure(kind, backupName, null)
        throw failure
      } finally {
        taskState.value = null
      }
    }
  }

  private suspend fun recordFailure(kind: BackupReceiptKind, backupName: String?, rejected: HostRejected?) {
    val pending = cancelledTerminal
    cancelledTerminal = null
    // Terminal must land even when the caller was cancelled.
    withContext(NonCancellable + Dispatchers.IO) {
      recorder.writeTerminal(
        kind,
        pending ?: failureTerminal(backupName, System.currentTimeMillis(), rejected),
      )
    }
  }
}
