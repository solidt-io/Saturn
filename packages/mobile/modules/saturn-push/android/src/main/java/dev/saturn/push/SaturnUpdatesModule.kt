package dev.saturn.push

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.pm.PackageInstaller
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.util.Base64
import androidx.core.content.FileProvider
import expo.modules.kotlin.exception.Exceptions
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.File
import java.security.MessageDigest

class SaturnUpdateProvider : FileProvider()

// Never launch a confirmation activity from the background. The verified APK
// remains available through the normal foreground Install button instead.
class SaturnUpdateResult : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent) {
    if (intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE) ==
        PackageInstaller.STATUS_PENDING_USER_ACTION) {
      val id = intent.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, -1)
      if (id >= 0) runCatching { context.packageManager.packageInstaller.abandonSession(id) }
    }
  }
}

class SaturnUpdatesModule : Module() {
  private val context get() = appContext.reactContext ?: throw Exceptions.ReactContextLost()
  private val folder get() = File(context.cacheDir, "saturn-update")
  private val manifest get() = File(folder, "download")
  private val partial get() = File(folder, "partial")
  private val ready get() = File(folder, "saturn.apk")
  private val current get() = context.packageManager.getPackageInfo(context.packageName, PackageManager.GET_SIGNING_CERTIFICATES)
  private fun ByteArray.hex() = joinToString("") { "%02x".format(it) }
  private fun signer(info: PackageInfo): String {
    val certificate = info.signingInfo?.apkContentsSigners?.singleOrNull() ?: error("Missing unique app signature")
    return MessageDigest.getInstance("SHA-256").digest(certificate.toByteArray()).hex()
  }

  private fun verify(file: File, hash: String, code: Int) {
    check(Build.VERSION.SDK_INT >= 28)
    val digest = MessageDigest.getInstance("SHA-256")
    file.inputStream().buffered().use { input ->
      val buf = ByteArray(65536)
      while (true) {
        val n = input.read(buf)
        if (n < 0) break
        digest.update(buf, 0, n)
      }
    }
    check(digest.digest().hex() == hash) { "Incomplete or damaged update" }
    val candidate = context.packageManager.getPackageArchiveInfo(file.path, PackageManager.GET_SIGNING_CERTIFICATES)
      ?: error("Invalid installation package")
    val installed = current
    check(candidate.packageName == installed.packageName && candidate.longVersionCode == code.toLong() &&
      candidate.longVersionCode > installed.longVersionCode) { "Unexpected app or version" }
    val signature = signer(installed)
    // Expo's shared debug certificate is public and cannot authorize updates.
    check(signature != "fac61745dc0903786fb9ede62a962b399f7348f0bb6f899b8332667591033b9c" &&
      signer(candidate) == signature) { "The update must use your private Saturn signing key" }
  }

  override fun definition() = ModuleDefinition {
    Name("SaturnUpdates")
    Function("installed") {
      if (Build.VERSION.SDK_INT >= 28) current.longVersionCode.toInt() else 0
    }
    Function("signer") { signer(current) }
    // Stream to the existing staging file. Keep complete 512 KiB blocks on
    // disconnect, and restart from zero when the CDN ignores a Range request.
    AsyncFunction("downloadGithub") { repo: String, version: Int, size: Int, offset: Int ->
      synchronized(this@SaturnUpdatesModule) {
        require(repo.matches(Regex("[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+")))
        require(size in 1..268435456 && offset in 0 until size && offset == partial.length().toInt())
        val name = "Saturn-arm64-v8a-" + signer(current).take(16) + ".apk"
        val request = Request.Builder().url("https://github.com/$repo/releases/download/android-$version/$name")
          .header("Accept-Encoding", "identity")
        if (offset > 0) request.header("Range", "bytes=$offset-")
        val client = OkHttpClient.Builder().followSslRedirects(false).build()
        client.newCall(request.build()).execute().use { response ->
          val resume = response.code == 206 && offset > 0 &&
            response.header("Content-Range") == "bytes $offset-${size - 1}/$size"
          check(response.code == 200 || resume) { "GitHub download failed (HTTP ${response.code})" }
          val stream = checkNotNull(response.body).byteStream()
          var remaining = if (resume) size - offset else size
          val buf = ByteArray(524288)
          java.io.FileOutputStream(partial, resume).use { output ->
            while (remaining > 0) {
              val count = minOf(remaining, buf.size)
              java.io.DataInputStream(stream).readFully(buf, 0, count)
              output.write(buf, 0, count)
              remaining -= count
            }
            check(stream.read() == -1) { "Unexpected APK size" }
          }
        }
      }
    }
    Function("allowAutomatic") {
      val allowed = context.packageManager.canRequestPackageInstalls()
      if (!allowed) {
        context.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + context.packageName))
          .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
      }
      allowed
    }
    Function("attempted") { code: Int ->
      context.getSharedPreferences("saturn.updates", 0).getInt("lastAttempt", 0) == code
    }
    AsyncFunction("automatic") { hash: String, code: Int ->
      synchronized(this@SaturnUpdatesModule) {
        check(Build.VERSION.SDK_INT >= 31 && context.packageManager.canRequestPackageInstalls())
        verify(ready, hash, code)
        val prefs = context.getSharedPreferences("saturn.updates", 0)
        check(prefs.getInt("lastAttempt", 0) != code)
        val installer = context.packageManager.packageInstaller
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
        params.setAppPackageName(context.packageName)
        params.setSize(ready.length())
        params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
        val id = installer.createSession(params)
        try {
          installer.openSession(id).use { session ->
            session.openWrite("base.apk", 0, ready.length()).use { output ->
              ready.inputStream().use { input -> input.copyTo(output) }
              session.fsync(output)
            }
            val callback = PendingIntent.getBroadcast(context, id, Intent(context, SaturnUpdateResult::class.java),
              PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE)
            check(prefs.edit().putInt("lastAttempt", code).commit())
            session.commit(callback.intentSender)
          }
        } catch (e: Exception) {
          runCatching { installer.abandonSession(id) }
          throw e
        }
      }
    }
    AsyncFunction("clear") {
      synchronized(this@SaturnUpdatesModule) { partial.delete(); ready.delete(); manifest.delete(); Unit }
    }
    AsyncFunction("begin") { hash: String, size: Int ->
      synchronized(this@SaturnUpdatesModule) {
        require(hash.matches(Regex("[a-f0-9]{64}")) && size in 1..268435456)
        folder.mkdirs()
        val key = "$hash/$size"
        if (!manifest.isFile || manifest.readText() != key) {
          check(!partial.exists() || partial.delete())
          check(!ready.exists() || ready.delete())
          manifest.writeText(key)
        }
        // Recheck the whole package in finish(), including after an app restart.
        if (ready.isFile) check(ready.renameTo(partial))
        val bytes = partial.length()
        if (bytes > size || (bytes != size.toLong() && bytes % 524288L != 0L)) {
          check(partial.delete())
          0
        } else bytes.toInt()
      }
    }
    AsyncFunction("append") { offset: Int, data: String ->
      synchronized(this@SaturnUpdatesModule) {
        check(data.length <= 700000)
        val piece = Base64.decode(data, Base64.NO_WRAP)
        check(piece.isNotEmpty() && piece.size <= 524288 && offset in 0..(268435456 - piece.size))
        folder.mkdirs()
        if (offset > 0) check(partial.length() == offset.toLong()) { "Update interrupted" }
        java.io.FileOutputStream(partial, offset > 0).use { it.write(piece) }
        offset + piece.size
      }
    }
    AsyncFunction("finish") { hash: String, code: Int ->
      synchronized(this@SaturnUpdatesModule) {
        verify(partial, hash, code)
        check(partial.renameTo(ready)) { "Could not save update" }
      }
    }
    AsyncFunction("install") { hash: String, code: Int ->
      synchronized(this@SaturnUpdatesModule) {
        verify(ready, hash, code)
        val allowed = context.packageManager.canRequestPackageInstalls()
        val intent = if (allowed) {
          val uri = FileProvider.getUriForFile(context, context.packageName + ".updates", ready)
          Intent(Intent.ACTION_VIEW).setDataAndType(uri, "application/vnd.android.package-archive")
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        } else Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + context.packageName))
        context.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        allowed
      }
    }
  }
}
