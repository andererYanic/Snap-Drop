package de.snap.drop

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Build
import com.facebook.react.bridge.ActivityEventListener
import com.facebook.react.bridge.Arguments
import com.facebook.react.bridge.Promise
import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.bridge.ReactContextBaseJavaModule
import com.facebook.react.bridge.ReactMethod
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

/**
 * Brücke zwischen der Oberfläche (React Native) und dem Drop-Kern (Rust, UniFFI). Gleicher Name
 * und gleiche Befehle wie in Snap (`SnapCore`), damit die Drop-Oberfläche in beiden Apps gleich ist.
 */
class SnapCoreModule(private val ctx: ReactApplicationContext) : ReactContextBaseJavaModule(ctx), ActivityEventListener {
  private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
  private var picking: Promise? = null

  init {
    ctx.addActivityEventListener(this)
  }

  override fun getName() = "SnapCore"

  /** Startet den Kern (falls nötig) und leitet Ereignisse als `snap-event` weiter. */
  @ReactMethod
  fun start(promise: Promise) {
    scope.launch {
      try {
        CoreHolder.get(ctx.applicationContext)
        CoreHolder.listen { json ->
          try {
            if (ctx.hasActiveReactInstance()) ctx.emitDeviceEvent("snap-event", json)
          } catch (e: Throwable) {
            android.util.Log.w("SnapDrop", "Ereignis nicht zustellbar: ${e.message}")
          }
        }
        // Angebote auch zeigen, wenn die App im Hintergrund ist (Mitteilung bzw. Popup)
        DropNotify.install(ctx.applicationContext)
        promise.resolve(1)
      } catch (e: Throwable) {
        promise.reject("start", e.message ?: e.toString(), e)
      }
    }
  }

  /** Ein Befehl an den Kern (JSON hin, JSON zurück). */
  @ReactMethod
  fun request(json: String, promise: Promise) {
    scope.launch {
      try {
        promise.resolve(CoreHolder.get(ctx.applicationContext).request(json))
      } catch (e: Throwable) {
        promise.reject("request", e.message ?: e.toString(), e)
      }
    }
  }

  /** Aus dem „Teilen“-Menü empfangene Inhalte abholen (einmalig): `{ files, text }` oder null. */
  @ReactMethod
  fun takeShare(promise: Promise) {
    ShareInbox.listener = {
      try {
        if (ctx.hasActiveReactInstance()) ctx.emitDeviceEvent("snap-share", "1")
      } catch (_: Throwable) {}
    }
    scope.launch {
      try {
        val r = ShareInbox.take(ctx.applicationContext) ?: return@launch promise.resolve(null)
        val map = Arguments.createMap()
        val arr = Arguments.createArray()
        r.first.forEach { arr.pushString(it) }
        map.putArray("files", arr)
        if (r.second != null) map.putString("text", r.second) else map.putNull("text")
        promise.resolve(map)
      } catch (e: Throwable) {
        promise.reject("share", e.message ?: e.toString(), e)
      }
    }
  }

  /** System-Dateiauswahl (mehrere Dateien); Gewähltes wird in den privaten Cache kopiert. */
  @ReactMethod
  fun pickFiles(promise: Promise) {
    val activity = ctx.currentActivity ?: return promise.reject("pick", "Keine Ansicht")
    picking?.resolve(Arguments.createArray())
    picking = promise
    val i = Intent(Intent.ACTION_OPEN_DOCUMENT)
      .addCategory(Intent.CATEGORY_OPENABLE)
      .setType("*/*")
      .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
    try {
      activity.startActivityForResult(i, PICK)
    } catch (e: Throwable) {
      picking = null
      promise.reject("pick", e.message ?: e.toString())
    }
  }

  override fun onActivityResult(activity: Activity, requestCode: Int, resultCode: Int, data: Intent?) {
    if (requestCode != PICK) return
    val p = picking ?: return
    picking = null
    val uris = mutableListOf<Uri>()
    if (resultCode == Activity.RESULT_OK && data != null) {
      data.clipData?.let { c -> for (i in 0 until c.itemCount) uris.add(c.getItemAt(i).uri) }
      if (uris.isEmpty()) data.data?.let { uris.add(it) }
    }
    scope.launch {
      val arr = Arguments.createArray()
      try {
        ShareInbox.copyPicked(ctx.applicationContext, uris).forEach { arr.pushString(it) }
      } catch (e: Throwable) {
        android.util.Log.w("SnapDrop", "Auswahl nicht lesbar: ${e.message}")
      }
      p.resolve(arr)
    }
  }

  override fun onNewIntent(intent: Intent) {}

  /** Empfangene Datei mit einer passenden App öffnen (nur Adressen aus dem Mediensystem). */
  @ReactMethod
  fun openFile(address: String, promise: Promise) {
    val i = Saver.viewIntent(ctx, address) ?: return promise.reject("open", "Diese Datei lässt sich hier nicht öffnen.")
    try {
      ctx.startActivity(Intent.createChooser(i, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
      promise.resolve(null)
    } catch (e: Throwable) {
      promise.reject("open", e.message ?: e.toString())
    }
  }

  /** Link mit der Standard-App öffnen – nur http/https (nie intent:, file:, javascript: …). */
  @ReactMethod
  fun openLink(url: String, promise: Promise) {
    val u = try { Uri.parse(url) } catch (e: Throwable) { null }
    if (u == null || (u.scheme != "https" && u.scheme != "http") || u.host.isNullOrEmpty() || url.length > 4096) {
      return promise.reject("link", "Nur Web-Links lassen sich öffnen.")
    }
    try {
      ctx.startActivity(Intent(Intent.ACTION_VIEW, u).addCategory(Intent.CATEGORY_BROWSABLE).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
      promise.resolve(null)
    } catch (e: android.content.ActivityNotFoundException) {
      promise.reject("noapp", "Keine App für diesen Link installiert.")
    } catch (e: Throwable) {
      promise.reject("link", e.message ?: e.toString())
    }
  }

  /** Text in die Zwischenablage (höchstens 100 000 Zeichen). */
  @ReactMethod
  fun copyText(text: String, promise: Promise) {
    try {
      val cm = ctx.getSystemService(android.content.Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager
      cm.setPrimaryClip(android.content.ClipData.newPlainText("Snap Drop", text.take(100_000)))
      promise.resolve(null)
    } catch (e: Throwable) {
      promise.reject("copy", e.message ?: e.toString())
    }
  }

  /** Kurze Vibration über das System (ohne Berechtigung). */
  @ReactMethod
  fun haptic(kind: String) {
    val view = ctx.currentActivity?.window?.decorView ?: return
    val c = when (kind) {
      "tick" -> android.view.HapticFeedbackConstants.CLOCK_TICK
      "confirm" -> if (Build.VERSION.SDK_INT >= 30) android.view.HapticFeedbackConstants.CONFIRM else android.view.HapticFeedbackConstants.VIRTUAL_KEY
      else -> android.view.HapticFeedbackConstants.LONG_PRESS
    }
    view.post { view.performHapticFeedback(c) }
  }

  /** Einstellungen der Oberfläche (Sprache) – nur Text, lokal. */
  @ReactMethod
  fun getPref(key: String, promise: Promise) {
    promise.resolve(ctx.getSharedPreferences("snap-ui", 0).getString(key.take(64), null))
  }

  @ReactMethod
  fun setPref(key: String, value: String) {
    ctx.getSharedPreferences("snap-ui", 0).edit().putString(key.take(64), value.take(256)).apply()
  }

  // Für NativeEventEmitter erforderlich (keine Logik nötig).
  @ReactMethod fun addListener(@Suppress("UNUSED_PARAMETER") eventName: String) {}
  @ReactMethod fun removeListeners(@Suppress("UNUSED_PARAMETER") count: Double) {}

  companion object {
    private const val PICK = 4711
  }
}
