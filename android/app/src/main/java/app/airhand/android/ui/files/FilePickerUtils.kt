package app.airhand.android.ui.files

import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.Article
import androidx.compose.material.icons.automirrored.outlined.InsertDriveFile
import androidx.compose.material.icons.outlined.Android
import androidx.compose.material.icons.outlined.AudioFile
import androidx.compose.material.icons.outlined.Code
import androidx.compose.material.icons.outlined.DataObject
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.FolderZip
import androidx.compose.material.icons.outlined.FontDownload
import androidx.compose.material.icons.outlined.Image
import androidx.compose.material.icons.outlined.Link
import androidx.compose.material.icons.outlined.Movie
import androidx.compose.material.icons.outlined.PictureAsPdf
import androidx.compose.material.icons.outlined.Slideshow
import androidx.compose.material.icons.outlined.Storage
import androidx.compose.material.icons.outlined.TableChart
import androidx.compose.material.icons.outlined.Terminal
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import app.airhand.android.controller.FsEntry
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

enum class FileIconKind {
    FOLDER,
    LINK,
    IMAGE,
    VIDEO,
    AUDIO,
    PDF,
    WORD,
    EXCEL,
    PPT,
    ARCHIVE,
    CODE,
    CONFIG,
    TEXT,
    EXECUTABLE,
    ANDROID,
    FONT,
    DATABASE,
    OTHER,
}

enum class FileSortField { NAME, MTIME }
enum class FileSortDir { ASC, DESC }

data class FileSort(
    val field: FileSortField = FileSortField.NAME,
    val dir: FileSortDir = FileSortDir.ASC,
)

data class FileIconSpec(
    val icon: ImageVector,
    val tint: Color,
)

private val EXT_TO_KIND: Map<String, FileIconKind> = buildMap {
    fun reg(kind: FileIconKind, vararg exts: String) {
        for (ext in exts) put(ext, kind)
    }
    reg(
        FileIconKind.IMAGE,
        "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico",
        "heic", "heif", "avif", "tif", "tiff", "psd", "raw", "cr2", "nef", "dng",
    )
    reg(
        FileIconKind.VIDEO,
        "mp4", "mkv", "avi", "mov", "wmv", "flv", "webm", "m4v",
        "mpg", "mpeg", "3gp", "rmvb", "vob",
    )
    reg(
        FileIconKind.AUDIO,
        "mp3", "wav", "flac", "aac", "ogg", "m4a", "wma", "opus", "mid", "midi", "ape", "aiff",
    )
    reg(FileIconKind.PDF, "pdf")
    reg(FileIconKind.WORD, "doc", "docx", "odt", "rtf", "pages", "wps")
    reg(FileIconKind.EXCEL, "xls", "xlsx", "csv", "ods", "numbers", "tsv", "et")
    reg(FileIconKind.PPT, "ppt", "pptx", "odp", "key", "dps")
    reg(
        FileIconKind.ARCHIVE,
        "zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "zst", "iso", "cab", "dmg", "pkg",
    )
    reg(
        FileIconKind.CODE,
        "js", "jsx", "ts", "tsx", "mjs", "cjs", "py", "rs", "go", "java", "kt", "kts",
        "c", "h", "cpp", "hpp", "cc", "cs", "swift", "rb", "php", "html", "htm", "css",
        "scss", "less", "vue", "svelte", "sql", "lua", "dart", "r", "scala", "zig",
        "pl", "groovy", "gradle",
    )
    reg(
        FileIconKind.CONFIG,
        "json", "jsonc", "yaml", "yml", "toml", "xml", "ini", "cfg", "conf", "env", "properties", "lock",
    )
    reg(
        FileIconKind.TEXT,
        "txt", "md", "markdown", "log", "rst", "tex", "nfo", "srt", "ass", "vtt", "lrc",
    )
    reg(
        FileIconKind.EXECUTABLE,
        "exe", "msi", "bat", "cmd", "ps1", "sh", "bash", "zsh", "app", "appimage",
        "deb", "rpm", "bin", "dll", "so", "dylib",
    )
    reg(FileIconKind.ANDROID, "apk", "aab", "xapk", "apks")
    reg(FileIconKind.FONT, "ttf", "otf", "woff", "woff2", "eot")
    reg(FileIconKind.DATABASE, "db", "sqlite", "sqlite3", "mdb", "accdb", "parquet")
}

private val CODE_BASENAMES = setOf("dockerfile", "makefile", "cmakelists.txt")

/** Classify a remote entry into a file icon category by kind and filename extension. */
fun classifyFileIcon(entry: FsEntry): FileIconKind {
    if (entry.isDir) return FileIconKind.FOLDER
    if (entry.kind == "link") return FileIconKind.LINK
    val lower = entry.name.lowercase(Locale.ROOT)
    if (lower in CODE_BASENAMES) return FileIconKind.CODE
    val dot = lower.lastIndexOf('.')
    if (dot <= 0 || dot == lower.lastIndex) return FileIconKind.OTHER
    val ext = lower.substring(dot + 1)
    return EXT_TO_KIND[ext] ?: FileIconKind.OTHER
}

/** Format a millisecond timestamp as `yyyy-MM-dd HH:mm:ss` in the device locale. */
fun formatRemoteMtime(ms: Long?): String? {
    if (ms == null || ms <= 0L) return null
    return SimpleDateFormat("yyyy-MM-dd HH:mm:ss", Locale.getDefault()).format(Date(ms))
}

/** Compute the next sort state when tapping a sort chip. */
fun nextFileSort(current: FileSort, field: FileSortField): FileSort {
    if (current.field == field) {
        val toggled = if (current.dir == FileSortDir.ASC) FileSortDir.DESC else FileSortDir.ASC
        return FileSort(field, toggled)
    }
    val defaultDir = if (field == FileSortField.MTIME) FileSortDir.DESC else FileSortDir.ASC
    return FileSort(field, defaultDir)
}

internal fun compareNaturalIgnoreCase(a: String, b: String): Int {
    var i = 0
    var j = 0
    while (i < a.length && j < b.length) {
        val ca = a[i]
        val cb = b[j]
        if (ca in '0'..'9' && cb in '0'..'9') {
            var ea = i
            while (ea < a.length && a[ea] in '0'..'9') ea++
            var eb = j
            while (eb < b.length && b[eb] in '0'..'9') eb++

            var za = i
            while (za < ea && a[za] == '0') za++
            var zb = j
            while (zb < eb && b[zb] == '0') zb++

            val lenDiff = (ea - za) - (eb - zb)
            if (lenDiff != 0) return lenDiff
            for (k in 0 until (ea - za)) {
                val dc = a[za + k].compareTo(b[zb + k])
                if (dc != 0) return dc
            }
            val rawLenDiff = (ea - i) - (eb - j)
            if (rawLenDiff != 0) return rawLenDiff
            i = ea
            j = eb
        } else {
            val la = ca.lowercaseChar()
            val lb = cb.lowercaseChar()
            if (la != lb) return la.compareTo(lb)
            i++
            j++
        }
    }
    val lenCmp = a.length.compareTo(b.length)
    if (lenCmp != 0) return lenCmp
    return a.compareTo(b)
}

/** Return a new sorted list of entries, always keeping directories before files/links. */
fun sortFsEntries(entries: List<FsEntry>, sort: FileSort): List<FsEntry> {
    val factor = if (sort.dir == FileSortDir.ASC) 1 else -1
    return entries.sortedWith { a, b ->
        if (a.isDir != b.isDir) return@sortedWith if (a.isDir) -1 else 1
        when (sort.field) {
            FileSortField.MTIME -> {
                val am = a.mtime?.takeIf { it > 0L } ?: 0L
                val bm = b.mtime?.takeIf { it > 0L } ?: 0L
                if (am != bm) am.compareTo(bm) * factor
                else compareNaturalIgnoreCase(a.name, b.name)
            }
            FileSortField.NAME -> compareNaturalIgnoreCase(a.name, b.name) * factor
        }
    }
}

@Composable
fun fileIconSpec(entry: FsEntry): FileIconSpec = when (classifyFileIcon(entry)) {
    FileIconKind.FOLDER -> FileIconSpec(Icons.Outlined.Folder, Color(0xFFF59E0B))
    FileIconKind.LINK -> FileIconSpec(Icons.Outlined.Link, Color(0xFF0EA5E9))
    FileIconKind.IMAGE -> FileIconSpec(Icons.Outlined.Image, Color(0xFF10B981))
    FileIconKind.VIDEO -> FileIconSpec(Icons.Outlined.Movie, Color(0xFF8B5CF6))
    FileIconKind.AUDIO -> FileIconSpec(Icons.Outlined.AudioFile, Color(0xFFEC4899))
    FileIconKind.PDF -> FileIconSpec(Icons.Outlined.PictureAsPdf, Color(0xFFEF4444))
    FileIconKind.WORD -> FileIconSpec(Icons.Outlined.Description, Color(0xFF3B82F6))
    FileIconKind.EXCEL -> FileIconSpec(Icons.Outlined.TableChart, Color(0xFF16A34A))
    FileIconKind.PPT -> FileIconSpec(Icons.Outlined.Slideshow, Color(0xFFF97316))
    FileIconKind.ARCHIVE -> FileIconSpec(Icons.Outlined.FolderZip, Color(0xFFD97706))
    FileIconKind.CODE -> FileIconSpec(Icons.Outlined.Code, Color(0xFF06B6D4))
    FileIconKind.CONFIG -> FileIconSpec(Icons.Outlined.DataObject, Color(0xFF6366F1))
    FileIconKind.TEXT -> FileIconSpec(Icons.AutoMirrored.Outlined.Article, Color(0xFF64748B))
    FileIconKind.EXECUTABLE -> FileIconSpec(Icons.Outlined.Terminal, Color(0xFF14B8A6))
    FileIconKind.ANDROID -> FileIconSpec(Icons.Outlined.Android, Color(0xFF22C55E))
    FileIconKind.FONT -> FileIconSpec(Icons.Outlined.FontDownload, Color(0xFFF43F5E))
    FileIconKind.DATABASE -> FileIconSpec(Icons.Outlined.Storage, Color(0xFF7C3AED))
    FileIconKind.OTHER -> FileIconSpec(
        Icons.AutoMirrored.Outlined.InsertDriveFile,
        MaterialTheme.colorScheme.onSurfaceVariant,
    )
}
