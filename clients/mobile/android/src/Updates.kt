package dev.saturn.mobile

import android.content.Context
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.util.Base64
import androidx.core.content.FileProvider
import java.io.DataInputStream
import java.io.File
import java.io.FileOutputStream
import java.security.MessageDigest
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference
import okhttp3.OkHttpClient
import okhttp3.Request
import org.json.JSONArray
import org.json.JSONObject

/** All staging is private. Package identity, monotonic version, release
 * digest and the full installed certificate are checked twice. */
internal object Updates {
    private const val BLOCK = 524288
    private const val LIMIT = 268435456
    private const val REPOSITORY = "solidt-io/Saturn"
    private const val PUBLIC_EXPO_DEBUG = "fac61745dc0903786fb9ede62a962b399f7348f0bb6f899b8332667591033b9c"
    private val worker = Executors.newSingleThreadExecutor()
    private val http = OkHttpClient.Builder().followSslRedirects(false).build()

    private data class Staged(val epoch: Long, val id: String, val file: File,
                              val hash: String, val version: Long, val size: Long)
    private val epoch = AtomicLong()
    private val staged = AtomicReference<Staged?>(null)

    fun clear() {
        epoch.incrementAndGet()
        staged.set(null)
    }

    fun left(context: Context) {
        val pending = staged.getAndSet(null) ?: return
        worker.execute {
            fun eligible() = pending.epoch == epoch.get() && !SaturnActivity.visible
            val result = runCatching {
                check(Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && eligible())
                val pm = context.packageManager
                val installed = pm.getPackageInfo(context.packageName, PackageManager.GET_SIGNING_CERTIFICATES)
                check(signer(installed) != PUBLIC_EXPO_DEBUG && verified(pm, installed, pending.file,
                    pending.hash, pending.version, pending.size))
                Automatic.request(context, pending.file, pending.version, ::eligible)
            }
            SaturnActivity.emit(JSONObject().put("kind", "updated").put("id", pending.id)
                .put("event", if (result.isSuccess) "requested" else "manual"))
        }
    }

    fun transfer(context: Context, payload: String) {
        val current = epoch.get()
        worker.execute {
            val request = runCatching { JSONObject(payload) }.getOrNull() ?: return@execute
            val report = JSONObject().put("kind", "updated").put("id", request.getString("id"))
            val event = runCatching { process(context, request, report, current) }.getOrElse { "failed" }
            SaturnActivity.emit(report.put("event", event))
        }
    }

    private fun ByteArray.hex() = joinToString("") { "%02x".format(it) }

    private fun signer(info: PackageInfo): String {
        val cert = checkNotNull(info.signingInfo?.apkContentsSigners?.singleOrNull())
        return MessageDigest.getInstance("SHA-256").digest(cert.toByteArray()).hex()
    }

    private fun process(c: Context, request: JSONObject, result: JSONObject, current: Long): String {
        check(Build.VERSION.SDK_INT >= 28 && request.getString("kind") == "update")
        val pm = c.packageManager
        val installed = pm.getPackageInfo(c.packageName, PackageManager.GET_SIGNING_CERTIFICATES)
        val signature = signer(installed)
        if (signature == PUBLIC_EXPO_DEBUG) return "mismatch"
        val op = request.getString("op")
        if (op == "consent") {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S || !SaturnActivity.visible || current != epoch.get()) return "manual"
            if (pm.canRequestPackageInstalls()) return "permitted"
            c.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + c.packageName))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            return "permission"
        }
        val info = if (op == "stable" || op == "nightly") {
            val release = github(signature, op == "nightly") ?: return "current"
            if (release.has("mismatch")) return "mismatch"
            release
        } else request.getJSONObject("release")
        val hash = info.getString("sha256")
        val version = info.getLong("versionCode")
        val size = info.getLong("size")
        require(hash.matches(Regex("[a-f0-9]{64}")) && size in 1..LIMIT.toLong() && version in 1..2100000000L)
        if (version <= installed.longVersionCode) return "current"
        if (op == "compare" || op == "stable" || op == "nightly") {
            result.put("release", info)
            return "offered"
        }
        val folder = File(c.cacheDir, "saturn-native-release")
        val file = File(folder, "$hash.apk")
        folder.mkdirs()
        if (op == "arm") {
            if (!Automatic.eligible(c, version) || current != epoch.get() || !SaturnActivity.visible) return "manual"
            if (!verified(pm, installed, file, hash, version, size)) return "mismatch"
            if (current != epoch.get() || !SaturnActivity.visible) return "manual"
            staged.set(Staged(current, request.getString("id"), file, hash, version, size))
            return "armed"
        }
        if (op == "install") {
            if (!verified(pm, installed, file, hash, version, size)) return "mismatch"
            check(SaturnActivity.visible)
            val allowed = pm.canRequestPackageInstalls()
            val intent = if (allowed) {
                val uri = FileProvider.getUriForFile(c, c.packageName + ".updates", file)
                Intent(Intent.ACTION_VIEW).setDataAndType(uri, "application/vnd.android.package-archive")
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            } else {
                Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + c.packageName))
            }
            c.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            return if (allowed) "installer" else "permission"
        }
        if (op == "begin") {
            folder.listFiles()?.filter { it != file }?.forEach { it.delete() }
            if (file.length() > size || (file.length() != size && file.length() % BLOCK != 0L)) {
                check(file.delete())
            }
            if (request.optBoolean("github") && file.length() < size) {
                download(file, version, signature, size)
            }
        } else {
            check(op == "append")
            val offset = request.getLong("offset")
            require(offset == file.length() && offset in 0 until size && offset % BLOCK == 0L)
            val data = request.getString("data")
            require(data.length <= 700000)
            val bytes = Base64.decode(data, Base64.NO_WRAP)
            require(bytes.size.toLong() == minOf(BLOCK.toLong(), size - offset))
            FileOutputStream(file, true).use { it.write(bytes) }
        }
        if (file.length() < size) {
            result.put("offset", file.length())
            return "next"
        }
        if (runCatching { verified(pm, installed, file, hash, version, size) }.getOrDefault(false)) {
            return "ready"
        }
        file.delete()
        return "mismatch"
    }

    private fun verified(pm: PackageManager, installed: PackageInfo, file: File,
                         hash: String, version: Long, size: Long): Boolean {
        if (file.length() != size) return false
        val digest = MessageDigest.getInstance("SHA-256")
        file.inputStream().buffered().use { input ->
            val bytes = ByteArray(65536)
            while (true) {
                val n = input.read(bytes)
                if (n < 0) break
                digest.update(bytes, 0, n)
            }
        }
        if (digest.digest().hex() != hash) return false
        val candidate = pm.getPackageArchiveInfo(file.path, PackageManager.GET_SIGNING_CERTIFICATES) ?: return false
        return candidate.packageName == installed.packageName && candidate.longVersionCode == version &&
            candidate.longVersionCode > installed.longVersionCode && signer(candidate) == signer(installed)
    }

    private fun github(signature: String, nightly: Boolean): JSONObject? {
        for (page in 1..10) {
            val request = Request.Builder()
                .url("https://api.github.com/repos/$REPOSITORY/releases?per_page=100&page=$page")
                .header("Accept", "application/vnd.github+json").build()
            val releases = http.newCall(request).execute().use { response ->
                check(response.isSuccessful)
                val source = checkNotNull(response.body).source()
                val limit = 8L * 1024 * 1024
                check(!source.request(limit + 1))
                JSONArray(source.readUtf8())
            }
            val candidates = (0 until releases.length()).map { releases.getJSONObject(it) }
                .filter { !it.getBoolean("draft") && (nightly || !it.getBoolean("prerelease")) }
                .mapNotNull { item ->
                    val tag = item.getString("tag_name")
                    if (!tag.matches(Regex("android-[1-9][0-9]{0,9}"))) null
                    else tag.substring(8).toLong() to item
                }
            val latest = candidates.maxByOrNull { it.first }
            if (latest != null) {
                val assets = latest.second.getJSONArray("assets")
                val name = "Saturn-arm64-v8a-${signature.take(16)}.apk"
                val apk = (0 until assets.length()).map { assets.getJSONObject(it) }
                    .firstOrNull { it.getString("name") == name && it.getString("state") == "uploaded" }
                    ?: return JSONObject().put("mismatch", true)
                val hash = apk.getString("digest")
                require(hash.startsWith("sha256:"))
                return JSONObject().put("sha256", hash.substring(7)).put("size", apk.getLong("size"))
                    .put("versionCode", latest.first)
            }
            if (releases.length() < 100) return null
        }
        error("No Android release in the first ten pages")
    }

    private fun download(file: File, version: Long, signature: String, size: Long) {
        val name = "Saturn-arm64-v8a-${signature.take(16)}.apk"
        val request = Request.Builder().url("https://github.com/$REPOSITORY/releases/download/android-$version/$name")
            .header("Accept-Encoding", "identity")
        val offset = file.length()
        if (offset > 0) request.header("Range", "bytes=$offset-")
        http.newCall(request.build()).execute().use { response ->
            val resume = offset > 0 && response.code == 206 &&
                response.header("Content-Range") == "bytes $offset-${size - 1}/$size"
            require(response.code == 200 || resume)
            val input = DataInputStream(checkNotNull(response.body).byteStream())
            val bytes = ByteArray(BLOCK)
            var remaining = if (resume) size - offset else size
            FileOutputStream(file, resume).use { output ->
                while (remaining > 0) {
                    val count = minOf(remaining, BLOCK.toLong()).toInt()
                    input.readFully(bytes, 0, count)
                    output.write(bytes, 0, count)
                    remaining -= count
                }
                check(input.read() == -1)
            }
        }
    }
}
