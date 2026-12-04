package de.snap.drop

import android.content.Context
import android.net.wifi.WifiManager
import android.os.Build
import android.os.PowerManager
import java.util.concurrent.ConcurrentHashMap

/**
 * Hält Prozessor und WLAN wach, solange ein Snap-Drop-Angebot offen ist oder eine Übertragung
 * läuft – auch bei ausgeschaltetem Bildschirm. Ohne das legt Android im Standby den Prozessor
 * schlafen und schaltet das WLAN in den Stromsparmodus; die Übertragung stockt oder bricht ab.
 *
 * - Je Übertragung gezählt; frei, sobald keine mehr läuft.
 * - Sicherheitsnetz: jede Sperre hat eine Höchstdauer (wird bei Fortschritt verlängert), damit
 *   ein hängengebliebener Vorgang den Akku nicht leert.
 */
object TransferLocks {
  private const val OFFER_MS = 3 * 60 * 1000L
  private const val TRANSFER_MS = 10 * 60 * 1000L

  private val active = ConcurrentHashMap<Long, Long>() // Kennung → gültig bis
  private var wake: PowerManager.WakeLock? = null
  private var wifi: WifiManager.WifiLock? = null

  /** Angebot offen (Mensch entscheidet noch): kurz wach halten. */
  fun offer(ctx: Context, id: Long) = hold(ctx, id, OFFER_MS)

  /** Übertragung läuft (bei jedem Fortschritt verlängert). */
  fun transfer(ctx: Context, id: Long) = hold(ctx, id, TRANSFER_MS)

  @Synchronized
  private fun hold(ctx: Context, id: Long, ms: Long) {
    val now = System.currentTimeMillis()
    active[id] = now + ms
    active.entries.removeIf { it.value < now }
    val app = ctx.applicationContext
    try {
      val w = wake ?: (app.getSystemService(Context.POWER_SERVICE) as PowerManager)
        .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "snap:drop-transfer").apply { setReferenceCounted(false) }
      wake = w
      // Mit Zeitlimit: endet von selbst, falls nichts mehr kommt
      w.acquire(ms)
    } catch (e: Throwable) {
      android.util.Log.w("SnapDrop", "Wake-Lock nicht möglich: ${e.message}")
    }
    try {
      val l = wifi ?: run {
        val wm = app.getSystemService(Context.WIFI_SERVICE) as WifiManager
        @Suppress("DEPRECATION")
        val mode = if (Build.VERSION.SDK_INT >= 29) WifiManager.WIFI_MODE_FULL_LOW_LATENCY else WifiManager.WIFI_MODE_FULL_HIGH_PERF
        wm.createWifiLock(mode, "snap:drop-transfer").apply { setReferenceCounted(false) }
      }
      wifi = l
      if (!l.isHeld) l.acquire()
    } catch (e: Throwable) {
      android.util.Log.w("SnapDrop", "WLAN-Sperre nicht möglich: ${e.message}")
    }
  }

  /** Angebot bzw. Übertragung beendet. */
  @Synchronized
  fun release(id: Long) {
    active.remove(id)
    val now = System.currentTimeMillis()
    active.entries.removeIf { it.value < now }
    if (active.isEmpty()) {
      try { wake?.takeIf { it.isHeld }?.release() } catch (_: Throwable) {}
      try { wifi?.takeIf { it.isHeld }?.release() } catch (_: Throwable) {}
    }
  }
}
