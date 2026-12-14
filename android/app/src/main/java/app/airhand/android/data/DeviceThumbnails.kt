package app.airhand.android.data

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.AtomicFile
import android.util.Log
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import java.io.File
import java.util.concurrent.ConcurrentHashMap

/**
 * 本地缓存与持久化的设备桌面封面缩略图（保存在 `filesDir/thumbs/<code>.jpg`）。
 */
object DeviceThumbnails {
    private val cache = ConcurrentHashMap<String, Bitmap>()
    private val _version = MutableStateFlow(0)
    val version: StateFlow<Int> = _version.asStateFlow()

    private fun fileFor(context: Context, code: String): File {
        val dir = File(context.filesDir, "thumbs")
        if (!dir.exists()) dir.mkdirs()
        return File(dir, "$code.jpg")
    }

    fun peek(code: String): Bitmap? = cache[code]

    fun load(context: Context, code: String): Bitmap? {
        cache[code]?.let { return it }
        val f = fileFor(context, code)
        if (!f.exists()) return null
        val bmp = runCatching { BitmapFactory.decodeFile(f.absolutePath) }.getOrNull() ?: return null
        cache[code] = bmp
        return bmp
    }

    fun save(context: Context, code: String, bitmap: Bitmap) {
        val f = fileFor(context, code)
        val af = AtomicFile(f)
        val out = af.startWrite()
        try {
            bitmap.compress(Bitmap.CompressFormat.JPEG, 82, out)
            af.finishWrite(out)
            cache[code] = bitmap
            _version.value = _version.value + 1
        } catch (e: Exception) {
            af.failWrite(out)
            Log.w("airhand", "can't save thumb for $code: $e")
        }
    }
}
