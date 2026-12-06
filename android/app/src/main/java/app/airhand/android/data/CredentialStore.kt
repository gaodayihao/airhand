package app.airhand.android.data

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import android.util.Log
import app.airhand.android.core.optStringOrNull
import org.json.JSONObject
import java.io.File
import java.security.GeneralSecurityException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

internal data class EncryptedEntry(val iv: String, val ct: String)

internal interface CredentialCrypto {
    fun encrypt(plaintext: ByteArray): EncryptedEntry
    fun decrypt(entry: EncryptedEntry): ByteArray
}

private class AndroidKeyStoreCrypto : CredentialCrypto {
    private fun loadOrCreateKey(): SecretKey {
        val ks = KeyStore.getInstance(KEYSTORE_PROVIDER).apply { load(null) }
        val existing = try {
            ks.getKey(KEY_ALIAS, null) as? SecretKey
        } catch (_: GeneralSecurityException) {
            runCatching { ks.deleteEntry(KEY_ALIAS) }
            null
        }
        if (existing != null) return existing
        val spec = KeyGenParameterSpec.Builder(
            KEY_ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        val kg = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE_PROVIDER)
        kg.init(spec)
        return kg.generateKey()
    }

    override fun encrypt(plaintext: ByteArray): EncryptedEntry {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        try {
            cipher.init(Cipher.ENCRYPT_MODE, loadOrCreateKey())
        } catch (e: GeneralSecurityException) {
            // 若旧密钥已失效（例如系统安全设置变更），删除旧别名并重新生成密钥
            runCatching {
                KeyStore.getInstance(KEYSTORE_PROVIDER).apply {
                    load(null)
                    deleteEntry(KEY_ALIAS)
                }
            }
            cipher.init(Cipher.ENCRYPT_MODE, loadOrCreateKey())
        }
        val iv = cipher.iv
        val ct = cipher.doFinal(plaintext)
        return EncryptedEntry(
            iv = Base64.encodeToString(iv, Base64.NO_WRAP),
            ct = Base64.encodeToString(ct, Base64.NO_WRAP),
        )
    }

    override fun decrypt(entry: EncryptedEntry): ByteArray {
        val iv = Base64.decode(entry.iv, Base64.DEFAULT)
        val ct = Base64.decode(entry.ct, Base64.DEFAULT)
        val key = loadOrCreateKey()
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, iv))
        return cipher.doFinal(ct)
    }

    private companion object {
        const val KEYSTORE_PROVIDER = "AndroidKeyStore"
        const val KEY_ALIAS = "airhand_lock_creds_v1"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
    }
}

/**
 * 本地加密保存的 Windows 锁屏登录密码（按被控端公钥 `hostKey` 绑定，使用 AndroidKeyStore AES-256-GCM，不上云）。
 * 严禁在任何日志中打印明文密码。
 */
class CredentialStore internal constructor(
    private val readText: () -> String?,
    private val writeText: (String) -> Unit,
    private val crypto: CredentialCrypto,
) {
    private val lock = Any()

    constructor(ctx: Context) : this(
        readText = { JsonFile.read(File(ctx.filesDir, FILE_NAME)) },
        writeText = { JsonFile.write(File(ctx.filesDir, FILE_NAME), it) },
        crypto = AndroidKeyStoreCrypto(),
    )

    fun has(hostKey: String): Boolean {
        if (hostKey.isBlank()) return false
        synchronized(lock) {
            return loadLocked().containsKey(hostKey)
        }
    }

    fun get(hostKey: String): String? {
        if (hostKey.isBlank()) return null
        synchronized(lock) {
            val entries = loadLocked()
            val entry = entries[hostKey] ?: return null
            return try {
                val bytes = crypto.decrypt(entry)
                try {
                    String(bytes, Charsets.UTF_8)
                } finally {
                    bytes.fill(0)
                }
            } catch (e: Exception) {
                Log.w("airhand", "failed to decrypt lock credential, clearing entry: ${e.javaClass.simpleName}")
                entries.remove(hostKey)
                saveLocked(entries)
                null
            }
        }
    }

    fun save(hostKey: String, password: String) {
        if (hostKey.isBlank() || password.isEmpty()) return
        synchronized(lock) {
            val entries = loadLocked()
            val plain = password.toByteArray(Charsets.UTF_8)
            val encrypted = try {
                crypto.encrypt(plain)
            } finally {
                plain.fill(0)
            }
            entries[hostKey] = encrypted
            saveLocked(entries)
        }
    }

    fun clear(hostKey: String) {
        if (hostKey.isBlank()) return
        synchronized(lock) {
            val entries = loadLocked()
            if (entries.remove(hostKey) != null) {
                saveLocked(entries)
            }
        }
    }

    private fun loadLocked(): MutableMap<String, EncryptedEntry> {
        val raw = readText() ?: return mutableMapOf()
        val out = mutableMapOf<String, EncryptedEntry>()
        try {
            val obj = JSONObject(raw)
            val keys = obj.keys()
            while (keys.hasNext()) {
                val k = keys.next()
                val item = obj.optJSONObject(k) ?: continue
                val iv = item.optStringOrNull("iv")?.takeIf { it.isNotEmpty() } ?: continue
                val ct = item.optStringOrNull("ct")?.takeIf { it.isNotEmpty() } ?: continue
                out[k] = EncryptedEntry(iv = iv, ct = ct)
            }
        } catch (_: Exception) {
            return mutableMapOf()
        }
        return out
    }

    private fun saveLocked(entries: Map<String, EncryptedEntry>) {
        val root = JSONObject()
        for ((k, v) in entries) {
            root.put(k, JSONObject().put("iv", v.iv).put("ct", v.ct))
        }
        writeText(root.toString())
    }

    private companion object {
        const val FILE_NAME = "lock_creds.json"
    }
}
