package dev.saturn.mobile

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.speech.RecognizerIntent
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import dev.rune.RuneActivity
import java.lang.ref.WeakReference
import kotlin.concurrent.thread
import org.json.JSONObject

/** All rendering, text input and navigation remain in Rune. Only explicit,
 * local platform operations cross this boundary. */
class SaturnActivity : RuneActivity() {
    companion object {
        private const val DICTATE = 52500
        @Volatile private var current = WeakReference<SaturnActivity>(null)
        @Volatile internal var visible = false
        @JvmStatic private external fun bind()
        @JvmStatic private external fun incoming(payload: String)

        @JvmStatic fun command(payload: String): Boolean {
            val host = current.get() ?: return false
            if (payload.length > 128 * 1024) {
                Updates.transfer(host.applicationContext, payload)
                return true
            }
            host.runOnUiThread {
                if (!host.isDestroyed) {
                    runCatching { host.perform(JSONObject(payload)) }
                        .onFailure { emit(JSONObject().put("kind", "unavailable")) }
                }
            }
            return true
        }

        internal fun emit(value: JSONObject) {
            if (current.get() != null) incoming(value.toString())
        }
    }

    private var leaving = false
    private var dictation: String? = null
    private var speaker: TextToSpeech? = null
    private var speaking: String? = null
    private val capture by lazy { Capture(this) }
    private val alerts by lazy { Alerts(this) }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        bind()
        current = WeakReference(this)
        dictation = savedInstanceState?.getString("dictation")
        alerts.resume()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        dictation?.let { outState.putString("dictation", it) }
        super.onSaveInstanceState(outState)
    }

    override fun onResume() {
        super.onResume()
        visible = true
        leaving = false
        capture.resume()
    }

    override fun onPause() {
        visible = false
        capture.pause()
        silence()
        super.onPause()
    }

    override fun onUserLeaveHint() {
        leaving = true
        super.onUserLeaveHint()
    }

    override fun onStop() {
        capture.stop()
        if (leaving && !isChangingConfigurations && current.get() === this) {
            Updates.left(applicationContext)
        }
        leaving = false
        super.onStop()
    }

    override fun onDestroy() {
        silence()
        if (current.get() === this) current.clear()
        if (isFinishing) alerts.endDirect()
        super.onDestroy()
    }

    private fun perform(request: JSONObject) {
        val id = request.optString("id")
        when (request.getString("kind")) {
            "beginRecording", "scan", "endRecording", "cancelCapture", "downloadSpeech", "voiceLanguages" -> capture.handle(request)
            "dictate" -> {
                dictation = id
                val intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                    .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                    .putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true)
                    .putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)
                request.optString("language").takeIf { it.isNotBlank() }?.let {
                    intent.putExtra(RecognizerIntent.EXTRA_LANGUAGE, it)
                }
                runCatching { startActivityForResult(intent, DICTATE) }.onFailure {
                    dictation = null
                    emit(JSONObject().put("kind", "voice").put("id", id).put("error", true))
                }
            }
            "speak" -> speak(id, request.getString("text"), request.optString("language"))
            "silence" -> silence()
            "update" -> Updates.transfer(applicationContext, request.toString())
            "releaseClear" -> Updates.clear()
            "recover" -> {
                val app = applicationContext
                thread(name = "saturn-recover") {
                    val profiles = runCatching { recoverRecord(app, "saturn.machines") }.getOrNull()
                    val updates = runCatching { recoverRecord(app, "saturn.android.updates") }.getOrNull()
                    val voice = runCatching { recoverRecord(app, "saturn.voice") }.getOrNull()
                    emit(JSONObject().put("kind", "recovered").put("id", id)
                        .put("records", profiles).put("updates", updates).put("voice", voice))
                }
            }
            else -> alerts.perform(request)
        }
    }

    @Suppress("DEPRECATION", "OVERRIDE_DEPRECATION")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (requestCode != DICTATE) {
            super.onActivityResult(requestCode, resultCode, data)
            return
        }
        val id = dictation ?: return
        dictation = null
        val text = if (resultCode == Activity.RESULT_OK) {
            data?.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS)?.firstOrNull()
        } else null
        emit(JSONObject().put("kind", "voice").put("id", id).put("text", text))
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        if (!capture.permission(requestCode, grantResults) && !alerts.permission(requestCode)) super.onRequestPermissionsResult(requestCode, permissions, grantResults)
    }

    private fun speak(id: String, text: String, language: String) {
        silence()
        speaking = id
        fun finished(failed: Boolean) {
            runOnUiThread {
                if (speaking == id) {
                    silence()
                    emit(JSONObject().put("kind", "spoken").put("id", id).put("error", failed))
                }
            }
        }
        speaker = TextToSpeech(this) { result ->
            window.decorView.post {
                if (speaking != id) return@post
                val engine = speaker
                if (result != TextToSpeech.SUCCESS || engine == null) {
                    finished(true)
                    return@post
                }
                if (language.isNotBlank()) engine.language = java.util.Locale.forLanguageTag(language)
                engine.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
                    override fun onStart(utteranceId: String?) = Unit
                    override fun onDone(utteranceId: String?) = finished(false)
                    @Deprecated("Compatibility with older engines")
                    override fun onError(utteranceId: String?) = finished(true)
                })
                if (engine.speak(text, TextToSpeech.QUEUE_FLUSH, null, id) == TextToSpeech.ERROR) finished(true)
            }
        }
    }

    private fun silence() {
        speaking = null
        speaker?.stop()
        speaker?.shutdown()
        speaker = null
    }
}
