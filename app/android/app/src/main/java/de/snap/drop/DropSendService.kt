package de.snap.drop

import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat

/**
 * Hält Snap am Leben, solange Snap Drop sendet: Wechselt man während einer langen Übertragung in
 * eine andere App, hält Android Snap sonst nach einer Weile an und die Übertragung stockt. Die
 * Mitteilung zeigt den Fortschritt (aktualisiert von [DropNotify]); nach der letzten Sendung
 * beendet sich der Dienst selbst.
 */
class DropSendService : Service() {
  companion object {
    const val NOTE_SEND = 4098
    @Volatile var running = false
      private set

    fun start(ctx: Context) {
      if (running) return
      try {
        ContextCompat.startForegroundService(ctx, Intent(ctx, DropSendService::class.java))
      } catch (e: Throwable) {
        // Aus dem Hintergrund nicht erlaubt (Android 12+): die Mitteilung zeigt trotzdem den Fortschritt
        android.util.Log.w("SnapDrop", "Sendedienst nicht startbar: ${e.message}")
      }
    }

    fun stop(ctx: Context) {
      if (!running) return
      try {
        ctx.stopService(Intent(ctx, DropSendService::class.java))
      } catch (_: Throwable) {}
    }
  }

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    DropNotify.ensureChannels(this)
    val n = NotificationCompat.Builder(this, DropNotify.CH_SERVICE)
      .setSmallIcon(R.mipmap.ic_launcher)
      .setContentTitle(getString(R.string.drop_sending))
      .setProgress(0, 0, true)
      .setOngoing(true)
      .setOnlyAlertOnce(true)
      .build()
    val type = if (Build.VERSION.SDK_INT >= 29) ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE else 0
    try {
      ServiceCompat.startForeground(this, NOTE_SEND, n, type)
      running = true
    } catch (e: Throwable) {
      android.util.Log.w("SnapDrop", "Sendedienst nicht im Vordergrund: ${e.message}")
      stopSelf()
    }
    return START_NOT_STICKY
  }

  override fun onDestroy() {
    running = false
    super.onDestroy()
  }
}
