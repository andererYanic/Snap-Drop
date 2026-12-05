package de.snap.drop

import android.content.Intent
import android.os.Bundle
import com.facebook.react.ReactActivity
import com.facebook.react.ReactActivityDelegate
import com.facebook.react.defaults.DefaultNewArchitectureEntryPoint.fabricEnabled
import com.facebook.react.defaults.DefaultReactActivityDelegate

class MainActivity : ReactActivity() {
  companion object {
    /** App im Vordergrund: Angebote zeigt dann die Oberfläche statt einer Mitteilung. */
    @Volatile var visible = false
  }

  override fun onResume() {
    super.onResume()
    visible = true
    DropBgService.uiChanged(this)
    DropPush.syncAsync(this)
  }

  override fun onPause() {
    visible = false
    DropBgService.uiChanged(this)
    DropPush.syncAsync(this) // Kontakte können sich eben geändert haben
    super.onPause()
  }

  override fun getMainComponentName(): String = "SnapDrop"

  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    // Aus dem „Teilen“-Menü einer anderen App gestartet → zum Senden vormerken
    if (savedInstanceState == null) ShareInbox.accept(applicationContext, intent)
  }

  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    setIntent(intent)
    ShareInbox.accept(applicationContext, intent)
  }

  override fun createReactActivityDelegate(): ReactActivityDelegate =
      DefaultReactActivityDelegate(this, mainComponentName, fabricEnabled)
}
