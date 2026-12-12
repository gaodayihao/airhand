package app.airhand.android.controller

import app.airhand.android.core.Codec
import app.airhand.android.core.Quality
import app.airhand.android.core.SafBridge
import app.airhand.android.ui.files.formatBytes
import app.airhand.android.ui.files.joinRemotePath
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class FileManagerProtocolTest {
    @Test
    fun connectWithFileTransferBuildsCorrectJson() {
        val q = Quality(30, 4000, 1080, true, Codec.H264)
        val normal = Commands.connect("123456", null, q)
        assertFalse(normal.has("fileTransfer"))

        val headless = Commands.connect("123456", null, q, fileTransfer = true)
        assertTrue(headless.getBoolean("fileTransfer"))
        assertFalse(headless.has("terminal"))
        assertEquals("connect", headless.getString("cmd"))
        assertEquals("123456", headless.getString("code"))
    }

    @Test
    fun fileManagerCommandsMatchRustBridgeShape() {
        val listRoots = Commands.fsListRoots(3, 10)
        assertEquals("fsRequest", listRoots.getString("cmd"))
        assertEquals(3, listRoots.getInt("sid"))
        assertEquals("listRoots", listRoots.getJSONObject("req").getString("type"))
        assertEquals(10, listRoots.getJSONObject("req").getInt("req"))

        val listDir = Commands.fsListDir(3, 11, "C:\\Users", "512")
        assertEquals("listDir", listDir.getJSONObject("req").getString("type"))
        assertEquals("C:\\Users", listDir.getJSONObject("req").getString("path"))
        assertEquals("512", listDir.getJSONObject("req").getString("cursor"))

        val mkdir = Commands.fsMkdir(3, 12, "C:\\Users", "Docs")
        assertEquals("mkdir", mkdir.getJSONObject("req").getString("type"))
        assertEquals("Docs", mkdir.getJSONObject("req").getString("name"))

        val rename = Commands.fsRename(3, 13, "C:\\Users\\a.txt", "b.txt")
        assertEquals("rename", rename.getJSONObject("req").getString("type"))
        assertEquals("b.txt", rename.getJSONObject("req").getString("newName"))

        val delete = Commands.fsDelete(3, 14, listOf("C:\\Users\\b.txt"))
        assertEquals("delete", delete.getJSONObject("req").getString("type"))
        assertEquals(1, delete.getJSONObject("req").getJSONArray("paths").length())

        val prepDl = Commands.fsPrepareDownload(3, 15, listOf("C:\\Users\\c.zip"))
        assertEquals("prepareDownload", prepDl.getJSONObject("req").getString("type"))

        val managed = Commands.fsManagedOffer(3, 7)
        assertEquals("fsManagedOffer", managed.getString("cmd"))
        assertEquals(7, managed.getInt("clip"))

        val uploadEntry = SafBridge.UploadEntry(listOf("sub", "photo.jpg"), 2048L, 1700000000L, "content://doc/1")
        val prepUl = Commands.fsPrepareUpload(3, 16, "D:\\Recv", "rename")
        assertEquals("fsRequest", prepUl.getString("cmd"))
        assertEquals("prepareUpload", prepUl.getJSONObject("req").getString("type"))
        assertEquals("D:\\Recv", prepUl.getJSONObject("req").getString("destDir"))
        assertEquals("rename", prepUl.getJSONObject("req").getString("conflict"))

        val offerUl = Commands.fsOfferUpload(3, JSONArray().put(uploadEntry.toJson()))
        assertEquals("fsOfferUpload", offerUl.getString("cmd"))
        assertEquals("content://doc/1", offerUl.getJSONArray("entries").getJSONObject(0).getString("uri"))

        val upload = Commands.fsUpload(3, "D:\\Recv", "rename", 16, JSONArray().put(uploadEntry.toJson()))
        assertEquals("fsUpload", upload.getString("cmd"))
        assertEquals("D:\\Recv", upload.getString("destDir"))
        assertEquals("rename", upload.getString("conflict"))
        assertEquals(16, upload.getInt("req"))
        assertEquals("content://doc/1", upload.getJSONArray("entries").getJSONObject(0).getString("uri"))

        val dl = Commands.fsDownload(3, 7, 99L, JSONArray().put(JSONObject().put("remotePath", JSONArray(listOf("c.zip"))).put("size", 1024).put("destFd", 42)))
        assertEquals("fsDownload", dl.getString("cmd"))
        assertEquals(99L, dl.getLong("jobId"))

        val cancel = Commands.fsCancelJob(3, 99L)
        assertEquals("fsCancelJob", cancel.getString("cmd"))
        assertEquals(99L, cancel.getLong("jobId"))

        val limit = Commands.fsSetRateLimit(3, FsRateLimit.LIMIT_5M.wire)
        assertEquals("fsSetRateLimit", limit.getString("cmd"))
        assertEquals("5m", limit.getString("limit"))
    }

    @Test
    fun parsesRootsEntriesStatesAndHelpers() {
        val root = FsRoot.parse(
            JSONObject("""{"id":"c","name":"Local Disk (C:)","path":"C:\\","kind":"drive","totalBytes":500,"freeBytes":null}"""),
        )
        assertEquals("c", root.id)
        assertEquals(500L, root.totalBytes)
        assertNull(root.freeBytes)

        val entry = FsEntry.parse(
            JSONObject("""{"name":"Photos","kind":"dir","size":0,"mtime":1700000000,"readonly":true}"""),
        )
        assertTrue(entry.isDir)
        assertTrue(entry.readonly)
        assertEquals(1700000000L, entry.mtime)

        assertEquals(TransferState.ACTIVE, TransferState.fromWire("active"))
        assertEquals(TransferState.COMPLETED, TransferState.fromWire("completed"))
        assertEquals(TransferState.CANCELLED, TransferState.fromWire("cancelled"))
        assertEquals(TransferState.FAILED, TransferState.fromWire("failed"))
        assertEquals(FsRateLimit.AUTO, FsRateLimit.fromWire("unknown"))
        assertEquals(FsRateLimit.LIMIT_10M, FsRateLimit.fromWire("10m"))

        assertEquals("C:\\Users\\file.txt", joinRemotePath("C:\\Users", "file.txt"))
        assertEquals("C:\\file.txt", joinRemotePath("C:\\", "file.txt"))
        assertEquals("/home/user/file.txt", joinRemotePath("/home/user", "file.txt"))
        assertEquals("512 B", formatBytes(512))
        assertEquals("1.5 KB", formatBytes(1536))
    }
}
