package app.airhand.android.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.security.GeneralSecurityException
import java.security.SecureRandom
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class CredentialStoreTest {
    private class JvmAesGcmCrypto : CredentialCrypto {
        private val key: SecretKey = KeyGenerator.getInstance("AES").apply { init(256) }.generateKey()
        private val rng = SecureRandom()

        override fun encrypt(plaintext: ByteArray): EncryptedEntry {
            val iv = ByteArray(12).also(rng::nextBytes)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.ENCRYPT_MODE, key, GCMParameterSpec(128, iv))
            val ct = cipher.doFinal(plaintext)
            return EncryptedEntry(iv = toHex(iv), ct = toHex(ct))
        }

        override fun decrypt(entry: EncryptedEntry): ByteArray {
            val iv = fromHex(entry.iv)
            val ct = fromHex(entry.ct)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, iv))
            return cipher.doFinal(ct)
        }
    }

    @Test
    fun saveGetOverwriteAndClearRoundtrip() {
        var json: String? = null
        val store = CredentialStore(
            readText = { json },
            writeText = { json = it },
            crypto = JvmAesGcmCrypto(),
        )
        val keyA = "a".repeat(64)
        val keyB = "b".repeat(64)

        assertFalse(store.has(keyA))
        assertNull(store.get(keyA))

        store.save(keyA, "P@ssw0rd!中文")
        store.save(keyB, "123456")
        assertTrue(store.has(keyA))
        assertTrue(store.has(keyB))
        assertEquals("P@ssw0rd!中文", store.get(keyA))
        assertEquals("123456", store.get(keyB))
        // 持久化 JSON 中不得出现明文密码
        assertFalse(json!!.contains("P@ssw0rd"))
        assertFalse(json!!.contains("123456"))

        // 覆盖更新
        store.save(keyA, "new-pin-9999")
        assertEquals("new-pin-9999", store.get(keyA))

        // 清除单台设备不影响另一台
        store.clear(keyA)
        assertFalse(store.has(keyA))
        assertNull(store.get(keyA))
        assertTrue(store.has(keyB))
        assertEquals("123456", store.get(keyB))
    }

    @Test
    fun corruptedCiphertextClearsEntryAndReturnsNull() {
        val key = "c".repeat(64)
        var json: String? = null
        val failingCrypto = object : CredentialCrypto {
            override fun encrypt(plaintext: ByteArray) = EncryptedEntry(iv = "0011", ct = "2233")
            override fun decrypt(entry: EncryptedEntry): ByteArray {
                throw AEADBadTagException("tampered")
            }
        }
        val store = CredentialStore(
            readText = { json },
            writeText = { json = it },
            crypto = failingCrypto,
        )
        store.save(key, "secret")
        assertTrue(store.has(key))

        assertNull(store.get(key))
        assertFalse(store.has(key))

        // 损坏的 JSON 也能安全降级为空
        val corruptJsonStore = CredentialStore(
            readText = { "{not-json" },
            writeText = { json = it },
            crypto = object : CredentialCrypto {
                override fun encrypt(plaintext: ByteArray) = throw GeneralSecurityException()
                override fun decrypt(entry: EncryptedEntry) = throw GeneralSecurityException()
            },
        )
        assertFalse(corruptJsonStore.has(key))
        assertNull(corruptJsonStore.get(key))
    }

    private companion object {
        fun toHex(b: ByteArray): String = b.joinToString("") { "%02x".format(it) }
        fun fromHex(s: String): ByteArray = ByteArray(s.length / 2) {
            s.substring(it * 2, it * 2 + 2).toInt(16).toByte()
        }
    }
}
