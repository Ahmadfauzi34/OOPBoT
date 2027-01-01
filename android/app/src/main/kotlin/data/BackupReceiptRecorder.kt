package app.oopbot.data

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update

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
internal class BackupReceiptRecorder(
  private val store: BackupReceiptStore?,
  private val clean: (BackupReceiptTerminal) -> BackupReceiptTerminal = ::cleanBackupReceiptTerminal,
  private val now: () -> Long,
) {
  private val receiptsState = MutableStateFlow(initialReceipts(store))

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
      // No marker claims an operation that never started; the old slot stays until the
      // caller's terminal write, and writeFailed stays named until a clean write to this slot.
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
    // Cleaning itself throwing still lands a named terminal, not the running marker.
    var cleanFailed = false
    val cleaned = try {
      clean(receipt)
    } catch (_: Throwable) {
      cleanFailed = true
      cleaningFailedTerminal(receipt)
    }
    val write = try {
      store?.writeTerminal(kind, cleaned)
    } catch (_: Throwable) {
      BackupReceiptWrite.Failed
    }
    val seq = (write as? BackupReceiptWrite.Written)?.seq ?: nextSessionSeq(kind)
    receiptsState.update {
      it.withSlot(
        kind,
        BackupReceiptSlot.Terminal(
          seq = seq,
          status = cleaned.status,
          codes = cleaned.codes,
          boundState = cleaned.boundState,
          skipCount = cleaned.skipCount,
          retainedPaths = cleaned.retainedPaths,
          backupName = cleaned.backupName,
          engineVersion = cleaned.engineVersion,
          apkVersion = cleaned.apkVersion,
          finishedAt = cleaned.finishedAt,
          acked = false,
          degradedFields = cleaned.degradedFields,
          migrationCount = cleaned.migrationCount,
          corruptConfigCount = cleaned.corruptConfigCount,
          nonJsonConfigCount = cleaned.nonJsonConfigCount,
          skippedLinksCount = cleaned.skippedLinksCount,
        ),
        failed = cleanFailed || write == BackupReceiptWrite.Failed,
      )
    }
  }

  /**
   * Marks a terminal receipt seen without deleting it: prominence drops, the record stays. A refused
   * store write leaves the receipt prominent and names the slot in [BackupReceipts.writeFailed];
   * acking a non-terminal slot changes nothing but that naming when a wired store refuses.
   */
  @Suppress("TooGenericExceptionCaught") // Ack throw is named, never propagates to the caller.
  fun ack(kind: BackupReceiptKind) {
    try {
      val current = receiptsState.value.slot(kind)
      val expectedSeq = (current as? BackupReceiptSlot.Terminal)?.seq
      if (ackWrite(kind, expectedSeq) == BackupReceiptWrite.Failed) {
        // A newer terminal replacing the seen one is not a write failure to name.
        val slot = receiptsState.value.slot(kind)
        val raced = current is BackupReceiptSlot.Terminal &&
          slot is BackupReceiptSlot.Terminal && slot.seq != current.seq
        if (!raced) receiptsState.update { it.copy(writeFailed = it.writeFailed + kind) }
        return
      }
      if (current !is BackupReceiptSlot.Terminal) return
      receiptsState.update { receipts ->
        val slot = receipts.slot(kind)
        if (slot is BackupReceiptSlot.Terminal && slot.seq == current.seq) {
          receipts.withSlot(kind, slot.copy(acked = true), failed = false)
        } else {
          receipts
        }
      }
    } catch (_: Throwable) {
      nameWriteFailed(kind)
    }
  }

  /** Names [kind] write-failed when recording itself threw; naming itself is total. */
  @Suppress("TooGenericExceptionCaught") // Naming must not throw silently.
  fun nameWriteFailed(kind: BackupReceiptKind) {
    try {
      receiptsState.update { it.copy(writeFailed = it.writeFailed + kind) }
    } catch (_: Throwable) {
      val current = receiptsState.value
      receiptsState.value = current.copy(writeFailed = current.writeFailed + kind)
    }
  }

  @Suppress("TooGenericExceptionCaught") // A throwing store write is named, never silent.
  private fun ackWrite(kind: BackupReceiptKind, expectedSeq: Long?): BackupReceiptWrite? =
    try {
      store?.ack(kind, expectedSeq)
    } catch (_: Throwable) {
      BackupReceiptWrite.Failed
    }

  /** Session-local sequence when no store assigns one; a wired store's sequence wins when written. */
  private fun nextSessionSeq(kind: BackupReceiptKind): Long {
    val seq = when (val slot = receiptsState.value.slot(kind)) {
      is BackupReceiptSlot.Running -> slot.seq
      is BackupReceiptSlot.Terminal -> slot.seq
      else -> 0L
    }
    // Saturate at Long.MAX: the sequence never wraps negative.
    return if (seq == Long.MAX_VALUE) Long.MAX_VALUE else seq + 1
  }
}

/**
 * Seed from the store, total: a throwing read degrades that slot to Absent with
 * writeFailed named, instead of losing every receipt to a constructor throw.
 */
@Suppress("TooGenericExceptionCaught") // Init read throw is named, never propagates.
private fun initialReceipts(store: BackupReceiptStore?): BackupReceipts {
  val failed = mutableSetOf<BackupReceiptKind>()
  fun read(kind: BackupReceiptKind): BackupReceiptSlot = try {
    store?.read(kind) ?: BackupReceiptSlot.Absent
  } catch (_: Throwable) {
    failed += kind
    BackupReceiptSlot.Absent
  }
  val create = read(BackupReceiptKind.CREATE)
  val restore = read(BackupReceiptKind.RESTORE)
  return BackupReceipts(create = create, restore = restore, writeFailed = failed)
}
