package app.oopbot.agent

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.util.Log
import app.oopbot.R
import app.oopbot.core.platform.AppEntry

/**
 * Keeps OOPBoT alive in two foreground power tiers:
 * - **Active (`ACTION_BUSY`)**: foreground service + short renewed partial wake lock while a chat turn, terminal
 *   command, sign-in, install, or local-model turn is actively executing.
 * - **Standby (`ACTION_STANDBY`)**: foreground service WITHOUT a wake lock so OOPBoT stays ready in the background
 *   for background-task completions, schedules, or external wakeups while allowing the CPU to sleep normally.
 */
class AgentService : Service() {
  private val handler = Handler(Looper.getMainLooper())
  private lateinit var wakeLock: PowerManager.WakeLock
  private val runtime: AgentRuntimeHost get() = runtimeHost(this)
  private val renew = object : Runnable {
    override fun run() {
      wakeLock.acquire(WAKE_LEASE_MILLIS)
      handler.postDelayed(this, WAKE_RENEW_MILLIS)
    }
  }

  override fun onCreate() {
    super.onCreate()
    wakeLock = getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, WAKE_TAG).apply {
      setReferenceCounted(false)
    }
    getSystemService(NotificationManager::class.java).createNotificationChannel(
      NotificationChannel(CHANNEL, getString(R.string.agent_notification_channel), NotificationManager.IMPORTANCE_LOW),
    )
  }

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    if (intent == null) return handleStickyRestart(startId)
    return when (intent.action) {
      ACTION_BUSY, ACTION_STANDBY -> handleForegroundIntent(startId)

      ACTION_STOP -> handleStopIntent(startId)

      ACTION_IDLE -> reconcileOrRelease(startId)

      else -> {
        // Nothing sends an unknown action; reconcile rather than release, so a stray intent can't kill a
        // foreground service a live hold still needs.
        Log.w(TAG, "AgentService unknown action ${intent.action}; reconciling")
        reconcileOrRelease(startId)
      }
    }
  }

  /**
   * [ACTION_IDLE] says the last hold let go, but a new hold may have taken over since it was queued: reconcile with
   * the mode as it stands now, releasing only when it is Off. Reconciling without [enterForeground] is sound only
   * while already [foreground] — the foreground-service contract was satisfied when the service entered it — so a
   * mode that needs the service while it isn't foreground releases here instead of claiming foreground state it
   * never entered; keep-alive's next sync, on a hold change or its retry, starts it again properly.
   */
  private fun reconcileOrRelease(startId: Int): Int = if (runtime.keepAlive.mode != KeepAliveMode.Off && foreground) {
    reconcileMode(startId)
  } else {
    release(startId)
    START_NOT_STICKY
  }

  private fun handleStickyRestart(startId: Int): Int {
    if (!standbyAllowed()) {
      release(startId)
      return START_NOT_STICKY
    }
    runtime.ensureStandbyHoldForRestart()
    if (!enterForeground()) return failForegroundStart(startId)
    return reconcileMode(startId)
  }

  private fun handleForegroundIntent(startId: Int): Int {
    if (!enterForeground()) return failForegroundStart(startId)
    return reconcileMode(startId)
  }

  /**
   * The notification's Stop: aborts every chat's work. It does not release keep-alive holds — a Standby hold, say,
   * is readiness the user asked for, not work — so while a hold lives the service stays foreground in that hold's
   * tier, re-entering the foreground if it somehow wasn't. Only with no hold at all does Stop stop the service.
   */
  private fun handleStopIntent(startId: Int): Int {
    runtime.abortAllChats()
    if (runtime.keepAlive.mode == KeepAliveMode.Off) {
      release(startId)
      return START_NOT_STICKY
    }
    if (!foreground) {
      if (!enterForeground()) return failForegroundStart(startId)
      return reconcileMode(startId)
    }
    return stickyMode()
  }

  private fun failForegroundStart(startId: Int): Int {
    releaseWakeLock()
    if (stopSelfResult(startId)) {
      runtime.keepAlive.noteStopped()
    }
    return START_NOT_STICKY
  }

  private fun reconcileMode(startId: Int): Int = when (runtime.keepAlive.mode) {
    KeepAliveMode.Active -> {
      runtime.keepAlive.noteRunning(KeepAliveMode.Active)
      handler.removeCallbacks(renew)
      renew.run()
      stickyMode()
    }

    KeepAliveMode.Standby -> {
      runtime.keepAlive.noteRunning(KeepAliveMode.Standby)
      releaseWakeLock()
      stickyMode()
    }

    KeepAliveMode.Off -> {
      release(startId)
      START_NOT_STICKY
    }
  }

  private fun enterForeground(): Boolean = try {
    val notification = notification(this)
    val testHook = startForegroundForTest
    if (testHook != null) {
      testHook(this, NOTIFICATION_ID, notification)
    } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
      startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
    } else {
      startForeground(NOTIFICATION_ID, notification)
    }
    foreground = true
    true
  } catch (error: IllegalStateException) {
    Log.w(TAG, "AgentService.startForeground refused", error)
    foreground = false
    false
  }

  private fun standbyAllowed(): Boolean = runtime.standbyAllowed

  private fun stickyMode(): Int = if (standbyAllowed()) START_STICKY else START_NOT_STICKY

  private fun releaseWakeLock() {
    handler.removeCallbacks(renew)
    if (wakeLock.isHeld) wakeLock.release()
  }

  private fun release(startId: Int) {
    if (!stopSelfResult(startId)) return
    foreground = false
    releaseWakeLock()
    stopForeground(STOP_FOREGROUND_REMOVE)
    runtime.keepAlive.noteStopped()
  }

  override fun onDestroy() {
    foreground = false
    releaseWakeLock()
    runCatching { runtime.keepAlive.noteStopped() }
    super.onDestroy()
  }

  override fun onBind(intent: Intent?): IBinder? = null

  companion object {
    const val ACTION_BUSY = "app.oopbot.action.BUSY"
    const val ACTION_STANDBY = "app.oopbot.action.STANDBY"
    const val ACTION_IDLE = "app.oopbot.action.IDLE"
    const val ACTION_STOP = "app.oopbot.action.STOP"
    private const val TAG = "OOPBoT"
    private const val CHANNEL = "agent"
    private const val NOTIFICATION_ID = 1
    private const val WAKE_TAG = "OOPBoT:Agent"
    private const val WAKE_LEASE_MILLIS = 10 * 60_000L
    private const val WAKE_RENEW_MILLIS = 5 * 60_000L

    /** Whether the service runs in the foreground, showing its notification. Main-thread confined. */
    @Volatile
    internal var foreground = false
      private set

    /** Test-only override for `startForeground` so unit tests can simulate `ForegroundServiceStartNotAllowedException`. */
    internal var startForegroundForTest: ((Service, Int, Notification) -> Unit)? = null

    private fun runtimeHost(context: Context): AgentRuntimeHost = AgentRuntimeHost.of(context)

    private fun intent(context: Context, action: String) = Intent(context, AgentService::class.java).setAction(action)

    /**
     * Says what keeps OOPBoT running: active chats (with Stop), background tasks awaiting results (with Stop, low
     * power), active terminal commands, low-power Standby mode, or another Active holder (sign-in/install).
     */
    private fun notification(context: Context): Notification {
      val host = runtimeHost(context)
      val chatsWorking = host.chatsBusy
      val backgroundOnly = !chatsWorking && host.chatsWaitingOnBackground
      val graceHolding = !chatsWorking && !backgroundOnly && host.chatsHolding
      val terminalsOnly = !chatsWorking && !backgroundOnly && !graceHolding && host.terminalsBusy
      val standbyOnly = !chatsWorking && !backgroundOnly && !graceHolding && !terminalsOnly &&
        host.keepAlive.mode == KeepAliveMode.Standby
      val open = PendingIntent.getActivity(
        context,
        20,
        AppEntry.mainActivityIntent(context),
        PendingIntent.FLAG_IMMUTABLE,
      )
      val builder = Notification.Builder(context, CHANNEL)
        .setSmallIcon(R.drawable.ic_launcher_foreground)
        .setContentIntent(open)
        .setOngoing(true)
      return when {
        terminalsOnly ->
          builder
            .setContentTitle(context.getString(R.string.agent_notification_terminal_title))
            .setContentText(context.getString(R.string.agent_notification_terminal_text))
            .build()

        standbyOnly ->
          builder
            .setContentTitle(context.getString(R.string.agent_notification_standby_title))
            .setContentText(context.getString(R.string.agent_notification_standby_text))
            .build()

        else -> {
          val stop = PendingIntent.getService(context, 21, intent(context, ACTION_STOP), PendingIntent.FLAG_IMMUTABLE)
          val title =
            if (backgroundOnly) R.string.agent_notification_background_title else R.string.agent_notification_title
          val text =
            if (backgroundOnly) R.string.agent_notification_background_text else R.string.agent_notification_text
          builder
            .setContentTitle(context.getString(title))
            .setContentText(context.getString(text))
            .addAction(
              Notification.Action.Builder(null, context.getString(R.string.agent_notification_stop), stop).build(),
            )
            .build()
        }
      }
    }

    /** Re-posts the notification after what keeps OOPBoT running changed; nothing while stopped or transitioning Off. */
    fun refresh(context: Context) {
      if (!foreground || runtimeHost(context).keepAlive.mode == KeepAliveMode.Off) return
      context.getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, notification(context))
    }

    /**
     * Applies [mode] to [AgentService]:
     * - [KeepAliveMode.Active] → foreground with renewed partial wake lock
     * - [KeepAliveMode.Standby] → foreground with wake lock released
     * - [KeepAliveMode.Off] → stop foreground and stop service
     *
     * Always uses `startForegroundService` for Active/Standby so rapid `Off -> Active/Standby` sequences cannot race
     * with a queued `ACTION_IDLE`; [onStartCommand] always calls [enterForeground] before reconciling.
     * Safe from any thread; returns false when Android refuses a background service start.
     */
    internal fun update(context: Context, mode: KeepAliveMode): Boolean = try {
      when (mode) {
        KeepAliveMode.Active -> context.startForegroundService(intent(context, ACTION_BUSY))
        KeepAliveMode.Standby -> context.startForegroundService(intent(context, ACTION_STANDBY))
        KeepAliveMode.Off -> context.startService(intent(context, ACTION_IDLE))
      }
      true
    } catch (error: IllegalStateException) {
      Log.w(TAG, "AgentService.update($mode) refused", error)
      false
    }
  }
}
