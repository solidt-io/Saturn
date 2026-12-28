package dev.saturn.push

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONObject
import java.util.concurrent.TimeUnit

/** The phone owns the socket even when React Native suspends its chat clients. */
class HubNotifications : Service() {
  companion object {
    private const val CHANNEL = "hub-connection"
    private const val ID = 7317
    @Volatile var listener: (() -> Unit)? = null
    @Volatile var status = "Off"
      private set
    @Volatile private var socket: WebSocket? = null

    fun start(c: Context, name: String, url: String, token: String, approvals: Boolean, done: Boolean, previews: Boolean) {
      require((url.startsWith("ws://") || url.startsWith("wss://")) && token.isNotBlank())
      val intent = Intent(c, HubNotifications::class.java)
        .putExtra("name", name).putExtra("url", url).putExtra("token", token)
        .putExtra("approvals", approvals).putExtra("done", done).putExtra("previews", previews)
      ContextCompat.startForegroundService(c, intent)
    }

    fun stop(c: Context) {
      // Opting out also opts out of catch-up for the disabled interval.
      c.getSharedPreferences("saturn.hub.cursors", MODE_PRIVATE).edit().clear().apply()
      c.stopService(Intent(c, HubNotifications::class.java))
    }

    fun test() = status == "Connected" && socket?.send("test") == true
  }

  private val main = Handler(Looper.getMainLooper())
  private val http = OkHttpClient.Builder().followRedirects(false).followSslRedirects(false)
    .pingInterval(45, TimeUnit.SECONDS).build()
  private var delay = 1000L
  private lateinit var config: Intent
  private lateinit var name: String
  private val prefs by lazy { getSharedPreferences("saturn.hub.cursors", MODE_PRIVATE) }

  override fun onBind(intent: Intent?) = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    if (intent == null) {
      stopSelf()
      return START_NOT_STICKY
    }
    reset()
    delay = 1000L
    config = intent
    name = intent.getStringExtra("name")!!
    if (Build.VERSION.SDK_INT >= 26) {
      getSystemService(NotificationManager::class.java).createNotificationChannel(
        NotificationChannel(CHANNEL, "Hub connection", NotificationManager.IMPORTANCE_LOW))
    }
    update("Connecting")
    connect()
    // Android may redeliver the explicit service intent after reclaiming this
    // process. No additional pairing token is written to app preferences.
    return START_REDELIVER_INTENT
  }

  private fun update(state: String) {
    status = state
    listener?.invoke()
    val open = packageManager.getLaunchIntentForPackage(packageName)
    val builder = NotificationCompat.Builder(this, CHANNEL).setSmallIcon(R.drawable.saturn_notify)
      .setContentTitle("Saturn").setContentText("Hub notifications · $state")
      .setSilent(true).setOnlyAlertOnce(true).setOngoing(true)
    if (open != null) builder.setContentIntent(PendingIntent.getActivity(this, ID, open, PendingIntent.FLAG_IMMUTABLE))
    startForeground(ID, builder.build())
  }

  private fun reset() {
    main.removeCallbacksAndMessages(null)
    val old = socket
    socket = null
    old?.cancel()
  }

  private val timeout = Runnable { retry("No response from Hub") }

  private fun retry(reason: String) {
    reset()
    update(reason)
    main.postDelayed({ connect() }, delay)
    delay = (delay * 2).coerceAtMost(60000)
  }

  private fun connect() {
    val request = runCatching {
      val url = config.getStringExtra("url")!!.replaceFirst("ws", "http").toHttpUrl().newBuilder()
        .removeAllQueryParameters("token").setQueryParameter("notifications", "1")
        .setQueryParameter("previews", if (config.getBooleanExtra("previews", false)) "1" else "0")
      prefs.getString(name, null)?.let {
        val cursor = JSONObject(it)
        url.setQueryParameter("epoch", cursor.getString("epoch")).setQueryParameter("seq", cursor.getLong("seq").toString())
      }
      Request.Builder().url(url.build()).header("Authorization", "Bearer " + config.getStringExtra("token")).build()
    }.getOrElse { update("Check pairing"); return }

    main.postDelayed(timeout, 30000)
    socket = http.newWebSocket(request, object : WebSocketListener() {
      override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
        main.post {
          if (webSocket === socket) retry(if (response?.code in listOf(401, 403, 404)) "Update Hub or check pairing" else "Reconnecting")
        }
      }
      override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
        main.post { if (webSocket === socket) retry("Reconnecting") }
      }
      override fun onMessage(webSocket: WebSocket, text: String) {
        main.post {
          if (webSocket === socket) runCatching { receive(JSONObject(text)) }.onFailure { retry("Check Hub version") }
        }
      }
    })
  }

  private fun receive(packet: JSONObject) {
    if (packet.optBoolean("test")) {
      Notes.show(this, name, JSONObject().put("kind", "test").put("title", "Saturn")
        .put("body", "Your Hub reached this phone."))
      Endpoints.testReceived?.invoke(name)
      return
    }
    main.removeCallbacks(timeout)
    val notes = packet.getJSONArray("notes")
    val cursor = packet.getJSONObject("cursor")
    for (i in 0 until notes.length()) {
      val note = notes.getJSONObject(i)
      val source = if (note.isNull("environment")) name else name + " › " + note.getString("environment")
      when (note.getString("kind")) {
        "approval" -> if (!config.getBooleanExtra("approvals", true)) continue
        "done" -> if (!config.getBooleanExtra("done", true)) note.put("kind", "dismiss")
        "dismiss" -> Unit
        else -> continue
      }
      Notes.show(this, source, note)
    }
    prefs.edit().putString(name, cursor.toString()).apply()
    delay = 1000L
    if (status != "Connected") update("Connected")
  }

  override fun onDestroy() {
    reset()
    status = "Off"
    listener?.invoke()
    super.onDestroy()
  }
}
