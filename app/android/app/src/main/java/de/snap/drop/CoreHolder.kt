package de.snap.drop

import android.content.Context
import android.os.Build
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import org.json.JSONArray
import org.json.JSONObject
import uniffi.snap_drop_ffi.DropCore
import uniffi.snap_drop_ffi.DropCoreOptions
import uniffi.snap_drop_ffi.DropEventListener

/**
 * Der Drop-Kern lebt so lange wie der App-Prozess (auch für den Empfang im Hintergrund).
 *
 * Empfangenes schreibt der Kern in einen privaten Ordner; nach einer erfolgreichen Übertragung
 * legt [Saver] die Dateien in `Download/Snap Drop` ab. Das Ereignis `DropFinished` geht erst danach
 * an die Empfänger – mit den neuen Adressen statt der privaten Pfade.
 */
object CoreHolder {
  @Volatile private var core: DropCore? = null
  @Volatile private var listener: ((String) -> Unit)? = null
  private val extra = ConcurrentHashMap<String, (String) -> Unit>()
  private val filing = Executors.newSingleThreadExecutor()
  @Volatile private var app: Context? = null

  /** Daten des Kerns (Drop-Schlüssel, Speicher, Weck-Schlüssel), privat und ohne Backup. */
  fun dataDir(context: Context) = context.filesDir.absolutePath + "/snap"

  /** Privater Eingang: hier legt der Kern geprüfte Dateien ab, bevor sie verschoben werden. */
  fun inboxDir(context: Context) = context.filesDir.absolutePath + "/inbox"

  @Synchronized
  fun get(context: Context): DropCore {
    core?.let { return it }
    app = context.applicationContext
    System.loadLibrary("snap_drop_ffi")
    val c = DropCore.start(
      DropCoreOptions(
        dataDir = dataDir(context),
        inboxDir = inboxDir(context),
        deviceName = "${Build.MANUFACTURER} ${Build.MODEL}".trim(),
      ),
    )
    c.subscribe(object : DropEventListener {
      override fun onEvent(json: String) = dispatch(json)
    })
    core = c
    return c
  }

  /** Der aktuelle Empfänger der Oberfläche. */
  fun listen(onEvent: (String) -> Unit) {
    listener = onEvent
  }

  /** Weitere Empfänger (Mitteilungen, Hintergrunddienst), unabhängig von der Oberfläche. */
  fun addListener(key: String, onEvent: (String) -> Unit) {
    extra[key] = onEvent
  }

  fun removeListener(key: String) {
    extra.remove(key)
  }

  private fun dispatch(json: String) {
    val ev = try { JSONObject(json) } catch (_: Throwable) { return }
    val ctx = app
    if (ctx != null && ev.optString("type") == "DropFinished" && ev.optBoolean("incoming") && ev.optBoolean("ok")) {
      val files = ev.optJSONArray("files")
      if (files != null && files.length() > 0) {
        // Ablegen kann bei großen Dateien dauern: nicht auf dem Thread des Kerns
        filing.execute {
          val moved = JSONArray()
          for (i in 0 until files.length()) {
            val p = files.optString(i)
            moved.put(Saver.file(ctx, p, inboxDir(ctx)) ?: p)
          }
          ev.put("files", moved)
          deliver(ev.toString())
        }
        return
      }
    }
    deliver(json)
  }

  private fun deliver(json: String) {
    // Aufruf kommt von einem Rust-Thread: niemals eine Ausnahme nach außen lassen.
    try {
      listener?.invoke(json)
    } catch (e: Throwable) {
      android.util.Log.w("SnapDrop", "Ereignis-Empfänger: ${e.message}")
    }
    for (l in extra.values) {
      try {
        l(json)
      } catch (e: Throwable) {
        android.util.Log.w("SnapDrop", "Ereignis-Empfänger: ${e.message}")
      }
    }
  }
}
