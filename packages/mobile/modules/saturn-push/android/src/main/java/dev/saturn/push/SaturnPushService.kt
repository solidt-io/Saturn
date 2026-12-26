package dev.saturn.push

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import org.json.JSONObject
import org.unifiedpush.android.connector.FailedReason
import org.unifiedpush.android.connector.PushService
import org.unifiedpush.android.connector.data.PushEndpoint
import org.unifiedpush.android.connector.data.PushMessage

/** Receives what the distributor delivers and shows it without starting the app's JavaScript. */
class SaturnPushService : PushService() {
  override fun onNewEndpoint(endpoint: PushEndpoint, instance: String) {
    Endpoints.put(this, instance, endpoint.url, endpoint.pubKeySet?.pubKey, endpoint.pubKeySet?.auth)
  }

  override fun onRegistrationFailed(reason: FailedReason, instance: String) {
    Endpoints.fail(this, instance, reason.name)
  }

  override fun onUnregistered(instance: String) {
    Endpoints.clear(this, instance)
  }

  // saturnd always encrypts, so a message that did not decrypt did not come from it.
  override fun onMessage(message: PushMessage, instance: String) {
    if (!message.decrypted) return
    val note = runCatching { JSONObject(String(message.content)) }.getOrNull() ?: return
    val environment = note.optString("environment")
    val machine = if (environment.isEmpty()) instance else "$instance › $environment"
    Notes.show(this, machine, note)
    if (note.optString("kind") == "test") Endpoints.testReceived?.invoke(instance)
  }
}

object Notes {
  private const val WAITING = "waiting"
  private const val DONE = "done"

  private fun privacy(c: Context) = c.getSharedPreferences("saturn.push.privacy", Context.MODE_PRIVATE)

  fun setPreviews(c: Context, enabled: Boolean) {
    val old = privacy(c).getBoolean("previews", false)
    privacy(c).edit().putBoolean("previews", enabled).apply()
    if (old && !enabled) NotificationManagerCompat.from(c).cancelAll()
  }

  /** One notification per chat, so a finished turn replaces the approval it waited on. */
  private fun id(instance: String, session: String) = "$instance/$session".hashCode()

  fun show(c: Context, instance: String, note: JSONObject) {
    val kind = note.optString("kind")
    val session = note.optString("session")
    val nm = NotificationManagerCompat.from(c)
    if (kind == "dismiss" || (kind == "done" && Endpoints.foreground)) {
      nm.cancel(id(instance, session))
      return
    }
    if (Endpoints.foreground && kind != "test") return
    if (Build.VERSION.SDK_INT >= 33 &&
      ContextCompat.checkSelfPermission(c, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
    ) {
      return
    }
    channels(c)
    val show = privacy(c).getBoolean("previews", false) || kind == "test"
    val title = if (show) note.optString("title") else "Saturn"
    val body = if (show) note.optString("body") else if (kind == "approval") "A chat is waiting for you." else "A chat finished a turn."
    val built = NotificationCompat.Builder(c, if (kind == "approval") WAITING else DONE)
      .setSmallIcon(R.drawable.saturn_notify)
      .setContentTitle(title)
      .setContentText(body)
      .setSubText(if (show && kind != "test") instance else null)
      .setStyle(NotificationCompat.BigTextStyle().bigText(body))
      .setCategory(if (kind == "approval") NotificationCompat.CATEGORY_REMINDER else NotificationCompat.CATEGORY_STATUS)
      .setPriority(if (kind == "approval") NotificationCompat.PRIORITY_HIGH else NotificationCompat.PRIORITY_DEFAULT)
      .setContentIntent(open(c, instance, session))
      .setAutoCancel(true)
      .build()
    nm.notify(id(instance, session), built)
  }

  private fun open(c: Context, instance: String, session: String): PendingIntent {
    val intent = if (session.isEmpty()) {
      c.packageManager.getLaunchIntentForPackage(c.packageName) ?: Intent()
    } else {
      Intent(Intent.ACTION_VIEW, Uri.parse("saturn://session/${Uri.encode(instance)}/${Uri.encode(session)}"))
        .setPackage(c.packageName)
    }
    intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    return PendingIntent.getActivity(
      c,
      id(instance, session),
      intent,
      PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )
  }

  fun blocked(c: Context): List<String> {
    val nm = NotificationManagerCompat.from(c)
    if (!nm.areNotificationsEnabled()) return listOf("Saturn")
    if (Build.VERSION.SDK_INT < 26) return emptyList()
    return listOf(WAITING, DONE).filter {
      nm.getNotificationChannel(it)?.importance == NotificationManager.IMPORTANCE_NONE
    }
  }

  fun localTest(c: Context) {
    show(c, "This phone", JSONObject().put("kind", "test").put("title", "Saturn")
      .put("body", "Local notifications work on this phone."))
  }

  private fun channels(c: Context) {
    if (Build.VERSION.SDK_INT < 26) return
    val nm = c.getSystemService(NotificationManager::class.java)
    nm.createNotificationChannel(
      NotificationChannel(WAITING, "Waiting for you", NotificationManager.IMPORTANCE_HIGH).apply {
        description = "A chat asks before it runs something"
      },
    )
    nm.createNotificationChannel(
      NotificationChannel(DONE, "Finished", NotificationManager.IMPORTANCE_DEFAULT).apply {
        description = "A chat is done with its turn"
      },
    )
  }
}
