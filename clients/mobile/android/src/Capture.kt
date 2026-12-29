package dev.saturn.mobile

import android.Manifest
import android.annotation.SuppressLint
import android.content.pm.PackageManager
import android.graphics.ImageFormat
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.media.Image
import android.media.ImageReader
import android.media.MediaRecorder
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.os.SystemClock
import android.util.Base64
import android.view.WindowManager
import java.io.File
import org.json.JSONObject

/** All requests originate from the bundled foreground UI. Capture stops on
 * blur, permission denial or cancellation. The private file is never shared
 * with another app. Only Saturn's worker receives its encoded bytes. */
internal class Capture(private val host: SaturnActivity) {
    companion object {
        private const val AUDIO = 52505
        private const val CAMERA = 52506
        private const val MAX_FILE = 1_920_000L
    }

    private val ui = Handler(Looper.getMainLooper())
    private var mic: MediaRecorder? = null
    private val recognition = Recognition(host)
    private var file: File? = null
    private var camera: CameraDevice? = null
    private var reader: ImageReader? = null
    private var frames: HandlerThread? = null
    @Volatile private var running: String? = null
    private var pending: JSONObject? = null
    private var permitted: JSONObject? = null

    init {
        // Clean up any recording interrupted by process death.
        host.cacheDir.listFiles()?.filter { it.name.startsWith("saturn-mic-") && it.name.endsWith(".m4a") }
            ?.forEach { runCatching { it.delete() } }
    }

    fun handle(action: JSONObject) {
        val id = action.getString("id")
        when (action.getString("kind")) {
            "cancelCapture" -> {
                if (pending?.optString("id") == id) pending = null
                if (permitted?.optString("id") == id) permitted = null
                if (running == id) close()
            }
            "downloadSpeech", "voiceLanguages" -> if (running == null) recognition.languages(action)
            "endRecording" -> if (running == id) {
                if (mic != null) finish(id) else recognition.finish()
            }
            "beginRecording", "scan" -> {
                if (!SaturnActivity.visible || running != null || pending != null) {
                    fail(id)
                    return
                }
                val recording = action.getString("kind") == "beginRecording"
                val permission = if (recording) Manifest.permission.RECORD_AUDIO else Manifest.permission.CAMERA
                if (host.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED) start(action)
                else {
                    pending = action
                    host.requestPermissions(arrayOf(permission), if (recording) AUDIO else CAMERA)
                }
            }
        }
    }

    fun permission(code: Int, results: IntArray): Boolean {
        if (code != AUDIO && code != CAMERA) return false
        val action = pending ?: return true
        pending = null
        if (results.firstOrNull() != PackageManager.PERMISSION_GRANTED) fail(action.getString("id"))
        else if (SaturnActivity.visible) start(action)
        else permitted = action
        return true
    }

    fun resume() {
        val request = permitted ?: return
        permitted = null
        start(request)
    }

    fun stop() {
        val request = permitted ?: pending
        pending = null
        permitted = null
        if (request != null) fail(request.getString("id"))
        pause()
        recognition.release()
    }

    fun pause() {
        val id = running ?: return
        close()
        fail(id)
    }

    private fun start(request: JSONObject) {
        val id = request.getString("id")
        if (!SaturnActivity.visible || running != null) return fail(id)
        running = id
        host.window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        runCatching {
            if (request.getString("kind") == "scan") scan(id)
            else if (request.optBoolean("device")) {
                recognition.listen(request) { event, text, partial ->
                    if (running == id) {
                        if (!partial) close()
                        SaturnActivity.emit(JSONObject().put("kind", event).put("id", id)
                            .put("text", text).put("partial", partial))
                    }
                }
            } else record(id, request.optBoolean("handsFree"))
        }.onFailure { fail(id) }
    }

    private fun fail(id: String) {
        if (running == id) close()
        SaturnActivity.emit(JSONObject().put("kind", "captureError").put("id", id))
    }

    private fun close() {
        running = null
        host.window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        recognition.cancel()
        runCatching { mic?.release() }
        mic = null
        runCatching { file?.delete() }
        file = null
        camera?.close()
        camera = null
        reader?.close()
        reader = null
        frames?.quitSafely()
        frames = null
    }

    @Suppress("DEPRECATION")
    private fun record(id: String, handsFree: Boolean) {
        val destination = File.createTempFile("saturn-mic-", ".m4a", host.cacheDir)
        file = destination
        val audio = if (Build.VERSION.SDK_INT >= 31) MediaRecorder(host) else MediaRecorder()
        mic = audio
        audio.setAudioSource(MediaRecorder.AudioSource.VOICE_RECOGNITION)
        audio.setOutputFormat(MediaRecorder.OutputFormat.MPEG_4)
        audio.setAudioEncoder(MediaRecorder.AudioEncoder.AAC)
        audio.setAudioChannels(1)
        audio.setAudioSamplingRate(16000)
        audio.setAudioEncodingBitRate(32000)
        audio.setOutputFile(destination.absolutePath)
        audio.setMaxDuration(60_000)
        audio.setMaxFileSize(MAX_FILE)
        audio.setOnErrorListener { _, _, _ -> if (running == id) fail(id) }
        audio.setOnInfoListener { _, what, _ ->
            if (running == id && (what == MediaRecorder.MEDIA_RECORDER_INFO_MAX_DURATION_REACHED ||
                    what == MediaRecorder.MEDIA_RECORDER_INFO_MAX_FILESIZE_REACHED)) finish(id)
        }
        audio.prepare()
        audio.start()
        SaturnActivity.emit(JSONObject().put("kind", "listening").put("id", id))
        val start = SystemClock.elapsedRealtime()
        var lastSound = 0L
        val timer = object : Runnable {
            override fun run() {
                if (id != running) return
                val elapsed = SystemClock.elapsedRealtime() - start
                if (handsFree && runCatching { audio.maxAmplitude }.getOrDefault(0) > 925) lastSound = elapsed
                when {
                    elapsed >= 59_000 -> finish(id)
                    handsFree && lastSound > 0 && elapsed - lastSound >= 1450 -> finish(id)
                    handsFree && lastSound == 0L && elapsed >= 12000 -> {
                        close()
                        SaturnActivity.emit(JSONObject().put("kind", "silence").put("id", id))
                    }
                    else -> ui.postDelayed(this, 135)
                }
            }
        }
        ui.postDelayed(timer, 135)
    }

    private fun finish(id: String) {
        val output = file ?: return fail(id)
        val data = runCatching {
            mic?.stop()
            if (output.length() !in 64L..MAX_FILE) null else Base64.encodeToString(output.readBytes(), Base64.NO_WRAP)
        }.getOrNull()
        close()
        if (data != null) SaturnActivity.emit(JSONObject().put("kind", "recorded").put("id", id).put("data", data))
        else fail(id)
    }

    @SuppressLint("MissingPermission")
    @Suppress("DEPRECATION")
    private fun scan(id: String) {
        val manager = host.getSystemService(CameraManager::class.java)
        val name = manager.cameraIdList.first {
            manager.getCameraCharacteristics(it).get(CameraCharacteristics.LENS_FACING) == CameraCharacteristics.LENS_FACING_BACK
        }
        val info = manager.getCameraCharacteristics(name)
        val size = info.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP)!!
            .getOutputSizes(ImageFormat.YUV_420_888)
            .filter { it.width <= 1280 && it.height <= 960 && it.width >= 320 }
            .minBy { kotlin.math.abs(it.width - 960) }
        val angle = info.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 0
        val worker = HandlerThread("saturn-camera").apply { start() }
        frames = worker
        val output = ImageReader.newInstance(size.width, size.height, ImageFormat.YUV_420_888, 2)
        reader = output
        var last = 0L
        output.setOnImageAvailableListener({ source ->
            runCatching {
                source.acquireLatestImage()?.use { frame ->
                    val now = SystemClock.elapsedRealtime()
                    if (running != id || now - last < 330) return@use
                    last = now
                    val rotation = (angle - host.windowManager.defaultDisplay.rotation * 90 + 360) % 360
                    sendFrame(id, frame, rotation)
                }
            }
        }, Handler(worker.looper))
        manager.openCamera(name, object : CameraDevice.StateCallback() {
            override fun onDisconnected(device: CameraDevice) {
                device.close()
                if (running == id) fail(id)
            }
            override fun onError(device: CameraDevice, error: Int) = onDisconnected(device)
            override fun onOpened(device: CameraDevice) {
                if (running != id) return device.close()
                camera = device
                runCatching {
                    val request = device.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW)
                    request.addTarget(output.surface)
                    request.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE)
                    device.createCaptureSession(listOf(output.surface), object : CameraCaptureSession.StateCallback() {
                        override fun onConfigured(session: CameraCaptureSession) {
                            if (running != id) return session.close()
                            runCatching { session.setRepeatingRequest(request.build(), null, ui) }.onFailure { fail(id) }
                        }
                        override fun onConfigureFailed(session: CameraCaptureSession) {
                            if (running == id) fail(id)
                        }
                    }, ui)
                }.onFailure { fail(id) }
            }
        }, ui)
    }

    private fun sendFrame(id: String, image: Image, angle: Int) {
        val plane = image.planes.first()
        val row = plane.rowStride
        val pixel = plane.pixelStride
        val bytes = plane.buffer
        val w = image.width
        val h = image.height
        val width = if (angle % 180 != 0) h else w
        val height = if (angle % 180 != 0) w else h
        val out = ByteArray(w * h)
        for (y in 0 until h) for (x in 0 until w) {
            val at = when (angle) {
                90 -> x * h + (h - 1 - y)
                180 -> (h - 1 - y) * w + w - 1 - x
                270 -> (w - 1 - x) * h + y
                else -> y * w + x
            }
            out[at] = bytes.get(y * row + x * pixel)
        }
        if (running == id) {
            SaturnActivity.emit(JSONObject().put("kind", "scanFrame").put("id", id).put("width", width)
                .put("height", height).put("data", Base64.encodeToString(out, Base64.NO_WRAP)))
        }
    }
}
