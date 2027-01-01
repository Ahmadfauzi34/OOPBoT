package app.oopbot.data

import app.oopbot.core.platform.AgentPoolControl
import app.oopbot.core.platform.KeepAliveHandle
import app.oopbot.host.Backups
import app.oopbot.host.HostClient
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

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
  private val recorder = BackupReceiptRecorder(receiptStore, now = System::currentTimeMillis)

  // Terminal built before a refresh cancellation rethrows; per kind, never stale.
  private val pendingTerminals = PendingTerminals()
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
    val guarded = closeKeepingResult(keepAlive.acquire("backing up")) {
      hostClient.createBackup(::progress)
    }
    val (created, report) = guarded.value
    // Close throw keeps the created backup; the receipt names it, outcome stays.
    val extra = if (guarded.failure == null) {
      emptyList()
    } else {
      listOf(BackupReceiptCode.BEST_EFFORT_FAILED)
    }
    BackupOutcome.Created to created.info.receiptTerminal(
      System.currentTimeMillis(),
      report,
      created.credentialsSkipped,
      wireCodes = created.receiptCodes,
      migrationCount = created.migrationCount,
      extraCodes = extra,
      corruptConfigCount = created.corruptConfigSkipped,
      nonJsonConfigCount = created.nonJsonConfigSkipped,
      skippedLinksCount = created.skippedLinks,
      degradedFields = wireDegradedFields(created.degradedFields),
    )
  }

  fun restore(name: String) = run(BackupTask.Restoring(name), BackupReceiptKind.RESTORE, name) {
    val guarded = closeKeepingResult(keepAlive.acquire("restoring")) {
      restoreWithRestart(
        stopAll = { registry.stopAll() },
        restore = { hostClient.restoreBackup(name, ::progress) },
        restart = { registry.restartShown() },
      )
    }
    val (outcome, report) = guarded.value.value
    // Restart/close throws keep the landing; the receipt codes them by name.
    val extra = listOfNotNull(
      BackupReceiptCode.RESTART_FAILED.takeIf { guarded.value.failure != null },
      BackupReceiptCode.BEST_EFFORT_FAILED.takeIf { guarded.failure != null },
    )
    // Code every refresh producer; cancellation keeps collected failures in the terminal.
    val refreshFailure = collectRestoreRefreshFailures(
      accounts = { accounts.refresh() },
      sessions = { sessions.listNow() },
      onCancelled = { failure ->
        pendingTerminals.set(
          BackupReceiptKind.RESTORE,
          cancelledRestoreTerminal(name, report, outcome, failure, extra),
        )
      },
    )
    restoreOutcomeTerminal(
      name,
      System.currentTimeMillis(),
      report,
      outcome,
      refreshFailure,
      extraCodes = extra,
    )
  }

  private fun progress(line: String) {
    swallowProgressThrow {
      taskState.update { task ->
        when (task) {
          is BackupTask.Creating -> task.copy(progress = line)
          is BackupTask.Restoring -> task.copy(progress = line)
          null -> null
        }
      }
    }
  }

  private fun run(
    task: BackupTask,
    kind: BackupReceiptKind,
    backupName: String?,
    work: suspend () -> Pair<BackupOutcome, BackupReceiptTerminal>,
  ) {
    if (taskState.value != null) return
    pendingTerminals.clear(kind)
    taskState.value = task
    outcomeState.value = null
    scope.launch {
      try {
        outcomeState.value = runBackupReceiptOperation(
          recorder,
          kind,
          backupName,
          pendingTerminal = { pendingTerminals.consume(kind) },
          work = work,
        )
      } finally {
        taskState.value = null
      }
    }
  }
}
