package dev.saturn.mobile

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.IBinder
import org.json.JSONObject
import org.unifiedpush.android.connector.FailedReason
import org.unifiedpush.android.connector.PushService
import org.unifiedpush.android.connector.UnifiedPush
import org.unifiedpush.android.connector.data.PushEndpoint
import org.unifiedpush.android.connector.data.PushMessage

private const val REQUEST_ALERTS = 52501
private const val DIRECT = "direct"
private const val PUSH = "unified"
private const val FOREGROUND = "saturn-connection"

private fun Context.alerts() = getSharedPreferences("saturn-mobile-alerts", Context.MODE_PRIVATE)

private fun Context.allowed(): Boolean {
    if (Build.VERSION.SDK_INT >= 33 && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
        != PackageManager.PERMISSION_GRANTED) return false
    return getSystemService(NotificationManager::class.java).areNotificationsEnabled()
}

/** Incoming data can select a session. Titles and message text are hidden
 * unless the owner explicitly opted into previews on this installation. */
private fun show(context: Context, owner: String, note: JSONObject) {
    val kind = note.optString("kind")
    if (kind !in listOf("approval", "done", "test", "dismiss")) return
    val settings = context.alerts()
    if (settings.getString("mode", "off") == "off") return
    if (kind == "approval" && !settings.getBoolean("approvals", true)) return
    val previews = settings.getBoolean("previews", false)
    val session = note.optString("session")
    val environment = if (note.isNull("environment")) "" else note.optString("environment")
    if (session.length > 256 || environment.length > 256) return
    val uri = Uri.Builder().scheme("saturn").authority("route")
        .appendPath(owner).appendPath(if (environment.isEmpty()) "local" else "via:$environment")
        .appendPath(session).build()
    val key = uri.toString()
    val manager = context.getSystemService(NotificationManager::class.java)
    if (kind == "dismiss" || (kind == "done" && (SaturnActivity.visible || !settings.getBoolean("done", true)))) {
        manager.cancel(key, 0)
        return
    }
    if (!context.allowed() || (SaturnActivity.visible && kind != "test")) return
    val waiting = kind == "approval"
    val channel = if (waiting) "waiting" else "done"
    manager.createNotificationChannel(NotificationChannel(
        channel, if (waiting) "Waiting for you" else "Finished",
        if (waiting) NotificationManager.IMPORTANCE_HIGH else NotificationManager.IMPORTANCE_DEFAULT,
    ))
    val open = Intent(context, SaturnActivity::class.java)
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
    if (session.isNotEmpty()) {
        open.action = Intent.ACTION_VIEW
        open.data = uri
    }
    val tap = PendingIntent.getActivity(context, 0, open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    val body = when (kind) {
        "approval" -> "A chat is waiting for you."
        "test" -> "Notification received."
        else -> "A chat finished a turn."
    }
    manager.notify(key, 0, Notification.Builder(context, channel)
        .setSmallIcon(android.R.drawable.stat_notify_chat)
        .setContentTitle(if (previews) note.optString("title").take(100).ifBlank { "Saturn" } else "Saturn")
        .setContentText(if (previews) note.optString("body").take(300).ifBlank { body } else body)
        .setVisibility(Notification.VISIBILITY_PRIVATE)
        .setOnlyAlertOnce(true)
        .setContentIntent(tap)
        .setAutoCancel(true)
        .build())
}

internal class Alerts(private val activity: Activity) {
    private var pending: String? = null

    fun resume() {
        SaturnActivity.emit(JSONObject().put("kind", "nativeReady"))
    }

    fun perform(request: JSONObject) {
        val owner = request.optString("pairing")
        when (request.getString("kind")) {
            "alertPolicy" -> {
                val policy = request.getJSONObject("policy")
                val mode = request.optString("mode", "off")
                val settings = activity.alerts()
                val restrict = mode != settings.getString("mode", "off") ||
                    (settings.getBoolean("previews", false) && !policy.optBoolean("previews", false)) ||
                    (settings.getBoolean("approvals", true) && !policy.optBoolean("approvals", true)) ||
                    (settings.getBoolean("done", true) && !policy.optBoolean("done", true))
                settings.edit()
                    .putString("mode", mode)
                    .putBoolean("approvals", policy.optBoolean("approvals", true))
                    .putBoolean("done", policy.optBoolean("done", true))
                    .putBoolean("previews", policy.optBoolean("previews", false))
                    .apply()
                if (restrict) clearPosted()
            }
            "forgetAlerts" -> clearPosted(owner)
            "permission" -> {
                pending = request.getString("mode")
                if (Build.VERSION.SDK_INT >= 33 && !activity.allowed()) {
                    activity.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), REQUEST_ALERTS)
                } else {
                    permission(REQUEST_ALERTS)
                }
            }
            "startDirect" -> {
                if (!activity.allowed()) {
                    refused()
                    return
                }
                activity.startForegroundService(Intent(activity, DirectAlerts::class.java))
            }
            "stopDirect" -> endDirect()
            "notify" -> show(activity, owner, request.getJSONObject("note"))
            "register" -> {
                activity.alerts().edit().putBoolean(owner, true).apply()
                UnifiedPush.register(activity, owner, "Saturn", request.getString("key"))
            }
            "unregister" -> {
                activity.alerts().edit().remove(owner).apply()
                UnifiedPush.unregister(activity, owner)
            }
        }
    }

    private fun clearPosted(owner: String? = null) {
        val manager = activity.getSystemService(NotificationManager::class.java)
        manager.activeNotifications.forEach { alert ->
            val tag = alert.tag ?: return@forEach
            if (tag.startsWith("saturn://route/") && (owner == null || Uri.parse(tag).pathSegments.firstOrNull() == owner)) {
                manager.cancel(tag, alert.id)
            }
        }
    }

    fun endDirect() {
        activity.stopService(Intent(activity, DirectAlerts::class.java))
    }

    fun permission(code: Int): Boolean {
        if (code != REQUEST_ALERTS) return false
        val mode = pending
        pending = null
        if (!activity.allowed() || mode == null) {
            refused()
        } else if (mode == DIRECT) {
            granted(DIRECT)
        } else if (mode == PUSH) {
            val distributors = UnifiedPush.getDistributors(activity)
            if (distributors.isEmpty()) {
                SaturnActivity.emit(JSONObject().put("kind", "noDistributor"))
                return true
            }
            val names = distributors.map { id ->
                runCatching {
                    val pm = activity.packageManager
                    pm.getApplicationLabel(pm.getApplicationInfo(id, 0)).toString()
                }.getOrDefault(id)
            }
            AlertDialog.Builder(activity)
                .setTitle("Choose a UnifiedPush distributor")
                .setItems(names.toTypedArray()) { _, index ->
                    UnifiedPush.saveDistributor(activity, distributors[index])
                    granted(PUSH)
                }
                .setOnCancelListener { refused() }
                .show()
        }
        return true
    }

    private fun granted(mode: String) {
        SaturnActivity.emit(JSONObject().put("kind", "allowed").put("mode", mode))
    }

    private fun refused() {
        SaturnActivity.emit(JSONObject().put("kind", "refused"))
    }
}

/** The active Rust runtime owns each dedicated socket. This service is
 * intentionally scoped to the mobile task and never replays credentials. */
class DirectAlerts : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val manager = getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(NotificationChannel(
            FOREGROUND, "Private Hub connection", NotificationManager.IMPORTANCE_LOW,
        ))
        val tap = PendingIntent.getActivity(this, 0, Intent(this, SaturnActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        startForeground(620, Notification.Builder(this, FOREGROUND)
            .setSmallIcon(android.R.drawable.stat_notify_chat)
            .setContentTitle("Saturn alerts enabled")
            .setContentText("Open Machines in Saturn to turn off direct alerts.")
            .setContentIntent(tap)
            .setOngoing(true)
            .build())
        return START_NOT_STICKY
    }
}

class PushAlerts : PushService() {
    override fun onNewEndpoint(endpoint: PushEndpoint, instance: String) {
        if (!alerts().getBoolean(instance, false)) return
        SaturnActivity.emit(JSONObject().put("kind", "endpoint").put("pairing", instance)
            .put("endpoint", endpoint.url)
            .put("p256dh", endpoint.pubKeySet?.pubKey)
            .put("auth", endpoint.pubKeySet?.auth))
    }

    override fun onRegistrationFailed(reason: FailedReason, instance: String) {
        SaturnActivity.emit(JSONObject().put("kind", "pushFailed").put("pairing", instance))
    }

    override fun onUnregistered(instance: String) {
        if (alerts().getBoolean(instance, false)) onLost(instance)
    }

    private fun onLost(instance: String) {
        SaturnActivity.emit(JSONObject().put("kind", "pushFailed").put("pairing", instance))
    }

    override fun onMessage(message: PushMessage, instance: String) {
        if (!message.decrypted || alerts().getString("mode", "off") != PUSH ||
            !alerts().getBoolean(instance, false) || message.content.size > 64 * 1024) return
        val note = runCatching { JSONObject(String(message.content, Charsets.UTF_8)) }.getOrNull() ?: return
        show(this, instance, note)
    }
}
