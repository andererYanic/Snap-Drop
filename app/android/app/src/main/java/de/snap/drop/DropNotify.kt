package de.snap.drop

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.text.format.Formatter
import androidx.core.app.NotificationCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.lang.ref.WeakReference
import java.util.concurrent.ConcurrentHashMap

/**
 * Snap-Drop-Angebote, wenn die App nicht im Vordergrund ist (geschlossen oder im Hintergrund):
 * Mitteilung mit „Annehmen“/„Ablehnen“, auf Wunsch zusätzlich als Popup über anderen Apps
 * ([DropOfferActivity], braucht „Über anderen Apps einblenden“). Einmal je Prozess installiert.
 */
object DropNotify {
  const val CH_SERVICE = "drop_bg"
  const val CH_OFFERS = "drop_offers"
  private const val NOTE_OFFER = 4200
  private const val NOTE_DONE = 4600
  private const val NOTE_CLIP = 4099
  private const val NOTE_SENT = 5000
  const val K_POPUP = "popup"

  @Volatile private var installed = false
  private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
  private val names = ConcurrentHashMap<Long, String>()
  /** Letzte Fortschrittsmitteilung je Übertragung (höchstens eine je Sekunde). */
  private val lastProgress = ConcurrentHashMap<Long, Long>()
  /** Laufende Sendungen (für den Sendedienst und seine Mitteilung). */
  private val sending = java.util.Collections.synchronizedSet(mutableSetOf<Long>())
  /** Gerade gezeigtes Popup (zum Schließen, wenn das Angebot wegfällt). */
  @Volatile var popup: WeakReference<DropOfferActivity>? = null

  fun install(ctx: Context) {
    if (installed) return
    installed = true
    val app = ctx.applicationContext
    ensureChannels(app)
    CoreHolder.addListener("drop-notify") { onEvent(app, it) }
  }

  fun popupWanted(ctx: Context) = DropWake.prefs(ctx).getBoolean(K_POPUP, false)

  fun canPopup(ctx: Context) = Build.VERSION.SDK_INT < 23 || Settings.canDrawOverlays(ctx)

  fun ensureChannels(ctx: Context) {
    if (Build.VERSION.SDK_INT < 26) return
    val nm = ctx.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
    nm.createNotificationChannel(
      NotificationChannel(CH_SERVICE, ctx.getString(R.string.drop_bg_channel), NotificationManager.IMPORTANCE_LOW).apply {
        setShowBadge(false)
      },
    )
    nm.createNotificationChannel(
      NotificationChannel(CH_OFFERS, ctx.getString(R.string.drop_offer_channel), NotificationManager.IMPORTANCE_HIGH).apply {
        // Auf dem Sperrbildschirm ohne Namen und Dateien
        lockscreenVisibility = android.app.Notification.VISIBILITY_PRIVATE
      },
    )
  }

  fun notify(ctx: Context, id: Int, n: android.app.Notification) {
    try {
      (ctx.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager).notify(id, n)
    } catch (_: SecurityException) {
      // Mitteilungen nicht erlaubt (Android 13+): still bleiben
    }
  }

  private fun cancel(ctx: Context, note: Int) {
    (ctx.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager).cancel(note)
  }

  private fun noteId(id: Long) = NOTE_OFFER + (id % 400).toInt()

  private fun onEvent(ctx: Context, json: String) {
    val ev = try { JSONObject(json) } catch (_: Throwable) { return }
    val id = ev.optLong("id", -1)
    when (ev.optString("type")) {
      // Eigenes Gerät hat etwas in die Zwischenablage gelegt (Recht vom Nutzer vergeben)
      // Gerät finden: ein eigenes Gerät lässt dieses klingeln (secs == 0: aufhören)
      "Ring" -> RingAlarm.handle(ctx, ev.optString("name"), ev.optInt("secs", 0))
      "DropOffer" -> {
        val contact = ev.optString("contact").takeIf { it.isNotEmpty() && it != "null" }
        val name = contact ?: ev.optString("name")
        names[id] = name
        // Während der Mensch entscheidet, Verbindung auch im Standby halten
        TransferLocks.offer(ctx, id)
        if (!MainActivity.visible) showOffer(ctx, id, name, contact != null, ev)
      }
      "DropOfferClosed" -> {
        TransferLocks.release(id)
        cancel(ctx, noteId(id))
        closePopup(id)
      }
      // Fortschritt für Empfänger und Sender immer als Mitteilung (auch bei geöffneter App)
      "DropProgress" -> {
        val incoming = ev.optBoolean("incoming")
        if (!incoming && sending.add(id)) DropSendService.start(ctx)
        // Prozessor und WLAN wach halten, auch bei ausgeschaltetem Bildschirm
        TransferLocks.transfer(ctx, id)
        val now = System.currentTimeMillis()
        val done = ev.optLong("done_bytes")
        val total = ev.optLong("total_bytes")
        if (now - (lastProgress[id] ?: 0L) > 1000 || (total > 0 && done >= total)) {
          lastProgress[id] = now
          if (incoming) showProgress(ctx, id, done, total) else showSendProgress(ctx, done, total)
        }
      }
      "DropFinished" -> {
        lastProgress.remove(id)
        TransferLocks.release(id)
        if (ev.optBoolean("incoming")) {
          cancel(ctx, noteId(id))
          closePopup(id)
          names.remove(id)
          showFinished(ctx, id, ev)
        } else {
          sending.remove(id)
          showSent(ctx, id, ev)
          if (sending.isEmpty()) {
            DropSendService.stop(ctx)
            cancel(ctx, DropSendService.NOTE_SEND)
          }
        }
      }
    }
  }

  /**
   * Formate des Angebots: Dateiendungen der (bis zu drei) Namen, z. B. „ZIP, DOCX“; ohne Endung die
   * grobe Art (Bild, Video, PDF …). Endungen sind schon bereinigt (Kern); hier nur Buchstaben und
   * Ziffern, höchstens 5 Zeichen.
   */
  fun formats(ctx: Context, ev: JSONObject, files: Int): String {
    val names = ev.optJSONArray("names")
    val out = mutableListOf<String>()
    if (names != null) for (i in 0 until minOf(names.length(), 3)) {
      val n = names.optString(i)
      val ext = n.substringAfterLast('.', "").takeIf { it.isNotEmpty() && it.length <= 5 && it.all(Char::isLetterOrDigit) && n.indexOf('.') > 0 }
      if (ext != null) out.add(ext.uppercase())
    }
    if (out.isEmpty()) {
      val kinds = ev.optJSONArray("kinds")
      if (kinds != null) for (i in 0 until kinds.length()) {
        when (kinds.optString(i)) {
          "image" -> out.add(ctx.getString(R.string.drop_kind_image))
          "video" -> out.add(ctx.getString(R.string.drop_kind_video))
          "audio" -> out.add(ctx.getString(R.string.drop_kind_audio))
          "pdf" -> out.add("PDF")
          "archive" -> out.add(ctx.getString(R.string.drop_kind_archive))
        }
      }
    }
    val uniq = out.distinct()
    val more = if (files > 3 && uniq.isNotEmpty()) " …" else ""
    return uniq.joinToString(", ") + more
  }

  /** Text des Angebots: was (Link, Text oder Dateien mit Format), wie groß – bei Fremden der Prüfcode. */
  fun describe(ctx: Context, files: Int, total: Long, contact: Boolean, code: String, ev: JSONObject? = null): Pair<String, String> {
    val what = if (files == 0) {
      // Link oder Text (am Ereignis erkannt: Link nur http/https)
      val isLink = ev != null && safeLink(ev) != null ||
        ev?.optJSONArray("kinds")?.let { k -> (0 until k.length()).any { k.optString(it) == "link" } } == true
      ctx.getString(if (isLink) R.string.drop_offer_link else R.string.drop_offer_text)
    } else {
      val fmt = ev?.let { formats(ctx, it, files) }.orEmpty()
      val size = Formatter.formatShortFileSize(ctx, total)
      ctx.getString(
        R.string.drop_offer_files,
        ctx.resources.getQuantityString(R.plurals.drop_files, files, files),
        if (fmt.isEmpty()) size else "$fmt · $size",
      )
    }
    val full = if (contact) what else what + "\n" + ctx.getString(R.string.drop_offer_code, code)
    return what to full
  }

  /** Geteilter Link, nur http(s) mit Rechner (der Kern prüft bereits; hier zur Sicherheit erneut). */
  fun safeLink(ev: JSONObject): String? {
    val raw = ev.optString("link").takeIf { ev.has("link") && !ev.isNull("link") }?.take(2048) ?: return null
    val u = Uri.parse(raw)
    return raw.takeIf { (u.scheme == "https" || u.scheme == "http") && !u.host.isNullOrEmpty() }
  }

  /** Bis zu drei Dateinamen untereinander, „und n weitere“ darunter; leer bei Text/Link. */
  private fun fileNames(ctx: Context, ev: JSONObject, files: Int): String {
    val arr = ev.optJSONArray("names") ?: return ""
    val list = (0 until minOf(arr.length(), 3)).map { arr.optString(it).take(120) }.filter { it.isNotBlank() }
    if (list.isEmpty()) return ""
    val more = files - list.size
    return (list + if (more > 0) listOf(ctx.resources.getQuantityString(R.plurals.drop_more, more, more)) else emptyList())
      .joinToString("\n")
  }

  private fun respondIntent(ctx: Context, id: Long, accept: Boolean): PendingIntent {
    val i = Intent(ctx, DropActionReceiver::class.java).putExtra("id", id).putExtra("accept", accept)
    return PendingIntent.getBroadcast(ctx, (id * 2 + if (accept) 1 else 0).toInt(), i, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
  }

  private fun openApp(ctx: Context): PendingIntent = PendingIntent.getActivity(
    ctx, 2, Intent(ctx, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), PendingIntent.FLAG_IMMUTABLE,
  )

  private fun showOffer(ctx: Context, id: Long, name: String, contact: Boolean, ev: JSONObject) {
    val files = ev.optInt("files")
    val total = ev.optLong("total")
    val code = ev.optString("code")
    val (what, text) = describe(ctx, files, total, contact, code, ev)
    // Dateinamen (bereinigt vom Kern): nur in der privaten Fassung bzw. im entsperrten Popup
    val names = fileNames(ctx, ev, files)
    val textWithNames = if (names.isEmpty()) text else "$names\n\n$text"
    val public = NotificationCompat.Builder(ctx, CH_OFFERS)
      .setSmallIcon(R.mipmap.ic_launcher)
      .setContentTitle(ctx.getString(R.string.drop_share))
      .setContentText(ctx.getString(R.string.drop_offer_locked))
      .build()
    val n = NotificationCompat.Builder(ctx, CH_OFFERS)
      .setSmallIcon(R.mipmap.ic_launcher)
      .setContentTitle(name)
      .setContentText(what)
      .setStyle(NotificationCompat.BigTextStyle().bigText(textWithNames))
      .setContentIntent(openApp(ctx))
      .setPublicVersion(public)
      .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
      .setPriority(NotificationCompat.PRIORITY_HIGH)
      .setCategory(NotificationCompat.CATEGORY_MESSAGE)
      .setTimeoutAfter(120_000)
      .addAction(0, ctx.getString(R.string.drop_decline), respondIntent(ctx, id, false))
      .addAction(0, ctx.getString(R.string.drop_accept), respondIntent(ctx, id, true))
      .build()
    notify(ctx, noteId(id), n)
    // Auf Wunsch zusätzlich als Fenster über der gerade genutzten App (bzw. dem Sperrbildschirm)
    if (popupWanted(ctx) && canPopup(ctx)) {
      try {
        ctx.startActivity(
          Intent(ctx, DropOfferActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
            .putExtra("id", id)
            .putExtra("name", name)
            .putExtra("text", text)
            .putExtra("names", names)
            .putExtra("link", safeLink(ev)),
        )
      } catch (e: Throwable) {
        android.util.Log.w("SnapDrop", "Popup nicht möglich: ${e.message}")
      }
    }
  }

  private fun showProgress(ctx: Context, id: Long, done: Long, total: Long) {
    val n = NotificationCompat.Builder(ctx, CH_SERVICE)
      .setSmallIcon(R.mipmap.ic_launcher)
      .setContentTitle(names[id] ?: ctx.getString(R.string.drop_share))
      .setContentText(progressText(ctx, R.string.drop_receiving, done, total))
      .setProgress(1000, if (total > 0) (done * 1000 / total).toInt() else 0, total <= 0)
      .setOngoing(true)
      .setOnlyAlertOnce(true)
      .addAction(0, ctx.getString(R.string.drop_cancel), respondIntent(ctx, id, false))
      .build()
    notify(ctx, noteId(id), n)
  }

  /** „Empfange … 12 MB von 40 MB“ */
  private fun progressText(ctx: Context, label: Int, done: Long, total: Long): String =
    if (total > 0) "${ctx.getString(label)}  ${Formatter.formatShortFileSize(ctx, done)} / ${Formatter.formatShortFileSize(ctx, total)}"
    else ctx.getString(label)

  /** Fortschritt aller laufenden Sendungen in der Mitteilung des Sendedienstes. */
  private fun showSendProgress(ctx: Context, done: Long, total: Long) {
    val n = NotificationCompat.Builder(ctx, CH_SERVICE)
      .setSmallIcon(R.mipmap.ic_launcher)
      .setContentTitle(ctx.getString(R.string.drop_share))
      .setContentText(progressText(ctx, R.string.drop_sending, done, total))
      .setProgress(1000, if (total > 0) (done * 1000 / total).toInt() else 0, total <= 0 || done == 0L)
      .setOngoing(true)
      .setOnlyAlertOnce(true)
      .setContentIntent(openApp(ctx))
      .build()
    notify(ctx, DropSendService.NOTE_SEND, n)
  }

  /** Sendung beendet: kurze Mitteilung (verschwindet nach einer Minute). */
  private fun showSent(ctx: Context, id: Long, ev: JSONObject) {
    val peer = ev.optString("peer").take(64)
    val ok = ev.optBoolean("ok")
    val text = if (ok) ctx.getString(R.string.drop_sent, peer)
    else ctx.getString(R.string.drop_send_failed, peer, ev.optString("error").take(200))
    val n = NotificationCompat.Builder(ctx, CH_SERVICE)
      .setSmallIcon(R.mipmap.ic_launcher)
      .setContentTitle(ctx.getString(R.string.drop_share))
      .setContentText(text)
      .setAutoCancel(true)
      .setTimeoutAfter(60_000)
      .setContentIntent(openApp(ctx))
      .build()
    notify(ctx, NOTE_SENT + (id % 400).toInt(), n)
  }

  /**
   * Antippen nach dem Empfang: eine Datei mit einer passenden App öffnen (Adresse aus Androids
   * Mediensystem, nur lesend freigegeben), mehrere: die Drop-App.
   */
  private fun openReceived(ctx: Context, id: Long, files: List<String>): PendingIntent {
    if (files.size != 1) return openApp(ctx)
    val i = Saver.viewIntent(ctx, files[0]) ?: return openApp(ctx)
    return PendingIntent.getActivity(ctx, 10_000 + (id % 400).toInt(), i, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
  }

  private fun showFinished(ctx: Context, id: Long, ev: JSONObject) {
    val peer = ev.optString("peer")
    val received = ev.optJSONArray("files")?.let { a -> (0 until a.length()).map { a.optString(it) }.filter { it.startsWith("content://") || it.startsWith("/") } }.orEmpty()
    val b = NotificationCompat.Builder(ctx, CH_OFFERS)
      .setSmallIcon(R.mipmap.ic_launcher)
      .setContentTitle(ctx.getString(R.string.drop_share))
      .setAutoCancel(true)
      .setContentIntent(if (ev.optBoolean("ok") && received.isNotEmpty()) openReceived(ctx, id, received) else openApp(ctx))
    if (!ev.optBoolean("ok")) {
      b.setContentText(ctx.getString(R.string.drop_failed, ev.optString("error").take(200)))
    } else {
      val text = ev.optString("text").takeIf { ev.has("text") && !ev.isNull("text") }
      val link = ev.optString("link").takeIf { ev.has("link") && !ev.isNull("link") }
      if (text != null) {
        // Text immer in die Zwischenablage (Schreiben ist auch im Hintergrund erlaubt)
        try {
          (ctx.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager).setPrimaryClip(ClipData.newPlainText("Snap Drop", text))
        } catch (_: Throwable) {}
        b.setContentText(ctx.getString(if (link != null) R.string.drop_link_copied else R.string.drop_text_copied, peer))
        val uri = link?.let { Uri.parse(it) }
        if (uri != null && (uri.scheme == "https" || uri.scheme == "http") && !uri.host.isNullOrEmpty()) {
          val view = Intent(Intent.ACTION_VIEW, uri).addCategory(Intent.CATEGORY_BROWSABLE).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
          b.addAction(0, ctx.getString(R.string.drop_open), PendingIntent.getActivity(ctx, 3, view, PendingIntent.FLAG_IMMUTABLE))
        }
      } else {
        val n = received.size
        b.setContentText(ctx.getString(R.string.drop_saved, ctx.resources.getQuantityString(R.plurals.drop_files, n, n), peer))
        if (n > 0) {
          b.addAction(0, ctx.getString(if (n == 1) R.string.drop_open else R.string.drop_show), openReceived(ctx, id, received))
          // Bei einer Datei: Name in der aufgeklappten Mitteilung
          if (n == 1) b.setStyle(NotificationCompat.BigTextStyle().bigText(
            ctx.getString(R.string.drop_saved, ctx.resources.getQuantityString(R.plurals.drop_files, n, n), peer) + "\n" + received[0].substringAfterLast('/')))
        }
      }
    }
    notify(ctx, NOTE_DONE + (id % 400).toInt(), b.build())
  }

  private fun closePopup(id: Long) {
    val a = popup?.get() ?: return
    if (a.offerId == id) a.runOnUiThread { a.finish() }
  }

  /** Antwort aus Mitteilung oder Popup (bei laufender Übertragung: abbrechen). */
  fun respond(ctx: Context, id: Long, accept: Boolean) {
    if (id < 0) return
    cancel(ctx, noteId(id))
    closePopup(id)
    val app = ctx.applicationContext
    scope.launch {
      try {
        val core = CoreHolder.get(app)
        if (accept) {
          core.request("""{"DropRespond":{"id":$id,"accept":true,"block":false}}""")
        } else {
          // Ablehnen bzw. – läuft die Übertragung schon – abbrechen
          core.request("""{"DropCancel":{"id":$id}}""")
        }
      } catch (e: Throwable) {
        android.util.Log.w("SnapDrop", "Antwort nicht übermittelt: ${e.message}")
      }
    }
  }
}

/** Knöpfe der Mitteilung (nur von der eigenen App aufrufbar). */
class DropActionReceiver : BroadcastReceiver() {
  override fun onReceive(ctx: Context, intent: Intent) {
    DropNotify.respond(ctx, intent.getLongExtra("id", -1), intent.getBooleanExtra("accept", false))
  }
}
