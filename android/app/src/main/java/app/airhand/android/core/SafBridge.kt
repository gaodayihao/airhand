package app.airhand.android.core

import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.util.Log
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import app.airhand.android.AirhandApp
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.Locale

/**
 * Android 原生媒体/文档选择器（Photo Picker & SAF）与下载落盘桥接：
 *
 * 1. 上传照片/视频、文件、文件夹全部使用系统原生选择器（无需任何存储权限）；
 * 2. 上传只向 Rust 传相对路径 + `content://` URI 元数据，Rust 实际读取时才经 JNI 回调 [openFd]
 *    按需打开并 `detachFd()`，彻底避免大文件夹上传触及进程 `EMFILE` 上限；
 * 3. 下载落盘到公共 `Download/Airhand/<设备名>/`（API 29+ 走 `MediaStore.Downloads` + `IS_PENDING`，
 *    API 24-28 走应用外部下载目录 + `FileProvider`）。
 */
object SafBridge {
    private const val TAG = "SafBridge"

    data class UploadEntry(
        val relativePath: List<String>,
        val size: Long,
        val mtime: Long?,
        val uri: String,
    ) {
        fun toJson(): JSONObject = JSONObject().apply {
            put("relativePath", JSONArray(relativePath))
            put("size", size)
            if (mtime != null) put("mtime", mtime)
            put("uri", uri)
        }
    }

    data class DownloadDest(
        val uri: Uri,
        val legacyFile: File?,
        val mimeType: String?,
        val displayName: String,
    )

    data class PendingDownloadDest(
        val dest: DownloadDest,
        val pfd: ParcelFileDescriptor,
    )

    /** Rust JNI 回调：按需打开只读 FD 并移交所有权（失败返回 -1，绝不抛异常穿过 JNI） */
    @JvmStatic
    fun openFd(uriStr: String): Int = runCatching {
        val uri = Uri.parse(uriStr)
        AirhandApp.instance.contentResolver.openFileDescriptor(uri, "r")?.detachFd() ?: -1
    }.onFailure {
        Log.w(TAG, "openFd failed for $uriStr", it)
    }.getOrDefault(-1)

    fun sanitizeName(raw: String): String {
        val cleaned = raw.trim().replace(Regex("[\\\\/:*?\"<>|\\u0000]"), "_")
        return when {
            cleaned.isEmpty() || cleaned == "." || cleaned == ".." -> "file"
            else -> cleaned
        }
    }

    private fun sanitizeDirPath(segments: List<String>): List<String> =
        segments.mapNotNull { seg ->
            val t = seg.trim()
            if (t.isEmpty() || t == "." || t == "..") null else sanitizeName(t)
        }

    /** 将原生 Photo Picker / `OpenMultipleDocuments` 选中的多文件 URI 列表转为上传清单 */
    fun collectDocuments(context: Context, uris: List<Uri>): List<UploadEntry> {
        val resolver = context.contentResolver
        val out = ArrayList<UploadEntry>(uris.size)
        val used = HashSet<String>()
        for (uri in uris) {
            runCatching {
                var name = uri.lastPathSegment?.substringAfterLast('/') ?: "file"
                var size = -1L
                // 仅查通用的 OpenableColumns（Photo Picker URI 查 Document.COLUMN_LAST_MODIFIED 可能抛异常）
                resolver.query(
                    uri,
                    arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE),
                    null,
                    null,
                    null,
                )?.use { c ->
                    if (c.moveToFirst()) {
                        c.getString(0)?.takeIf { it.isNotBlank() }?.let { name = it }
                        if (!c.isNull(1)) size = c.getLong(1)
                    }
                }
                val mtime: Long? = if (DocumentsContract.isDocumentUri(context, uri)) {
                    runCatching {
                        resolver.query(
                            uri,
                            arrayOf(DocumentsContract.Document.COLUMN_LAST_MODIFIED),
                            null,
                            null,
                            null,
                        )?.use { c ->
                            if (c.moveToFirst() && !c.isNull(0)) c.getLong(0).takeIf { it > 0 } else null
                        }
                    }.getOrNull()
                } else {
                    null
                }
                if (size < 0) {
                    resolver.openFileDescriptor(uri, "r")?.use { pfd ->
                        if (pfd.statSize >= 0) size = pfd.statSize
                    }
                }
                if (size < 0) return@runCatching
                val clean = uniqueLeaf(sanitizeName(name), used)
                out += UploadEntry(listOf(clean), size, mtime, uri.toString())
            }.onFailure {
                Log.w(TAG, "collectDocuments skipped $uri", it)
            }
        }
        return out
    }

    private fun uniqueLeaf(name: String, used: MutableSet<String>): String {
        if (used.add(name)) return name
        val dot = name.lastIndexOf('.')
        val stem = if (dot > 0) name.substring(0, dot) else name
        val ext = if (dot > 0) name.substring(dot) else ""
        var n = 1
        while (true) {
            val candidate = "$stem ($n)$ext"
            if (used.add(candidate)) return candidate
            n++
        }
    }

    /** 将 `OpenDocumentTree` 选中的文件夹递归展开为带多级 `relativePath` 的上传清单（不打开 FD） */
    fun collectDocumentTree(context: Context, treeUri: Uri): List<UploadEntry> {
        val resolver = context.contentResolver
        val rootDocId = DocumentsContract.getTreeDocumentId(treeUri)
        val rootDocUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, rootDocId)
        var rootName = "folder"
        resolver.query(
            rootDocUri,
            arrayOf(DocumentsContract.Document.COLUMN_DISPLAY_NAME),
            null,
            null,
            null,
        )?.use { c ->
            if (c.moveToFirst()) {
                c.getString(0)?.takeIf { it.isNotBlank() }?.let { rootName = it }
            }
        }
        val cleanRoot = sanitizeName(rootName)
        val out = ArrayList<UploadEntry>()
        val stack = ArrayDeque<Pair<String, List<String>>>()
        stack.addLast(rootDocId to listOf(cleanRoot))

        while (stack.isNotEmpty()) {
            val (docId, prefix) = stack.removeFirst()
            val childrenUri = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, docId)
            val projection = arrayOf(
                DocumentsContract.Document.COLUMN_DOCUMENT_ID,
                DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                DocumentsContract.Document.COLUMN_MIME_TYPE,
                DocumentsContract.Document.COLUMN_SIZE,
                DocumentsContract.Document.COLUMN_LAST_MODIFIED,
            )
            runCatching {
                resolver.query(childrenUri, projection, null, null, null)?.use { c ->
                    val idIdx = c.getColumnIndex(DocumentsContract.Document.COLUMN_DOCUMENT_ID)
                    val nameIdx = c.getColumnIndex(DocumentsContract.Document.COLUMN_DISPLAY_NAME)
                    val mimeIdx = c.getColumnIndex(DocumentsContract.Document.COLUMN_MIME_TYPE)
                    val sizeIdx = c.getColumnIndex(DocumentsContract.Document.COLUMN_SIZE)
                    val mtimeIdx = c.getColumnIndex(DocumentsContract.Document.COLUMN_LAST_MODIFIED)
                    while (c.moveToNext()) {
                        val childId = if (idIdx >= 0) c.getString(idIdx) else null
                        val childName = if (nameIdx >= 0) c.getString(nameIdx) else null
                        if (childId.isNullOrBlank() || childName.isNullOrBlank()) continue
                        val mime = if (mimeIdx >= 0) c.getString(mimeIdx) else null
                        val cleanChild = sanitizeName(childName)
                        val rel = prefix + cleanChild
                        if (mime == DocumentsContract.Document.MIME_TYPE_DIR) {
                            stack.addLast(childId to rel)
                        } else {
                            val size = if (sizeIdx >= 0 && !c.isNull(sizeIdx)) c.getLong(sizeIdx) else 0L
                            val mtime = if (mtimeIdx >= 0 && !c.isNull(mtimeIdx)) {
                                c.getLong(mtimeIdx).takeIf { it > 0 }
                            } else null
                            val docUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, childId)
                            out += UploadEntry(rel, size.coerceAtLeast(0L), mtime, docUri.toString())
                        }
                    }
                }
            }.onFailure {
                Log.w(TAG, "collectDocumentTree failed at $docId", it)
            }
        }
        return out
    }

    /** 在公共 `Download/Airhand/<设备名>/` 创建待写入的本地目标文件并返回可写 FD */
    fun createDownloadTarget(
        context: Context,
        deviceName: String,
        remotePath: List<String>,
    ): PendingDownloadDest? {
        val cleanPath = sanitizeDirPath(remotePath)
        if (cleanPath.isEmpty()) return null
        val fileName = cleanPath.last()
        val subDirs = cleanPath.dropLast(1)
        val deviceFolder = sanitizeName(deviceName.ifBlank { "Device" })
        val mime = guessMimeType(fileName)

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val relDir = (listOf(Environment.DIRECTORY_DOWNLOADS, "Airhand", deviceFolder) + subDirs)
                .joinToString("/")
            val values = ContentValues().apply {
                put(MediaStore.MediaColumns.DISPLAY_NAME, fileName)
                put(MediaStore.MediaColumns.RELATIVE_PATH, relDir)
                if (mime != null) put(MediaStore.MediaColumns.MIME_TYPE, mime)
                put(MediaStore.MediaColumns.IS_PENDING, 1)
            }
            val resolver = context.contentResolver
            val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values) ?: return null
            val pfd = runCatching { resolver.openFileDescriptor(uri, "rw") }.getOrNull()
            if (pfd == null) {
                runCatching { resolver.delete(uri, null, null) }
                return null
            }
            return PendingDownloadDest(
                DownloadDest(uri, legacyFile = null, mimeType = mime, displayName = fileName),
                pfd,
            )
        }

        val base = context.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS) ?: context.filesDir
        val dir = File(base, (listOf("Airhand", deviceFolder) + subDirs).joinToString(File.separator))
        if (!dir.exists() && !dir.mkdirs()) return null
        val target = uniqueLegacyFile(dir, fileName)
        val pfd = runCatching {
            ParcelFileDescriptor.open(
                target,
                ParcelFileDescriptor.MODE_CREATE or ParcelFileDescriptor.MODE_TRUNCATE or ParcelFileDescriptor.MODE_READ_WRITE,
            )
        }.getOrNull() ?: return null
        val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", target)
        return PendingDownloadDest(
            DownloadDest(uri, legacyFile = target, mimeType = mime, displayName = target.name),
            pfd,
        )
    }

    private fun uniqueLegacyFile(dir: File, name: String): File {
        var f = File(dir, name)
        if (!f.exists()) return f
        val dot = name.lastIndexOf('.')
        val stem = if (dot > 0) name.substring(0, dot) else name
        val ext = if (dot > 0) name.substring(dot) else ""
        var n = 1
        while (true) {
            f = File(dir, "$stem ($n)$ext")
            if (!f.exists()) return f
            n++
        }
    }

    /** 传输完成后发布 `IS_PENDING=0`，若取消或失败则删除未完成文件 */
    fun finalizeDownload(context: Context, dest: DownloadDest, success: Boolean) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && dest.legacyFile == null) {
            val resolver = context.contentResolver
            if (success) {
                val values = ContentValues().apply {
                    put(MediaStore.MediaColumns.IS_PENDING, 0)
                }
                runCatching { resolver.update(dest.uri, values, null, null) }
            } else {
                runCatching { resolver.delete(dest.uri, null, null) }
            }
        } else {
            if (!success) {
                runCatching { dest.legacyFile?.delete() }
            }
        }
    }

    fun openDownloadedFile(context: Context, uri: Uri, mimeType: String?) {
        val intent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, mimeType ?: "*/*")
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        runCatching { context.startActivity(intent) }.onFailure {
            Log.w(TAG, "cannot open downloaded file $uri", it)
        }
    }

    fun guessMimeType(name: String): String? {
        val ext = name.substringAfterLast('.', "").lowercase(Locale.ROOT)
        if (ext.isEmpty()) return null
        return MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)
    }
}
