package dev.saturn.push

import android.content.Context
import org.json.JSONObject

/**
 * The endpoint the distributor gave each paired machine (the UnifiedPush instance is the machine's name).
 * Kept on disk because the distributor may answer while the app is not running; the app sends it on when it next connects.
 */
object Endpoints {
  private const val PREFS = "saturn.push"

  /** Set while the module is loaded, so the app hears of a new endpoint at once. */
  @Volatile var listener: ((String) -> Unit)? = null

  @Volatile var testReceived: ((String) -> Unit)? = null

  /** While the app is open it shows what waits on you itself. */
  @Volatile var foreground = false

  private fun prefs(c: Context) = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

  fun put(c: Context, instance: String, url: String, pubKey: String?, auth: String?) {
    val o = JSONObject().put("url", url).put("pubKey", pubKey).put("auth", auth)
    prefs(c).edit().putString(instance, o.toString()).apply()
    listener?.invoke(instance)
  }

  fun fail(c: Context, instance: String, reason: String) {
    prefs(c).edit().putString(instance, JSONObject().put("failed", reason).toString()).apply()
    listener?.invoke(instance)
  }

  fun clear(c: Context, instance: String) {
    prefs(c).edit().remove(instance).apply()
    listener?.invoke(instance)
  }

  fun all(c: Context): Map<String, Map<String, String?>> =
    prefs(c).all.mapNotNull { (k, v) ->
      val o = runCatching { JSONObject(v as String) }.getOrNull() ?: return@mapNotNull null
      k to listOf("url", "pubKey", "auth", "failed").associateWith { f -> o.optString(f).ifEmpty { null } }
    }.toMap()
}
