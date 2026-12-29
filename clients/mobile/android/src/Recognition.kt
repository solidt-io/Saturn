package dev.saturn.mobile

import android.annotation.TargetApi
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.speech.RecognitionListener
import android.speech.RecognitionSupport
import android.speech.RecognitionSupportCallback
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import java.util.Locale
import java.util.concurrent.Executor
import org.json.JSONArray
import org.json.JSONObject

/**
 * Keep recognition on the main looper. An on-device request never falls
 * back to a general recognition service. The user selects that separately.
 */
internal class Recognition(private val host: SaturnActivity) {
    private val ui = Handler(Looper.getMainLooper())
    private var active: SpeechRecognizer? = null
    private var provider: SpeechRecognizer? = null

    private fun intent(language: String, online: Boolean): Intent {
        val locale = language.ifBlank { Locale.getDefault().toLanguageTag() }
        return Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
            .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
            .putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, !online)
            .putExtra(RecognizerIntent.EXTRA_LANGUAGE, locale)
            .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
            .putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)
    }

    private fun engine(online: Boolean): SpeechRecognizer {
        if (online) return SpeechRecognizer.createSpeechRecognizer(host)
        check(Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && SpeechRecognizer.isOnDeviceRecognitionAvailable(host))
        return SpeechRecognizer.createOnDeviceSpeechRecognizer(host)
    }

    fun listen(request: JSONObject, result: (String, String?, Boolean) -> Unit) {
        val online = request.optBoolean("online")
        val listener = engine(online)
        active = listener
        listener.setRecognitionListener(object : RecognitionListener {
            private fun submit(bundle: Bundle?, partial: Boolean) {
                if (active !== listener) return
                val text = bundle?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull()
                if (!text.isNullOrBlank() && text.length <= 16384) {
                    result("transcript", text, partial)
                } else if (!partial) {
                    result("silence", null, false)
                }
            }
            override fun onReadyForSpeech(params: Bundle?) {}
            override fun onBeginningOfSpeech() {}
            override fun onRmsChanged(rmsdB: Float) {}
            override fun onBufferReceived(buffer: ByteArray?) {}
            override fun onEndOfSpeech() {}
            override fun onError(error: Int) {
                if (active !== listener) return
                val silence = error == SpeechRecognizer.ERROR_SPEECH_TIMEOUT || error == SpeechRecognizer.ERROR_NO_MATCH
                result(if (silence) "silence" else "speechError", null, false)
            }
            override fun onResults(results: Bundle?) = submit(results, false)
            override fun onPartialResults(partialResults: Bundle?) = submit(partialResults, true)
            override fun onEvent(eventType: Int, params: Bundle?) {}
        })
        result("listening", null, true)
        listener.startListening(intent(request.optString("language"), online))
        ui.postDelayed({ if (active === listener) finish() }, 60_000)
    }

    fun finish() {
        runCatching { active?.stopListening() }.onFailure { cancel() }
    }

    fun cancel() {
        val listener = active
        active = null
        runCatching { listener?.cancel() }
        runCatching { listener?.destroy() }
    }

    fun release() {
        cancel()
        runCatching { provider?.destroy() }
        provider = null
        ui.removeCallbacksAndMessages(null)
    }

    fun languages(request: JSONObject) {
        val reply = JSONObject().put("kind", "languages").put("id", request.getString("id"))
        val download = request.getString("kind") == "downloadSpeech"
        if (download) reply.put("download", false)
        val ok = runCatching {
            check(SaturnActivity.visible && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU)
            models(request, reply, download)
        }
        if (ok.isFailure) {
            release()
            SaturnActivity.emit(reply)
        }
    }

    @TargetApi(Build.VERSION_CODES.TIRAMISU)
    private fun models(request: JSONObject, reply: JSONObject, download: Boolean) {
        provider?.destroy()
        val recognizer = engine(false)
        provider = recognizer
        val details = intent(request.optString("language"), false)
        fun finish() {
            if (provider !== recognizer) return
            provider = null
            runCatching { recognizer.destroy() }
            SaturnActivity.emit(reply)
        }
        if (download) {
            recognizer.triggerModelDownload(details)
            reply.put("download", true)
            finish()
            return
        }
        recognizer.checkRecognitionSupport(details, Executor { ui.post(it) }, object : RecognitionSupportCallback {
            override fun onSupportResult(support: RecognitionSupport) {
                if (provider !== recognizer) return
                val all = support.supportedOnDeviceLanguages + support.onlineLanguages + support.pendingOnDeviceLanguages
                reply.put("available", JSONArray(all.distinct().take(512)))
                reply.put("installed", JSONArray(support.installedOnDeviceLanguages.take(512)))
                finish()
            }
            override fun onError(error: Int) = finish()
        })
        ui.postDelayed({ finish() }, 10_000)
    }
}
