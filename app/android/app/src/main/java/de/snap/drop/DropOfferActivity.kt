package de.snap.drop

import android.app.Activity
import android.app.AlertDialog
import android.os.Build
import android.os.Bundle
import android.view.WindowManager
import java.lang.ref.WeakReference

/**
 * Snap-Drop-Angebot als Fenster über der gerade genutzten App bzw. dem Sperrbildschirm
 * (Einstellung „Anfragen als Popup zeigen“). Nur von der eigenen App startbar; die Antwort
 * geht wie bei der Mitteilung an [DropNotify.respond].
 *
 * Dateinamen erscheinen nur bei entsperrtem Gerät (auf dem Sperrbildschirm könnte sie jeder
 * lesen); wird währenddessen entsperrt, ergänzt das Fenster sie.
 */
class DropOfferActivity : Activity() {
  var offerId = -1L
    private set
  private var dialog: AlertDialog? = null

  private val unlocked = object : android.content.BroadcastReceiver() {
    override fun onReceive(c: android.content.Context, i: android.content.Intent) {
      if (i.action == android.content.Intent.ACTION_USER_PRESENT) refresh()
    }
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    // Nur vom System (nicht exportiert): keine fremde App kann das Fenster „entsperren“
    androidx.core.content.ContextCompat.registerReceiver(
      this, unlocked, android.content.IntentFilter(android.content.Intent.ACTION_USER_PRESENT),
      androidx.core.content.ContextCompat.RECEIVER_NOT_EXPORTED,
    )
    if (Build.VERSION.SDK_INT >= 27) {
      setShowWhenLocked(true)
      setTurnScreenOn(true)
    } else {
      @Suppress("DEPRECATION")
      window.addFlags(WindowManager.LayoutParams.FLAG_SHOW_WHEN_LOCKED or WindowManager.LayoutParams.FLAG_TURN_SCREEN_ON)
    }
    show()
  }

  override fun onNewIntent(intent: android.content.Intent) {
    super.onNewIntent(intent)
    setIntent(intent)
    dialog?.setOnDismissListener(null)
    dialog?.dismiss()
    show()
  }

  private fun show() {
    offerId = intent.getLongExtra("id", -1)
    if (offerId < 0) return finish()
    DropNotify.popup = WeakReference(this)
    val name = intent.getStringExtra("name")?.take(64) ?: getString(R.string.drop_share)
    val text = intent.getStringExtra("text")?.take(600) ?: ""
    var answered = false
    message = text
    dialog = AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
      .setTitle(getString(R.string.drop_popup_title, name))
      .setMessage(messageNow())
      .setPositiveButton(R.string.drop_accept) { _, _ ->
        answered = true
        DropNotify.respond(this, offerId, true)
      }
      .setNegativeButton(R.string.drop_decline) { _, _ ->
        answered = true
        DropNotify.respond(this, offerId, false)
      }
      .apply {
        // Link: annehmen und sofort im Browser öffnen (gesperrt: erst entsperren)
        val link = intent.getStringExtra("link")
        if (link != null) setNeutralButton(R.string.drop_open) { _, _ ->
          answered = true
          DropNotify.respond(this@DropOfferActivity, offerId, true)
          openLink(link)
        }
      }
      .setOnDismissListener {
        // Wegtippen heißt: später entscheiden (die Mitteilung bleibt)
        if (!answered) android.util.Log.i("SnapDrop", "Popup ohne Antwort geschlossen")
        // Beim Entsperren für einen Link bleibt die Aktivität bis zum Ergebnis offen
        if (!unlocking) finish()
      }
      .create()
    dialog?.show()
  }

  private var message = ""
  private var unlocking = false

  /** Link öffnen (nur http/https); bei gesperrtem Gerät erst entsperren lassen. */
  private fun openLink(link: String) {
    val u = android.net.Uri.parse(link)
    if ((u.scheme != "https" && u.scheme != "http") || u.host.isNullOrEmpty()) return
    val view = android.content.Intent(android.content.Intent.ACTION_VIEW, u)
      .addCategory(android.content.Intent.CATEGORY_BROWSABLE)
      .addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
    val km = getSystemService(KEYGUARD_SERVICE) as android.app.KeyguardManager
    if (km.isKeyguardLocked && Build.VERSION.SDK_INT >= 26) {
      unlocking = true
      km.requestDismissKeyguard(this, object : android.app.KeyguardManager.KeyguardDismissCallback() {
        override fun onDismissSucceeded() {
          try { startActivity(view) } catch (_: Throwable) {}
          finish()
        }
        override fun onDismissCancelled() = finish()
        override fun onDismissError() = finish()
      })
    } else {
      try { startActivity(view) } catch (_: Throwable) {}
    }
  }

  private fun locked(): Boolean =
    (getSystemService(KEYGUARD_SERVICE) as android.app.KeyguardManager).isKeyguardLocked

  /** Text des Fensters: Dateinamen nur, wenn das Gerät entsperrt ist. */
  private fun messageNow(): String {
    val names = intent.getStringExtra("names")?.take(800).orEmpty()
    return if (names.isNotEmpty() && !locked()) "$names\n\n$message" else message
  }

  private fun refresh() {
    dialog?.setMessage(messageNow())
  }

  override fun onDestroy() {
    try { unregisterReceiver(unlocked) } catch (_: Throwable) {}
    if (DropNotify.popup?.get() === this) DropNotify.popup = null
    dialog?.setOnDismissListener(null)
    dialog?.dismiss()
    super.onDestroy()
  }
}
