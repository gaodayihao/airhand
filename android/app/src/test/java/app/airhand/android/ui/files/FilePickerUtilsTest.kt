package app.airhand.android.ui.files

import app.airhand.android.controller.FsEntry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import java.util.Calendar

class FilePickerUtilsTest {
    private fun entry(name: String, kind: String = "file", mtime: Long? = null) =
        FsEntry(name = name, kind = kind, size = 128L, mtime = mtime, readonly = false)

    @Test
    fun classifyFileIconCoversExtensionsAndSpecialKinds() {
        assertEquals(FileIconKind.FOLDER, classifyFileIcon(entry("Docs", kind = "dir")))
        assertEquals(FileIconKind.LINK, classifyFileIcon(entry("alias", kind = "link")))
        assertEquals(FileIconKind.IMAGE, classifyFileIcon(entry("photo.HEIC")))
        assertEquals(FileIconKind.VIDEO, classifyFileIcon(entry("movie.mkv")))
        assertEquals(FileIconKind.AUDIO, classifyFileIcon(entry("track.mp3")))
        assertEquals(FileIconKind.PDF, classifyFileIcon(entry("paper.PDF")))
        assertEquals(FileIconKind.WORD, classifyFileIcon(entry("letter.docx")))
        assertEquals(FileIconKind.EXCEL, classifyFileIcon(entry("data.csv")))
        assertEquals(FileIconKind.PPT, classifyFileIcon(entry("deck.pptx")))
        assertEquals(FileIconKind.ARCHIVE, classifyFileIcon(entry("bundle.7z")))
        assertEquals(FileIconKind.CODE, classifyFileIcon(entry("Main.kt")))
        assertEquals(FileIconKind.CODE, classifyFileIcon(entry("Makefile")))
        assertEquals(FileIconKind.CONFIG, classifyFileIcon(entry("config.toml")))
        assertEquals(FileIconKind.TEXT, classifyFileIcon(entry("readme.md")))
        assertEquals(FileIconKind.EXECUTABLE, classifyFileIcon(entry("install.sh")))
        assertEquals(FileIconKind.ANDROID, classifyFileIcon(entry("app-release.apk")))
        assertEquals(FileIconKind.FONT, classifyFileIcon(entry("mono.ttf")))
        assertEquals(FileIconKind.DATABASE, classifyFileIcon(entry("cache.sqlite3")))
        assertEquals(FileIconKind.OTHER, classifyFileIcon(entry(".envrc")))
        assertEquals(FileIconKind.OTHER, classifyFileIcon(entry("plainfile")))
    }

    @Test
    fun formatRemoteMtimeIncludesHoursMinutesSeconds() {
        assertNull(formatRemoteMtime(null))
        assertNull(formatRemoteMtime(0L))
        val cal = Calendar.getInstance().apply {
            set(2026, Calendar.MARCH, 5, 9, 4, 7)
            set(Calendar.MILLISECOND, 0)
        }
        assertEquals("2026-03-05 09:04:07", formatRemoteMtime(cal.timeInMillis))
    }

    @Test
    fun nextFileSortTogglesAndDefaultsProperly() {
        assertEquals(FileSort(FileSortField.NAME, FileSortDir.DESC), nextFileSort(FileSort(), FileSortField.NAME))
        assertEquals(FileSort(FileSortField.MTIME, FileSortDir.DESC), nextFileSort(FileSort(), FileSortField.MTIME))
        assertEquals(
            FileSort(FileSortField.MTIME, FileSortDir.ASC),
            nextFileSort(FileSort(FileSortField.MTIME, FileSortDir.DESC), FileSortField.MTIME),
        )
        assertEquals(
            FileSort(FileSortField.NAME, FileSortDir.ASC),
            nextFileSort(FileSort(FileSortField.MTIME, FileSortDir.ASC), FileSortField.NAME),
        )
    }

    @Test
    fun sortFsEntriesKeepsFoldersFirstAndSortsByNameOrMtime() {
        val list = listOf(
            entry("file10.txt", mtime = 2000L),
            entry("DirB", kind = "dir", mtime = 1000L),
            entry("file2.txt", mtime = 3000L),
            entry("dirA", kind = "dir", mtime = 4000L),
            entry("no_time.bin", mtime = null),
        )

        assertEquals(
            listOf("dirA", "DirB", "file2.txt", "file10.txt", "no_time.bin"),
            sortFsEntries(list, FileSort(FileSortField.NAME, FileSortDir.ASC)).map { it.name },
        )
        assertEquals(
            listOf("DirB", "dirA", "no_time.bin", "file10.txt", "file2.txt"),
            sortFsEntries(list, FileSort(FileSortField.NAME, FileSortDir.DESC)).map { it.name },
        )
        assertEquals(
            listOf("dirA", "DirB", "file2.txt", "file10.txt", "no_time.bin"),
            sortFsEntries(list, FileSort(FileSortField.MTIME, FileSortDir.DESC)).map { it.name },
        )
        assertEquals(
            listOf("DirB", "dirA", "no_time.bin", "file10.txt", "file2.txt"),
            sortFsEntries(list, FileSort(FileSortField.MTIME, FileSortDir.ASC)).map { it.name },
        )
    }
}
