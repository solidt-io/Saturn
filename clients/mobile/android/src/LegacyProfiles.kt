package dev.saturn.mobile

import android.content.Context
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import org.json.JSONObject

/** Read Saturn's own default Expo SecureStore account after an in-place upgrade.
 * The old record and key are left intact for rollback. */
internal fun recoverRecord(context: Context, key: String): String? {
    require(key == "saturn.machines" || key == "saturn.android.updates" || key == "saturn.voice")
    val preferences = context.getSharedPreferences("SecureStore", Context.MODE_PRIVATE)
    val raw = preferences.getString("key_v1-$key", null)
        ?: preferences.getString(key, null)
        ?: return null
    require(raw.length <= 120 * 1024)
    val record = JSONObject(raw)
    require(record.getString("scheme") == "aes")
    require(!record.optBoolean("requireAuthentication", false))
    require(record.optString("keystoreAlias", "key_v1") == "key_v1")
    val algorithm = "AES/GCM/NoPadding"
    val alias = if (record.optBoolean("usesKeystoreSuffix", false)) {
        "$algorithm:key_v1:keystoreUnauthenticated"
    } else {
        "$algorithm:key_v1"
    }
    val vault = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    val entry = vault.getEntry(alias, null) as? KeyStore.SecretKeyEntry ?: return null
    val tag = record.getInt("tlen")
    require(tag in 96..128)
    val iv = Base64.decode(record.getString("iv"), Base64.DEFAULT)
    val cipher = Cipher.getInstance(algorithm)
    cipher.init(Cipher.DECRYPT_MODE, entry.secretKey, GCMParameterSpec(tag, iv))
    val clear = cipher.doFinal(Base64.decode(record.getString("ct"), Base64.DEFAULT))
    return try {
        require(clear.size <= 60 * 1024)
        String(clear, Charsets.UTF_8)
    } finally {
        clear.fill(0)
    }
}
