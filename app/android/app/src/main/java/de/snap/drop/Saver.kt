package de.snap.drop

import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.webkit.MimeTypeMap
import java.io.File

/**
 * Legt empfangene Dateien in `Download/Snap Drop` ab – ohne Zugriff auf alle Dateien:
 * ab Android 10 über Androids Mediensystem (MediaStore), bis Android 9 als Datei (dafür gibt es
 * `WRITE_EXTERNAL_STORAGE` nur bis API 28). Nur Dateien aus dem eigenen privaten Eingang.
 */
object Saver {
  private const val FOLDER = "Snap Drop"

  /** Verschiebt `path` und gibt die neue Adresse zurück (`content://…` bzw. Pfad), sonst null. */
  fun file(ctx: Context, path: String, inbox: String): String? {
    val src = File(path)
    val root = File(inbox).canonicalFile
    // Nur normale Dateien aus dem eigenen Eingang (nie über Symlinks oder fremde Pfade)
    val canon = try { src.canonicalFile } catch (_: Throwable) { return null }
    if (!canon.path.startsWith(root.path + File.separator) || !canon.isFile) return null
    return try {
      val out = if (Build.VERSION.SDK_INT >= 29) toMediaStore(ctx, canon) else toPublicDir(canon)
      canon.delete()
      out
    } catch (e: Throwable) {
      android.util.Log.w("SnapDrop", "Ablegen fehlgeschlagen: ${e.message}")
      null
    }
  }

  private fun mimeOf(name: String): String =
    MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase())
      ?: "application/octet-stream"

  private fun toMediaStore(ctx: Context, src: File): String {
    val values = ContentValues().apply {
      put(MediaStore.MediaColumns.DISPLAY_NAME, src.name)
      put(MediaStore.MediaColumns.MIME_TYPE, mimeOf(src.name))
      put(MediaStore.MediaColumns.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/" + FOLDER)
      put(MediaStore.MediaColumns.IS_PENDING, 1)
    }
    val resolver = ctx.contentResolver
    val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
      ?: throw IllegalStateException("Download-Ordner nicht beschreibbar")
    try {
      resolver.openOutputStream(uri)!!.use { out -> src.inputStream().use { it.copyTo(out, 256 * 1024) } }
      resolver.update(uri, ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }, null, null)
    } catch (e: Throwable) {
      resolver.delete(uri, null, null)
      throw e
    }
    return uri.toString()
  }

  @Suppress("DEPRECATION")
  private fun toPublicDir(src: File): String {
    val dir = File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), FOLDER).apply { mkdirs() }
    var target = File(dir, src.name)
    var n = 1
    while (target.exists()) {
      val stem = src.nameWithoutExtension
      val ext = src.extension.let { if (it.isEmpty()) "" else ".$it" }
      target = File(dir, "$stem ($n)$ext")
      n++
    }
    if (!src.renameTo(target)) src.copyTo(target)
    return target.absolutePath
  }

  /** Zum Öffnen mit einer anderen App: nur Adressen aus dem Mediensystem, nur lesend. */
  fun viewIntent(ctx: Context, address: String): Intent? {
    val uri = Uri.parse(address)
    if (uri.scheme != "content" || uri.authority != MediaStore.AUTHORITY) return null
    val mime = ctx.contentResolver.getType(uri) ?: "*/*"
    return Intent(Intent.ACTION_VIEW).setDataAndType(uri, mime)
      .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
  }
}
