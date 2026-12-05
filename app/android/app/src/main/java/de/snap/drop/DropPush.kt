package de.snap.drop

import android.app.BroadcastOptions
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Binder
import android.os.Build
import android.os.IBinder
import java.security.SecureRandom
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONObject

/**
 * Snap Drop im Hintergrund: Wecken über UnifiedPush (siehe `crates/snap-drop/src/push.rs`).
 *
 * - Ohne Google-Dienste: Der Nutzer wählt selbst einen Push-Verteiler (z. B. ntfy). Snap spricht
 *   ihn direkt über die Intents der UnifiedPush-Spezifikation an, ohne Bibliothek.
 * - Je Kontakt (nur „von überall“ erlaubt) eine eigene Anmeldung mit geheimem Zufalls-Token; die
 *   Push-Adresse übergibt der Kern nur diesem Kontakt (gegenseitig geprüft).
 * - Eingehende Nachrichten sind feindlich: unbekannte Tokens werden ignoriert (andere Apps können
 *   unseren Empfänger aufrufen), die 10 Byte müssen das aktuelle Weck-Tag genau dieses Kontakts
 *   tragen (wie bei Bluetooth), danach gilt dieselbe Drosselung wie dort.
 */
object DropPush {
  private const val REGISTER = "org.unifiedpush.android.distributor.REGISTER"
  private const val UNREGISTER = "org.unifiedpush.android.distributor.UNREGISTER"
  private const val MESSAGE_ACK = "org.unifiedpush.android.distributor.MESSAGE_ACK"
  const val NEW_ENDPOINT = "org.unifiedpush.android.connector.NEW_ENDPOINT"
  const val REGISTRATION_FAILED = "org.unifiedpush.android.connector.REGISTRATION_FAILED"
  const val UNREGISTERED = "org.unifiedpush.android.connector.UNREGISTERED"
  const val MESSAGE = "org.unifiedpush.android.connector.MESSAGE"
  private const val FEATURE_BYTES = "org.unifiedpush.android.distributor.feature.BYTES_MESSAGE"

  private const val PREFS = "snap_drop_push"
  private const val K_ENABLED = "enabled"
  private const val K_DIST = "distributor"
  private const val P_TOKEN = "t:" // + Token → Kontakt
  private const val P_CONTACT = "c:" // + Kontakt → Token
  private const val P_REGISTERED = "r:" // + Kontakt → letzte Anmeldung (ms)
  private const val REREGISTER_MS = 24 * 3_600_000L
  private const val MAX_ENDPOINT = 512
  private const val MAX_CONTACTS = 200

  private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
  private val lock = Mutex()
  private val random = SecureRandom()

  private fun prefs(ctx: Context) = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

  /** Installierte Push-Verteiler (Paketnamen). */
  fun distributors(ctx: Context): List<String> = try {
    @Suppress("DEPRECATION")
    ctx.packageManager.queryBroadcastReceivers(Intent(REGISTER), 0)
      .filter { it.activityInfo.exported && it.activityInfo.packageName != ctx.packageName }
      .map { it.activityInfo.packageName }
      .distinct()
  } catch (_: Throwable) {
    emptyList()
  }

  /** Gewählter Verteiler: der zuletzt benutzte, solange installiert, sonst der erste. */
  private fun distributor(ctx: Context): String? {
    val all = distributors(ctx)
    val saved = prefs(ctx).getString(K_DIST, null)
    return if (saved != null && saved in all) saved else all.firstOrNull()
  }

  fun distributorLabel(ctx: Context): String? {
    val pkg = distributor(ctx) ?: return null
    return try {
      val pm = ctx.packageManager
      pm.getApplicationLabel(pm.getApplicationInfo(pkg, 0)).toString().take(40)
    } catch (_: Throwable) {
      pkg
    }
  }

  fun enabled(ctx: Context) = prefs(ctx).getBoolean(K_ENABLED, false)

  /** Wirksam nur zusammen mit „Im Hintergrund empfangen“. */
  private fun active(ctx: Context) = enabled(ctx) && DropWake.prefs(ctx).getBoolean(DropWake.K_ENABLED, false)

  fun setEnabled(ctx: Context, on: Boolean) {
    prefs(ctx).edit().putBoolean(K_ENABLED, on).apply()
    syncAsync(ctx)
  }

  fun syncAsync(ctx: Context) {
    val app = ctx.applicationContext
    scope.launch {
      try {
        sync(app)
      } catch (e: Throwable) {
        android.util.Log.w("SnapDrop", "Push abgleichen: ${e.message}")
      }
    }
  }

  fun contactFor(ctx: Context, token: String): String? =
    if (token.length in 16..128) prefs(ctx).getString(P_TOKEN + token, null) else null

  /**
   * Anmeldungen an Kontakte und Einstellung angleichen: neue Kontakte anmelden, entfernte bzw.
   * nicht mehr „von überall“ erlaubte abmelden (ihre Adresse verfällt beim Verteiler).
   */
  suspend fun sync(ctx: Context) = lock.withLock {
    val p = prefs(ctx)
    val dist = if (active(ctx)) distributor(ctx) else null
    val registered = p.all.keys.filter { it.startsWith(P_CONTACT) }.map { it.removePrefix(P_CONTACT) }
    // Nie eingeschaltet und nichts angemeldet: den Kern gar nicht erst anfassen
    if (dist == null && registered.isEmpty()) return@withLock
    val core = CoreHolder.get(ctx)
    val wanted: Set<String> = if (dist == null) {
      emptySet()
    } else {
      val res = JSONObject(core.request("\"DropContacts\""))
      val arr = res.optJSONObject("DropContacts")?.optJSONArray("contacts")
      buildSet {
        for (i in 0 until minOf(arr?.length() ?: 0, MAX_CONTACTS)) {
          val c = arr!!.optJSONObject(i) ?: continue
          if (c.optBoolean("remote_ok")) add(c.optString("key"))
        }
      }
    }
    val oldDist = p.getString(K_DIST, null)
    for (contact in registered) {
      if (contact in wanted && dist == oldDist) continue
      val token = p.getString(P_CONTACT + contact, null) ?: continue
      if (oldDist != null) send(ctx, unregisterIntent(ctx, oldDist, token))
      forget(ctx, contact, token)
      // Kontakt gibt es vielleicht nicht mehr – dann ist nichts zurückzunehmen
      try {
        core.request(JSONObject().put("DropPushEndpoint", JSONObject().put("contact", contact).put("url", JSONObject.NULL)).toString())
      } catch (_: Throwable) {}
    }
    if (dist == null) return@withLock
    p.edit().putString(K_DIST, dist).apply()
    val now = System.currentTimeMillis()
    for (contact in wanted) {
      var token = p.getString(P_CONTACT + contact, null)
      if (token != null && now - p.getLong(P_REGISTERED + contact, 0) < REREGISTER_MS) continue
      if (token == null) {
        token = ByteArray(32).also { random.nextBytes(it) }.joinToString("") { "%02x".format(it) }
        p.edit().putString(P_TOKEN + token, contact).putString(P_CONTACT + contact, token).apply()
      }
      p.edit().putLong(P_REGISTERED + contact, now).apply()
      send(ctx, registerIntent(ctx, dist, token))
    }
  }

  private fun forget(ctx: Context, contact: String, token: String) {
    prefs(ctx).edit().remove(P_TOKEN + token).remove(P_CONTACT + contact).remove(P_REGISTERED + contact).apply()
  }

  /** Nur für Android < 14: weist den Verteiler auf unser Paket hin (ab 14: geteilte Identität). */
  private fun identity(ctx: Context): PendingIntent =
    PendingIntent.getBroadcast(ctx, 0, Intent("org.unifiedpush.dummy_app"), PendingIntent.FLAG_IMMUTABLE)

  private fun registerIntent(ctx: Context, dist: String, token: String) = Intent(REGISTER).setPackage(dist)
    .putExtra("token", token)
    .putExtra("features", arrayOf(FEATURE_BYTES))
    .putExtra("application", ctx.packageName)
    .putExtra("pi", identity(ctx))
    .putExtra("message", "Snap Drop")

  private fun unregisterIntent(ctx: Context, dist: String, token: String) = Intent(UNREGISTER).setPackage(dist)
    .putExtra("token", token)
    .putExtra("pi", identity(ctx))

  private fun send(ctx: Context, i: Intent) {
    try {
      if (Build.VERSION.SDK_INT >= 34) {
        ctx.sendBroadcast(i, null, BroadcastOptions.makeBasic().setShareIdentityEnabled(true).toBundle())
      } else {
        ctx.sendBroadcast(i)
      }
    } catch (e: Throwable) {
      android.util.Log.w("SnapDrop", "Push-Verteiler: ${e.message}")
    }
  }

  fun ack(ctx: Context, token: String, id: String?) {
    val dist = prefs(ctx).getString(K_DIST, null) ?: return
    if (id == null || id.length > 256) return
    send(ctx, Intent(MESSAGE_ACK).setPackage(dist).putExtra("token", token).putExtra("id", id))
  }

  /** Neue Adresse vom Verteiler → an den Kern (prüft sie und übergibt sie dem Kontakt). */
  fun onEndpoint(ctx: Context, contact: String, endpoint: String?, done: () -> Unit) {
    if (endpoint != null && (endpoint.length > MAX_ENDPOINT || !endpoint.startsWith("https://"))) {
      done()
      return
    }
    scope.launch {
      try {
        val url: Any = endpoint ?: JSONObject.NULL
        CoreHolder.get(ctx.applicationContext)
          .request(JSONObject().put("DropPushEndpoint", JSONObject().put("contact", contact).put("url", url)).toString())
      } catch (e: Throwable) {
        android.util.Log.w("SnapDrop", "Push-Adresse: ${e.message}")
      } finally {
        done()
      }
    }
  }

  /** Verteiler hat die Anmeldung beendet oder abgelehnt. */
  fun onGone(ctx: Context, contact: String, token: String, done: () -> Unit) {
    forget(ctx, contact, token)
    onEndpoint(ctx, contact, null, done)
  }

  /** Weck-Nachricht: genau 10 Byte, Version 1, Merkmale 0, aktuelles Tag dieses Kontakts. */
  fun verify(ctx: Context, contact: String, data: ByteArray?): String? {
    if (!active(ctx)) return null
    if (data == null || data.size != 10 || data[0] != 1.toByte() || data[1] != 0.toByte()) return null
    return DropWake.matchContact(ctx, contact, data.copyOfRange(2, 10))
  }
}

/** Zustellungen des Push-Verteilers (exportiert: Eingaben gelten als feindlich, siehe [DropPush]). */
class DropPushReceiver : BroadcastReceiver() {
  override fun onReceive(ctx: Context, intent: Intent) {
    try {
      val token = intent.getStringExtra("token") ?: return
      val contact = DropPush.contactFor(ctx, token) ?: return
      when (intent.action) {
        DropPush.NEW_ENDPOINT -> {
          DropPush.ack(ctx, token, intent.getStringExtra("id"))
          val endpoint = intent.getStringExtra("endpoint") ?: return
          val pending = goAsync()
          DropPush.onEndpoint(ctx, contact, endpoint) { pending.finish() }
        }
        DropPush.UNREGISTERED, DropPush.REGISTRATION_FAILED -> {
          val pending = goAsync()
          DropPush.onGone(ctx, contact, token) { pending.finish() }
        }
        DropPush.MESSAGE -> {
          DropPush.ack(ctx, token, intent.getStringExtra("id"))
          val name = DropPush.verify(ctx, contact, intent.getByteArrayExtra("bytesMessage")) ?: return
          if (DropWake.allowWake(ctx)) DropBgService.wake(ctx, name, raised = true)
        }
      }
    } catch (e: Throwable) {
      android.util.Log.w("SnapDrop", "Push: ${e.message}")
    }
  }
}

/**
 * Laut Spezifikation darf sich der Verteiler kurz an diesen Dienst binden, um die App in den
 * Vordergrund zu heben – nur dann darf Android 12+ den Empfangsdienst aus dem Hintergrund starten.
 * Er tut sonst nichts.
 */
class DropPushRaiseService : Service() {
  override fun onBind(intent: Intent?): IBinder = binder

  private companion object {
    val binder = Binder()
  }
}
