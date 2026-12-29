package dev.saturn.mobile

import android.annotation.TargetApi
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.os.Build
import java.io.File

/**
 * This receiver is private. System-required interaction falls back to the
 * visible Install button. No Intent from the callback is ever launched.
 */
class UpdateResult : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != context.packageName + ".SELF_UPDATE") return
        val id = intent.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, -1)
        if (id < 0 || id != intent.getIntExtra("saturn.session", -2)) return
        if (intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE) ==
            PackageInstaller.STATUS_PENDING_USER_ACTION) {
            runCatching { context.packageManager.packageInstaller.abandonSession(id) }
        }
    }
}

/** Only an opted-in, re-verified update of Saturn itself is eligible. */
internal object Automatic {
    private const val PREFS = "saturn.native.updates"

    fun eligible(context: Context, version: Long): Boolean =
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
            context.packageManager.canRequestPackageInstalls() &&
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getLong("attempted", -1) < version

    @TargetApi(Build.VERSION_CODES.S)
    fun request(context: Context, file: File, version: Long, valid: () -> Boolean) {
        check(eligible(context, version) && valid())
        val installer = context.packageManager.packageInstaller
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
        params.setAppPackageName(context.packageName)
        params.setSize(file.length())
        params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
        val id = installer.createSession(params)
        try {
            installer.openSession(id).use { session ->
                session.openWrite("base.apk", 0, file.length()).use { output ->
                    file.inputStream().buffered().use { input -> input.copyTo(output) }
                    session.fsync(output)
                }
                check(valid() && eligible(context, version))
                val intent = Intent(context, UpdateResult::class.java)
                    .setAction(context.packageName + ".SELF_UPDATE")
                    .putExtra("saturn.session", id)
                // PackageInstaller supplies the result extras. The component
                // is explicit and internal to this package.
                val callback = PendingIntent.getBroadcast(context, id, intent,
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE)
                check(context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
                    .edit().putLong("attempted", version).commit())
                check(valid())
                session.commit(callback.intentSender)
            }
        } catch (error: Throwable) {
            runCatching { installer.abandonSession(id) }
            throw error
        }
    }
}
