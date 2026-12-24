package app.airhand.android.controller

import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import app.airhand.android.AirhandApp
import app.airhand.android.core.Codec
import app.airhand.android.core.Native
import app.airhand.android.core.OsKind
import app.airhand.android.core.Problem
import app.airhand.android.core.Quality
import app.airhand.android.core.SafBridge
import app.airhand.android.core.ServerState
import app.airhand.android.core.optStringOrNull
import app.airhand.android.data.deviceKey
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import kotlin.concurrent.thread

enum class FsRateLimit(val wire: String) {
    AUTO("auto"),
    LIMIT_2M("2m"),
    LIMIT_5M("5m"),
    LIMIT_10M("10m"),
    UNLIMITED("unlimited");

    companion object {
        fun fromWire(s: String?): FsRateLimit =
            entries.firstOrNull { it.wire == s } ?: AUTO
    }
}

enum class FsConflict(val wire: String) {
    RENAME("rename"),
    OVERWRITE("overwrite"),
    SKIP("skip"),
}

enum class TransferDirection { UPLOAD, DOWNLOAD }

enum class TransferState {
    ACTIVE,
    COMPLETED,
    CANCELLED,
    FAILED;

    val terminal: Boolean get() = this != ACTIVE

    companion object {
        fun fromWire(s: String?): TransferState = when (s) {
            "completed" -> COMPLETED
            "cancelled" -> CANCELLED
            "failed" -> FAILED
            else -> ACTIVE
        }
    }
}

data class FsRoot(
    val id: String,
    val name: String,
    val path: String,
    val kind: String,
    val totalBytes: Long?,
    val freeBytes: Long?,
) {
    companion object {
        fun parse(o: JSONObject): FsRoot = FsRoot(
            id = o.optString("id"),
            name = o.optString("name"),
            path = o.optString("path"),
            kind = o.optString("kind"),
            totalBytes = if (o.isNull("totalBytes")) null else o.optLong("totalBytes"),
            freeBytes = if (o.isNull("freeBytes")) null else o.optLong("freeBytes"),
        )
    }
}

data class FsEntry(
    val name: String,
    val kind: String,
    val size: Long,
    val mtime: Long?,
    val readonly: Boolean,
) {
    val isDir: Boolean get() = kind == "dir"

    companion object {
        fun parse(o: JSONObject): FsEntry = FsEntry(
            name = o.optString("name"),
            kind = o.optString("kind"),
            size = o.optLong("size"),
            mtime = if (o.isNull("mtime")) null else o.optLong("mtime"),
            readonly = o.optBoolean("readonly", false),
        )
    }
}

data class TransferJob(
    val jobId: Long,
    val direction: TransferDirection,
    val fileName: String,
    val doneFiles: Int,
    val totalFiles: Int,
    val doneBytes: Long,
    val totalBytes: Long,
    val speedBps: Long,
    val state: TransferState,
    val error: String? = null,
    val openUri: android.net.Uri? = null,
    val openMime: String? = null,
)

/**
 * 独立文件管理器控制器：可绑定到无画面 [FileSession]（入口一），也可挂载到控屏 [RemoteSession]（入口二）。
 *
 * 负责远端磁盘/目录分页浏览、新建/重命名/删除、SAF 多文件/文件夹上传、流式下载到公共 `Download/Airhand/`
 * 以及双向传输队列状态管理。
 */
class FileManagerController(
    private val app: AirhandApp,
    private val deviceCode: String,
    private val handleProvider: () -> Long,
    private val sidProvider: () -> Int,
    private val deviceNameProvider: () -> String,
    fsEvents: SharedFlow<JSONObject>,
    downloadProgress: SharedFlow<JSONObject>,
    val isEmbedded: Boolean,
    defaultRateLimit: FsRateLimit = if (isEmbedded) FsRateLimit.AUTO else FsRateLimit.UNLIMITED,
    private val deviceId: String = deviceKey(app.controller.address, deviceCode),
) {
    private sealed interface ResumeSpec {
        data class Upload(
            val entries: List<SafBridge.UploadEntry>,
            val destDir: String,
            val policy: String,
        ) : ResumeSpec

        data class Download(val paths: List<String>) : ResumeSpec
    }

    private data class PendingUploadBatch(
        val entries: List<SafBridge.UploadEntry>,
        val entriesJson: JSONArray,
        val destDir: String,
        val policy: String,
        val totalFiles: Int,
        val totalBytes: Long,
        val firstName: String,
    )

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val nextReq = AtomicInteger(1)
    private val nextDownloadJobId = AtomicLong(0x4000_0000_0000_0001L)

    @Volatile
    private var latestRootsReq = 0

    @Volatile
    private var latestDirReq = 0

    @Volatile
    private var activeDirAppend = false

    private val initialSavedDir = app.devices.get(deviceId)?.remoteUploadDir?.trim().orEmpty()

    @Volatile
    private var userPinnedUploadDir = initialSavedDir.isNotEmpty()

    private val pendingOps = ConcurrentHashMap<Int, String>()
    private val pendingUploads = ConcurrentHashMap<Int, PendingUploadBatch>()
    private val pendingDownloads = ConcurrentHashMap<Int, List<String>>()
    private val downloadDests = ConcurrentHashMap<Long, List<SafBridge.DownloadDest>>()
    private val jobSpecs = ConcurrentHashMap<Long, ResumeSpec>()
    private val pendingResume = java.util.concurrent.CopyOnWriteArrayList<Pair<Long, ResumeSpec>>()

    val roots = MutableStateFlow<List<FsRoot>>(emptyList())
    val currentPath = MutableStateFlow("")
    val parentPath = MutableStateFlow<String?>(null)
    val entries = MutableStateFlow<List<FsEntry>>(emptyList())
    val nextCursor = MutableStateFlow<String?>(null)
    val totalEntries = MutableStateFlow(0)
    val loadingDir = MutableStateFlow(false)
    val loadingMore = MutableStateFlow(false)
    val remoteError = MutableStateFlow<String?>(null)

    val uploadDestDir = MutableStateFlow(initialSavedDir)
    val rateLimit = MutableStateFlow(defaultRateLimit)
    val conflict = MutableStateFlow(FsConflict.RENAME)

    val jobs = MutableStateFlow<List<TransferJob>>(emptyList())
    val activeJobCount = MutableStateFlow(0)

    private val _notices = MutableSharedFlow<String>(extraBufferCapacity = 16)
    val notices: SharedFlow<String> = _notices.asSharedFlow()

    init {
        scope.launch {
            fsEvents.collect { handleFsEvent(it) }
        }
        scope.launch {
            downloadProgress.collect { handleDownloadProgress(it) }
        }
    }

    fun onSessionLive() {
        scope.launch {
            setRateLimit(rateLimit.value)
            if (roots.value.isEmpty()) {
                refreshRoots()
            } else if (currentPath.value.isNotBlank()) {
                openDir(currentPath.value)
            }
            if (pendingResume.isNotEmpty()) {
                val toResume = pendingResume.toList()
                pendingResume.clear()
                for ((oldJobId, spec) in toResume) {
                    synchronized(jobs) {
                        val list = jobs.value.filter { it.jobId != oldJobId }
                        jobs.value = list
                        recountActive()
                    }
                    jobSpecs.remove(oldJobId)
                    when (spec) {
                        is ResumeSpec.Upload -> uploadEntries(spec.entries, spec.destDir, spec.policy)
                        is ResumeSpec.Download -> downloadPaths(spec.paths)
                    }
                }
            }
        }
    }

    fun onSessionLost(willRetry: Boolean) {
        scope.launch {
            loadingDir.value = false
            loadingMore.value = false
            pendingOps.clear()
            pendingUploads.clear()
            pendingDownloads.clear()
            for ((_, dests) in downloadDests) {
                for (d in dests) SafBridge.finalizeDownload(app, d, success = false)
            }
            downloadDests.clear()
            synchronized(jobs) {
                val list = jobs.value.map { j ->
                    if (j.state.terminal) {
                        j
                    } else {
                        val spec = if (willRetry) jobSpecs[j.jobId] else null
                        if (spec != null) {
                            if (pendingResume.none { it.first == j.jobId }) {
                                pendingResume.add(j.jobId to spec)
                            }
                            j.copy(speedBps = 0L)
                        } else {
                            jobSpecs.remove(j.jobId)
                            j.copy(state = TransferState.FAILED, speedBps = 0L, error = "closed")
                        }
                    }
                }
                jobs.value = list
                recountActive()
            }
        }
    }

    fun refreshRoots() {
        val req = nextReq.getAndIncrement()
        latestRootsReq = req
        sendCmd(Commands.fsListRoots(sidProvider(), req))
    }

    fun openDir(path: String) {
        if (path.isBlank()) return
        val req = nextReq.getAndIncrement()
        latestDirReq = req
        activeDirAppend = false
        loadingDir.value = true
        loadingMore.value = false
        remoteError.value = null
        sendCmd(Commands.fsListDir(sidProvider(), req, path, null))
    }

    fun loadMore() {
        val cursor = nextCursor.value ?: return
        val path = currentPath.value
        if (path.isBlank() || loadingMore.value || loadingDir.value) return
        val req = nextReq.getAndIncrement()
        latestDirReq = req
        activeDirAppend = true
        loadingMore.value = true
        sendCmd(Commands.fsListDir(sidProvider(), req, path, cursor))
    }

    fun refreshDir() {
        val p = currentPath.value
        if (p.isNotBlank()) openDir(p) else refreshRoots()
    }

    fun goUp() {
        val p = parentPath.value
        if (!p.isNullOrBlank()) openDir(p)
    }

    fun setUploadDestDir(path: String) {
        val clean = path.trim()
        if (clean.isEmpty()) return
        userPinnedUploadDir = true
        uploadDestDir.value = clean
        app.devices.setRemoteUploadDir(deviceCode, clean)
    }

    fun mkdir(parent: String, name: String) {
        val clean = name.trim()
        if (parent.isBlank() || clean.isEmpty()) return
        val req = nextReq.getAndIncrement()
        pendingOps[req] = "mkdir"
        sendCmd(Commands.fsMkdir(sidProvider(), req, parent, clean))
    }

    fun setRateLimit(limit: FsRateLimit) {
        rateLimit.value = limit
        val h = handleProvider()
        val sid = sidProvider()
        if (h == 0L || sid < 0) return
        scope.launch(Dispatchers.IO) {
            Native.ctlCall(h, Commands.fsSetRateLimit(sid, limit.wire).toString())
        }
    }

    fun setConflict(policy: FsConflict) {
        conflict.value = policy
    }

    fun downloadPaths(paths: List<String>) {
        if (paths.isEmpty()) return
        val h = handleProvider()
        val sid = sidProvider()
        if (h == 0L || sid < 0) {
            _notices.tryEmit("notConnected")
            return
        }
        val req = nextReq.getAndIncrement()
        pendingDownloads[req] = paths
        scope.launch(Dispatchers.IO) {
            val r = callJson(h, Commands.fsPrepareDownload(sid, req, paths))
            if (r.has("err")) {
                pendingDownloads.remove(req)
                _notices.tryEmit(r.optJSONObject("err")?.optString("kind") ?: "failed")
            }
        }
    }

    fun uploadEntries(
        entries: List<SafBridge.UploadEntry>,
        destOverride: String? = null,
        policyOverride: String? = null,
    ) {
        if (entries.isEmpty()) return
        val dest = destOverride?.takeIf { it.isNotBlank() }
            ?: uploadDestDir.value.ifBlank { defaultUploadRootPath(roots.value) ?: currentPath.value }
        if (dest.isBlank()) {
            _notices.tryEmit("invalidPath")
            return
        }
        val h = handleProvider()
        val sid = sidProvider()
        if (h == 0L || sid < 0) {
            _notices.tryEmit("notConnected")
            return
        }
        val req = nextReq.getAndIncrement()
        val arr = JSONArray()
        for (e in entries) arr.put(e.toJson())
        val policy = policyOverride ?: conflict.value.wire
        val totalBytes = entries.sumOf { it.size }
        val firstName = entries.first().relativePath.lastOrNull() ?: "upload"
        pendingUploads[req] = PendingUploadBatch(
            entries = entries,
            entriesJson = arr,
            destDir = dest,
            policy = policy,
            totalFiles = entries.size,
            totalBytes = totalBytes,
            firstName = firstName,
        )
        // 先发 PrepareUpload 并等待被控端 OpResult(ok=true) 回执，再发 Offer（避免 Control/Bulk 跨流竞态导致 invalidPath）
        scope.launch(Dispatchers.IO) {
            val r = callJson(h, Commands.fsPrepareUpload(sid, req, dest, policy))
            if (r.has("err")) {
                pendingUploads.remove(req)
                _notices.tryEmit(r.optJSONObject("err")?.optString("kind") ?: "failed")
            }
        }
    }

    fun cancelJob(jobId: Long) {
        pendingResume.removeAll { it.first == jobId }
        jobSpecs.remove(jobId)
        val h = handleProvider()
        val sid = sidProvider()
        if (h == 0L || sid < 0) {
            upsertJob(jobId) { existing ->
                if (existing == null || existing.state.terminal) existing
                else existing.copy(state = TransferState.CANCELLED, speedBps = 0L)
            }
            return
        }
        scope.launch(Dispatchers.IO) {
            Native.ctlCall(h, Commands.fsCancelJob(sid, jobId).toString())
        }
    }

    fun clearCompletedJobs() {
        jobs.value = jobs.value.filter { !it.state.terminal }
        recountActive()
    }

    fun dispose() {
        pendingResume.clear()
        jobSpecs.clear()
        val h = handleProvider()
        val sid = sidProvider()
        for (j in jobs.value) {
            if (!j.state.terminal && h != 0L && sid >= 0) {
                Native.ctlCall(h, Commands.fsCancelJob(sid, j.jobId).toString())
            }
        }
        for ((_, dests) in downloadDests) {
            for (d in dests) SafBridge.finalizeDownload(app, d, success = false)
        }
        downloadDests.clear()
        scope.cancel()
    }

    private fun sendCmd(cmd: JSONObject) {
        val h = handleProvider()
        val sid = sidProvider()
        if (h == 0L || sid < 0) return
        scope.launch(Dispatchers.IO) {
            val r = callJson(h, cmd)
            if (r.has("err")) {
                loadingDir.value = false
                loadingMore.value = false
                _notices.tryEmit(r.optJSONObject("err")?.optString("kind") ?: "failed")
            }
        }
    }

    private fun callJson(h: Long, cmd: JSONObject): JSONObject =
        runCatching { JSONObject(Native.ctlCall(h, cmd.toString())) }
            .getOrElse { JSONObject().put("err", JSONObject().put("kind", "failed").put("detail", it.toString())) }

    private fun handleFsEvent(ev: JSONObject) {
        when (ev.optString("type")) {
            "roots" -> {
                val req = ev.optInt("req")
                if (req != 0 && req != latestRootsReq && roots.value.isNotEmpty()) return
                val err = ev.optStringOrNull("error")
                if (err != null) {
                    remoteError.value = ev.optStringOrNull("detail") ?: err
                    return
                }
                val arr = ev.optJSONArray("roots") ?: JSONArray()
                val parsed = (0 until arr.length()).map { FsRoot.parse(arr.getJSONObject(it)) }
                roots.value = parsed
                if (!userPinnedUploadDir && uploadDestDir.value.isBlank()) {
                    defaultUploadRootPath(parsed)?.let { uploadDestDir.value = it }
                }
            }

            "dirPage" -> {
                val req = ev.optInt("req")
                if (req != latestDirReq) return
                loadingDir.value = false
                loadingMore.value = false
                val err = ev.optStringOrNull("error")
                if (err != null) {
                    remoteError.value = ev.optStringOrNull("detail") ?: err
                    return
                }
                val path = ev.optString("path")
                val parent = ev.optStringOrNull("parent")
                val cursor = ev.optStringOrNull("nextCursor")
                val total = ev.optInt("total")
                val arr = ev.optJSONArray("entries") ?: JSONArray()
                val page = (0 until arr.length()).map { FsEntry.parse(arr.getJSONObject(it)) }

                currentPath.value = path
                parentPath.value = parent
                nextCursor.value = cursor
                totalEntries.value = total
                remoteError.value = null
                entries.value = if (activeDirAppend) entries.value + page else page
            }

            "opResult" -> {
                val req = ev.optInt("req")
                val ok = ev.optBoolean("ok", false)
                val uploadBatch = pendingUploads.remove(req)
                if (uploadBatch != null) {
                    if (ok) {
                        val h = handleProvider()
                        val sid = sidProvider()
                        if (h == 0L || sid < 0) {
                            _notices.tryEmit("notConnected")
                            return
                        }
                        scope.launch(Dispatchers.IO) {
                            val r = callJson(h, Commands.fsOfferUpload(sid, uploadBatch.entriesJson))
                            val okObj = r.optJSONObject("ok")
                            if (okObj != null) {
                                val jobId = okObj.optLong("jobId")
                                jobSpecs[jobId] = ResumeSpec.Upload(
                                    entries = uploadBatch.entries,
                                    destDir = uploadBatch.destDir,
                                    policy = uploadBatch.policy,
                                )
                                upsertJob(jobId) { existing ->
                                    existing ?: TransferJob(
                                        jobId = jobId,
                                        direction = TransferDirection.UPLOAD,
                                        fileName = uploadBatch.firstName,
                                        doneFiles = 0,
                                        totalFiles = uploadBatch.totalFiles,
                                        doneBytes = 0L,
                                        totalBytes = uploadBatch.totalBytes,
                                        speedBps = 0L,
                                        state = TransferState.ACTIVE,
                                    )
                                }
                            } else {
                                _notices.tryEmit(r.optJSONObject("err")?.optString("kind") ?: "failed")
                            }
                        }
                    } else {
                        val errCode = ev.optStringOrNull("error")
                        if ((errCode == "notFound" || errCode == "invalidPath") && userPinnedUploadDir && uploadDestDir.value == uploadBatch.destDir) {
                            // 已保存的远端接收目录可能已被删除：自动回退默认下载目录
                            userPinnedUploadDir = false
                            app.devices.setRemoteUploadDir(deviceCode, null)
                            uploadDestDir.value = defaultUploadRootPath(roots.value).orEmpty()
                        }
                        val detail = ev.optStringOrNull("detail") ?: errCode ?: "failed"
                        _notices.tryEmit(detail)
                    }
                    return
                }
                val op = pendingOps.remove(req)
                if (!ok) {
                    val detail = ev.optStringOrNull("detail") ?: ev.optStringOrNull("error") ?: "failed"
                    _notices.tryEmit(detail)
                } else if (op == "mkdir") {
                    refreshDir()
                }
            }

            "downloadPrepared" -> {
                val req = ev.optInt("req")
                val paths = pendingDownloads.remove(req)
                val err = ev.optStringOrNull("error")
                if (err != null) {
                    _notices.tryEmit(ev.optStringOrNull("detail") ?: err)
                    return
                }
                val clip = ev.optInt("clip")
                startManagedDownload(clip, paths)
            }

            "uploadProgress" -> {
                val jobId = ev.optLong("jobId")
                val state = TransferState.fromWire(ev.optStringOrNull("state"))
                val err = ev.optStringOrNull("error")
                if (state.terminal) jobSpecs.remove(jobId)
                upsertJob(jobId) { existing ->
                    TransferJob(
                        jobId = jobId,
                        direction = TransferDirection.UPLOAD,
                        fileName = ev.optString("fileName").ifBlank { existing?.fileName ?: "" },
                        doneFiles = ev.optInt("doneFiles"),
                        totalFiles = ev.optInt("totalFiles").coerceAtLeast(existing?.totalFiles ?: 0),
                        doneBytes = ev.optLong("doneBytes"),
                        totalBytes = ev.optLong("totalBytes").coerceAtLeast(existing?.totalBytes ?: 0L),
                        speedBps = ev.optLong("speedBps"),
                        state = state,
                        error = err,
                    )
                }
                if (state == TransferState.COMPLETED) {
                    val dest = uploadDestDir.value
                    if (dest.isNotBlank() && dest == currentPath.value) {
                        refreshDir()
                    }
                }
            }

            "rateLimitState" -> {
                rateLimit.value = FsRateLimit.fromWire(ev.optStringOrNull("limit"))
            }
        }
    }

    private fun startManagedDownload(clip: Int, paths: List<String>?) {
        val h = handleProvider()
        val sid = sidProvider()
        if (h == 0L || sid < 0) return
        val deviceTitle = deviceNameProvider()
        scope.launch(Dispatchers.IO) {
            val offerRes = callJson(h, Commands.fsManagedOffer(sid, clip))
            val ok = offerRes.optJSONObject("ok")
            if (ok == null) {
                _notices.tryEmit(offerRes.optJSONObject("err")?.optString("kind") ?: "failed")
                return@launch
            }
            val key = ok.getLong("key")
            val items = ok.optJSONArray("items") ?: JSONArray()

            // 展开目录与单文件，准备流式写入目标
            data class PlannedFile(val remotePath: List<String>, val size: Long, val mtime: Long?)
            val planned = ArrayList<PlannedFile>()
            for (i in 0 until items.length()) {
                val item = SafBridgeEntry.parse(items.getJSONObject(i))
                when (item.kind) {
                    "file" -> planned += PlannedFile(item.path, item.size, item.mtime)
                    "dir" -> {
                        val listRes = runCatching {
                            JSONObject(Native.filesList(key, JSONArray(item.path).toString(), true))
                        }.getOrNull()
                        val sub = listRes?.optJSONArray("entries")
                        if (sub == null) {
                            _notices.tryEmit(listRes?.optStringOrNull("error") ?: "io")
                            continue
                        }
                        for (j in 0 until sub.length()) {
                            val child = SafBridgeEntry.parse(sub.getJSONObject(j))
                            if (child.kind == "file") {
                                planned += PlannedFile(item.path + child.path, child.size, child.mtime)
                            }
                        }
                    }
                }
            }

            if (planned.isEmpty()) {
                _notices.tryEmit("emptyDownload")
                return@launch
            }

            val jobId = nextDownloadJobId.getAndIncrement()
            val pendingDests = ArrayList<SafBridge.PendingDownloadDest>(planned.size)
            val targetsJson = JSONArray()
            var totalBytes = 0L

            for (pf in planned) {
                val created = SafBridge.createDownloadTarget(app, deviceTitle, pf.remotePath)
                if (created == null) {
                    for (prev in pendingDests) {
                        runCatching { prev.pfd.close() }
                        SafBridge.finalizeDownload(app, prev.dest, success = false)
                    }
                    _notices.tryEmit("io")
                    return@launch
                }
                pendingDests += created
                totalBytes += pf.size
            }

            val dests = pendingDests.map { it.dest }
            for (idx in planned.indices) {
                val pf = planned[idx]
                val fd = pendingDests[idx].pfd.detachFd()
                targetsJson.put(
                    JSONObject()
                        .put("remotePath", JSONArray(pf.remotePath))
                        .put("size", pf.size)
                        .apply { if (pf.mtime != null && pf.mtime >= 0) put("mtime", pf.mtime) }
                        .put("destFd", fd),
                )
            }

            downloadDests[jobId] = dests
            if (!paths.isNullOrEmpty()) {
                jobSpecs[jobId] = ResumeSpec.Download(paths)
            }
            upsertJob(jobId) { existing ->
                existing ?: TransferJob(
                    jobId = jobId,
                    direction = TransferDirection.DOWNLOAD,
                    fileName = planned.first().remotePath.lastOrNull() ?: "",
                    doneFiles = 0,
                    totalFiles = planned.size,
                    doneBytes = 0L,
                    totalBytes = totalBytes,
                    speedBps = 0L,
                    state = TransferState.ACTIVE,
                )
            }

            val dlRes = callJson(h, Commands.fsDownload(sid, clip, jobId, targetsJson))
            if (dlRes.has("err")) {
                downloadDests.remove(jobId)?.forEach { SafBridge.finalizeDownload(app, it, success = false) }
                val errKind = dlRes.optJSONObject("err")?.optString("kind") ?: "failed"
                upsertJob(jobId) { existing ->
                    existing?.copy(state = TransferState.FAILED, error = errKind)
                }
                _notices.tryEmit(errKind)
            }
        }
    }

    private fun handleDownloadProgress(ev: JSONObject) {
        val sid = sidProvider()
        if (sid < 0 || ev.optInt("sid", -1) != sid) return
        val jobId = ev.optLong("jobId")
        val state = TransferState.fromWire(ev.optStringOrNull("state"))
        val err = ev.optStringOrNull("error")
        var firstDest: SafBridge.DownloadDest? = null
        if (state.terminal) {
            jobSpecs.remove(jobId)
            val dests = downloadDests.remove(jobId)
            if (dests != null) {
                val success = state == TransferState.COMPLETED
                for (d in dests) {
                    SafBridge.finalizeDownload(app, d, success)
                }
                if (success && dests.size == 1) {
                    firstDest = dests.first()
                }
            }
        }
        upsertJob(jobId) { existing ->
            TransferJob(
                jobId = jobId,
                direction = TransferDirection.DOWNLOAD,
                fileName = ev.optString("fileName").ifBlank { existing?.fileName ?: "" },
                doneFiles = ev.optInt("doneFiles"),
                totalFiles = ev.optInt("totalFiles").coerceAtLeast(existing?.totalFiles ?: 0),
                doneBytes = ev.optLong("doneBytes"),
                totalBytes = ev.optLong("totalBytes").coerceAtLeast(existing?.totalBytes ?: 0L),
                speedBps = ev.optLong("speedBps"),
                state = state,
                error = err,
                openUri = firstDest?.uri ?: existing?.openUri,
                openMime = firstDest?.mimeType ?: existing?.openMime,
            )
        }
    }

    private fun upsertJob(jobId: Long, transform: (TransferJob?) -> TransferJob?) {
        synchronized(jobs) {
            val list = jobs.value.toMutableList()
            val idx = list.indexOfFirst { it.jobId == jobId }
            val current = if (idx >= 0) list[idx] else null
            val next = transform(current) ?: return
            if (idx >= 0) {
                list[idx] = next
            } else {
                list.add(0, next)
            }
            jobs.value = list
            recountActive()
        }
    }

    private fun defaultUploadRootPath(list: List<FsRoot>): String? =
        (list.firstOrNull { it.kind == "downloads" }
            ?: list.firstOrNull { it.kind == "desktop" }
            ?: list.firstOrNull { it.kind == "home" }
            ?: list.firstOrNull())?.path

    private fun recountActive() {
        activeJobCount.value = jobs.value.count { !it.state.terminal }
    }

    private data class SafBridgeEntry(
        val path: List<String>,
        val kind: String,
        val size: Long,
        val mtime: Long?,
    ) {
        companion object {
            fun parse(o: JSONObject): SafBridgeEntry {
                val p = o.optJSONArray("path") ?: JSONArray()
                return SafBridgeEntry(
                    path = (0 until p.length()).map { p.getString(it) },
                    kind = o.optString("kind"),
                    size = o.optLong("size"),
                    mtime = if (o.isNull("mtime")) null else o.optLong("mtime"),
                )
            }
        }
    }
}

/**
 * 独立无画面文件传输会话（类似 [TerminalSession]）：连接选项携带 `fileTransfer = true`，
 * 被控端不采集画面、不采声音、不触发防窥遮罩与自动静音。
 */
class FileSession(
    private val app: AirhandApp,
    val code: String,
    pairing: String? = null,
) {
    private val client = app.controller
    val server: String = client.address
    val deviceId: String = deviceKey(server, code)
    private val main = Handler(Looper.getMainLooper())
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    private val _phase = MutableStateFlow<RemoteSession.Phase>(RemoteSession.Phase.Connecting)
    val phase: StateFlow<RemoteSession.Phase> = _phase.asStateFlow()

    private val saved = app.devices.get(deviceId)
    val hostName = MutableStateFlow(saved?.title() ?: "")
    val hostOs = MutableStateFlow(saved?.hostOs ?: "")
    val platform = MutableStateFlow(OsKind.UNKNOWN)
    val safety = MutableStateFlow<String?>(null)
    val rttMs = MutableStateFlow<Float?>(null)

    private val _fsEvents = MutableSharedFlow<JSONObject>(extraBufferCapacity = 64)

    @Volatile
    private var resume: String? = saved?.resume

    @Volatile
    private var hostKey: String? = saved?.hostKey

    @Volatile
    private var pairing: String? = pairing

    @Volatile
    private var handle = 0L

    @Volatile
    private var sid = -1

    @Volatile
    private var closed = false
    private var connectedOnce = false
    private val wake = Object()
    private var woken = false

    val manager = FileManagerController(
        app = app,
        deviceCode = code,
        handleProvider = { handle },
        sidProvider = { sid },
        deviceNameProvider = { hostName.value.ifBlank { code } },
        fsEvents = _fsEvents.asSharedFlow(),
        downloadProgress = client.fsDownloadProgress,
        isEmbedded = false,
        defaultRateLimit = FsRateLimit.UNLIMITED,
        deviceId = deviceId,
    )

    fun start() {
        scope.launch { client.hostOnline.collect { if (it == code) signal() } }
        scope.launch {
            var was: ServerState? = null
            client.server.collect {
                if (it is ServerState.Connected && was !is ServerState.Connected) signal()
                was = it
            }
        }
        thread(name = "airhand-files") { run() }
    }

    private fun signal() = synchronized(wake) {
        woken = true
        wake.notifyAll()
    }

    private fun sleep(ms: Long) = synchronized(wake) {
        if (!woken && !closed) wake.wait(ms)
        woken = false
    }

    private fun ui(f: () -> Unit) {
        main.post { if (!closed) f() }
    }

    private fun run() {
        client.acquire()
        try {
            var attempts = 0
            while (!closed) {
                val serverProblem = waitServer(if (connectedOnce) Long.MAX_VALUE else FIRST_SERVER_WAIT_MS)
                if (closed) break
                if (serverProblem != null) {
                    _phase.value = RemoteSession.Phase.Failed(serverProblem)
                    break
                }
                val h = client.handle()
                val cmd = Commands.connect(code, resume, SETTINGS, hostKey, pairing, fileTransfer = true, pathMode = app.settings.value.pathMode)
                val r = runCatching { JSONObject(Native.ctlCall(h, cmd.toString())) }
                    .getOrElse { JSONObject().put("err", JSONObject().put("kind", "failed").put("detail", it.toString())) }
                if (closed) {
                    r.optJSONObject("ok")?.let { Native.ctlCall(h, Commands.disconnect(it.getInt("sid")).toString()) }
                    break
                }
                val ok = r.optJSONObject("ok")
                if (ok != null) {
                    attempts = 0
                    onConnected(h, ok)
                    val end = pump(h, ok.getInt("sid")) ?: break
                    sid = -1
                    rttMs.value = null
                    ui { manager.onSessionLost(willRetry = end.second) }
                    if (closed) break
                    if (!end.second) {
                        if (end.first.kind == "kicked" || end.first.kind == "codeChanged") {
                            resume = null
                        }
                        _phase.value = RemoteSession.Phase.Ended(end.first)
                        break
                    }
                    _phase.value = RemoteSession.Phase.Reconnecting(end.first)
                    sleep(RETRY_MS)
                    continue
                }
                val p = Problem.parse(r.optJSONObject("err"))
                attempts++
                when (p.kind) {
                    "hostOffline" -> {
                        _phase.value = RemoteSession.Phase.WaitingHost(p)
                        sleep(OFFLINE_RECHECK_MS)
                    }
                    "kicked" -> {
                        val retryPlain = resume != null && !connectedOnce
                        resume = null
                        if (retryPlain) continue
                        _phase.value = if (connectedOnce) RemoteSession.Phase.Ended(p) else RemoteSession.Phase.Failed(p)
                        break
                    }
                    "notConnected", "serverTimeout", "serverLost" -> {
                        if (!connectedOnce && attempts >= 3) {
                            _phase.value = RemoteSession.Phase.Failed(p)
                            break
                        }
                        if (connectedOnce) _phase.value = RemoteSession.Phase.Reconnecting(p)
                        sleep(RETRY_MS * 2)
                    }
                    else -> {
                        _phase.value = if (connectedOnce) RemoteSession.Phase.Ended(p) else RemoteSession.Phase.Failed(p)
                        break
                    }
                }
            }
        } catch (e: Exception) {
            Log.e(TAG, "file session thread failed", e)
            _phase.value = RemoteSession.Phase.Failed(Problem("failed", e.toString()))
        } finally {
            client.release()
            if (closed) _phase.value = RemoteSession.Phase.Closed
        }
    }

    private fun waitServer(limitMs: Long): Problem? {
        val start = SystemClock.elapsedRealtime()
        while (!closed) {
            when (val s = client.server.value) {
                ServerState.Connected -> if (client.handle() != 0L) return null
                is ServerState.Disconnected -> if (!connectedOnce && s.reason.kind in FATAL_SERVER) return s.reason
                ServerState.Connecting -> {}
            }
            if (!connectedOnce && SystemClock.elapsedRealtime() - start >= limitMs) {
                return (client.server.value as? ServerState.Disconnected)?.reason ?: Problem("serverTimeout")
            }
            sleep(200)
        }
        return null
    }

    private fun onConnected(h: Long, ok: JSONObject) {
        handle = h
        sid = ok.getInt("sid")
        connectedOnce = true
        pairing = null
        val name = ok.optString("hostName")
        val os = ok.optString("hostOs")
        val newResume = Resume.fromJson(ok.optJSONArray("resume"))
        val newKey = ok.optStringOrNull("hostKey")
        if (newResume != null) resume = newResume
        if (newKey != null) hostKey = newKey
        if (name.isNotBlank() && saved?.alias.isNullOrBlank()) hostName.value = name
        if (os.isNotBlank()) hostOs.value = os
        safety.value = ok.optStringOrNull("safety")
        app.devices.connected(server, code, name, os, resume ?: "", hostKey)
        _phase.value = RemoteSession.Phase.Live
        ui { manager.onSessionLive() }
    }

    private fun pump(h: Long, sid: Int): Pair<Problem, Boolean>? {
        var quickNulls = 0
        while (!closed) {
            if (client.handle() != h) return Problem("serverLost", "connection restarted") to true
            val t0 = SystemClock.elapsedRealtime()
            val b = Native.ctlPollSession(h, sid, 250)
            if (b == null) {
                if (SystemClock.elapsedRealtime() - t0 < 50 && ++quickNulls > 20) return Problem("sessionEnded") to true
                continue
            }
            quickNulls = 0
            if (b.isEmpty()) continue
            if (b[0] != '{'.code.toByte()) continue
            val e = runCatching { JSONObject(String(b, Charsets.UTF_8)) }.getOrNull() ?: continue
            when (e.optString("type")) {
                "closed" -> {
                    Native.ctlCall(h, Commands.disconnect(sid).toString())
                    return Problem.parse(e.optJSONObject("reason")) to e.optBoolean("retry", true)
                }
                "hello" -> {
                    val os = OsKind.fromWire(e.optString("platform"))
                    val hn = e.optString("hostname")
                    ui {
                        platform.value = os
                        if (hn.isNotBlank() && saved?.alias.isNullOrBlank()) hostName.value = hn
                    }
                }
                "stats" -> rttMs.value = if (e.isNull("rttMs")) null else e.optDouble("rttMs").toFloat()
                "fileManager" -> e.optJSONObject("event")?.let { _fsEvents.tryEmit(it) }
            }
        }
        return null
    }

    fun retryNow() = signal()

    fun close() {
        if (closed) return
        closed = true
        signal()
        val (h, s) = handle to sid
        manager.dispose()
        if (h != 0L && s >= 0) {
            thread(name = "airhand-files-close") {
                Native.ctlCall(h, Commands.disconnect(s).toString())
            }
        }
        scope.cancel()
        if (_phase.value !is RemoteSession.Phase.Failed) _phase.value = RemoteSession.Phase.Closed
    }

    companion object {
        private const val TAG = "airhand"
        private const val FIRST_SERVER_WAIT_MS = 12_000L
        private const val RETRY_MS = 800L
        private const val OFFLINE_RECHECK_MS = 60_000L
        private val SETTINGS = Quality(30, 4000, 1080, true, Codec.H264)
        private val FATAL_SERVER = setOf("incompatible", "certMismatch")
    }
}
