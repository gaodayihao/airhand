package app.airhand.android.ui.files

import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.automirrored.outlined.KeyboardArrowRight
import androidx.compose.material.icons.outlined.ArrowDownward
import androidx.compose.material.icons.outlined.ArrowUpward
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.CloudDownload
import androidx.compose.material.icons.outlined.CreateNewFolder
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material.icons.outlined.ExpandLess
import androidx.compose.material.icons.outlined.ExpandMore
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.Home
import androidx.compose.material.icons.outlined.LinkOff
import androidx.compose.material.icons.outlined.PhotoLibrary
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Storage
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CenterAlignedTopAppBar
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.airhand.android.R
import app.airhand.android.controller.FileManagerController
import app.airhand.android.controller.FsConflict
import app.airhand.android.controller.FsEntry
import app.airhand.android.controller.FsRateLimit
import app.airhand.android.controller.FsRoot
import app.airhand.android.controller.TransferDirection
import app.airhand.android.controller.TransferJob
import app.airhand.android.controller.TransferState
import app.airhand.android.core.SafBridge
import app.airhand.android.ui.EditTextDialog
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.Locale

private enum class RemoteBrowseMode { DOWNLOAD, PICK_UPLOAD_DIR }

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FileManagerScreen(
    controller: FileManagerController,
    deviceTitle: String,
    onClose: () -> Unit,
    onDisconnect: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()

    val roots by controller.roots.collectAsState()
    val currentPath by controller.currentPath.collectAsState()
    val parentPath by controller.parentPath.collectAsState()
    val remoteEntries by controller.entries.collectAsState()
    val nextCursor by controller.nextCursor.collectAsState()
    val loadingDir by controller.loadingDir.collectAsState()
    val loadingMore by controller.loadingMore.collectAsState()
    val remoteError by controller.remoteError.collectAsState()
    val uploadDestDir by controller.uploadDestDir.collectAsState()
    val rateLimit by controller.rateLimit.collectAsState()
    val conflict by controller.conflict.collectAsState()
    val jobs by controller.jobs.collectAsState()

    var browseMode by remember { mutableStateOf<RemoteBrowseMode?>(null) }
    var inRootsList by remember { mutableStateOf(true) }
    var selectedRemote by remember { mutableStateOf(setOf<String>()) }
    var sort by remember { mutableStateOf(FileSort()) }
    var settingsOpen by remember { mutableStateOf(false) }
    var newFolderDialog by remember { mutableStateOf(false) }

    var activeExpanded by remember { mutableStateOf(true) }
    var receivedExpanded by remember { mutableStateOf(true) }
    var sentExpanded by remember { mutableStateOf(true) }

    LaunchedEffect(controller) {
        if (roots.isEmpty()) controller.onSessionLive()
    }
    LaunchedEffect(currentPath) {
        selectedRemote = emptySet()
    }
    LaunchedEffect(controller) {
        controller.notices.collect { msg ->
            Toast.makeText(ctx, msg, Toast.LENGTH_SHORT).show()
        }
    }

    val mediaPickerLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.PickMultipleVisualMedia(),
    ) { uris ->
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        scope.launch {
            val entries = withContext(Dispatchers.IO) { SafBridge.collectDocuments(ctx, uris) }
            if (entries.isNotEmpty()) {
                controller.uploadEntries(entries)
                Toast.makeText(ctx, ctx.getString(R.string.files_upload_started, entries.size), Toast.LENGTH_SHORT).show()
            }
        }
    }

    val openDocsLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenMultipleDocuments(),
    ) { uris ->
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        scope.launch {
            val entries = withContext(Dispatchers.IO) { SafBridge.collectDocuments(ctx, uris) }
            if (entries.isNotEmpty()) {
                controller.uploadEntries(entries)
                Toast.makeText(ctx, ctx.getString(R.string.files_upload_started, entries.size), Toast.LENGTH_SHORT).show()
            }
        }
    }

    val openTreeLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocumentTree(),
    ) { treeUri ->
        if (treeUri == null) return@rememberLauncherForActivityResult
        scope.launch {
            val entries = withContext(Dispatchers.IO) { SafBridge.collectDocumentTree(ctx, treeUri) }
            if (entries.isNotEmpty()) {
                controller.uploadEntries(entries)
                Toast.makeText(ctx, ctx.getString(R.string.files_upload_started, entries.size), Toast.LENGTH_SHORT).show()
            }
        }
    }

    fun openRemoteBrowser(mode: RemoteBrowseMode) {
        selectedRemote = emptySet()
        inRootsList = true
        browseMode = mode
        if (roots.isEmpty()) controller.refreshRoots()
    }

    fun handleBrowseBack() {
        if (inRootsList) {
            browseMode = null
        } else if (!parentPath.isNullOrBlank()) {
            controller.goUp()
        } else {
            inRootsList = true
        }
    }

    val currentMode = browseMode
    BackHandler(enabled = currentMode != null) {
        handleBrowseBack()
    }

    if (currentMode == null) {
        val activeJobs = jobs.filter { !it.state.terminal }
        val receivedJobs = jobs.filter { it.state.terminal && it.direction == TransferDirection.DOWNLOAD }
        val sentJobs = jobs.filter { it.state.terminal && it.direction == TransferDirection.UPLOAD }

        Scaffold(
            modifier = modifier,
            topBar = {
                CenterAlignedTopAppBar(
                    navigationIcon = {
                        IconButton(onClick = onClose) {
                            Icon(Icons.Outlined.Close, stringResource(R.string.close))
                        }
                    },
                    title = {
                        Column(horizontalAlignment = Alignment.CenterHorizontally) {
                            Text(deviceTitle, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(
                                stringResource(if (controller.isEmbedded) R.string.files_mode_embedded else R.string.files_mode_headless),
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    },
                    actions = {
                        IconButton(onClick = { settingsOpen = true }) {
                            Icon(Icons.Outlined.Tune, stringResource(R.string.files_settings_title))
                        }
                    },
                    colors = TopAppBarDefaults.centerAlignedTopAppBarColors(
                        containerColor = MaterialTheme.colorScheme.surface,
                    ),
                )
            },
        ) { padding ->
            Column(Modifier.fillMaxSize().padding(padding)) {
                // 顶部 4 个圆形快捷入口（对齐 UU 布局：照片&视频 / 文件 / 文件夹 / 从电脑下载）
                Surface(color = MaterialTheme.colorScheme.surfaceContainerLow) {
                    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                        Row(
                            Modifier
                                .widthIn(max = 760.dp)
                                .fillMaxWidth()
                                .padding(horizontal = 12.dp, vertical = 18.dp),
                            horizontalArrangement = Arrangement.SpaceEvenly,
                        ) {
                            HubActionButton(
                                icon = Icons.Outlined.PhotoLibrary,
                                label = stringResource(R.string.files_send_media),
                                iconTint = Color(0xFF1E88E5),
                                badgeBg = Color(0xFFE3F2FD),
                                modifier = Modifier.weight(1f),
                                onClick = {
                                    mediaPickerLauncher.launch(
                                        PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageAndVideo),
                                    )
                                },
                            )
                            HubActionButton(
                                icon = Icons.Outlined.Description,
                                label = stringResource(R.string.files_send_files),
                                iconTint = Color(0xFFF59E0B),
                                badgeBg = Color(0xFFFEF3C7),
                                modifier = Modifier.weight(1f),
                                onClick = { openDocsLauncher.launch(arrayOf("*/*")) },
                            )
                            HubActionButton(
                                icon = Icons.Outlined.FolderOpen,
                                label = stringResource(R.string.files_send_folder),
                                iconTint = Color(0xFFEA580C),
                                badgeBg = Color(0xFFFFEDD5),
                                modifier = Modifier.weight(1f),
                                onClick = { openTreeLauncher.launch(null) },
                            )
                            HubActionButton(
                                icon = Icons.Outlined.CloudDownload,
                                label = stringResource(R.string.files_download_from_pc),
                                iconTint = Color(0xFF4F46E5),
                                badgeBg = Color(0xFFE0E7FF),
                                modifier = Modifier.weight(1f),
                                onClick = { openRemoteBrowser(RemoteBrowseMode.DOWNLOAD) },
                            )
                        }
                    }
                }
                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f))

                // 中部传输记录区（传输中 / 已接收 / 已发送）
                Box(
                    Modifier.weight(1f).fillMaxWidth(),
                    contentAlignment = Alignment.TopCenter,
                ) {
                    LazyColumn(
                        Modifier.widthIn(max = 760.dp).fillMaxSize(),
                        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 12.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        if (receivedJobs.isNotEmpty() || sentJobs.isNotEmpty()) {
                            item {
                                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                                    TextButton(
                                        onClick = { controller.clearCompletedJobs() },
                                        contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                                    ) {
                                        Text(stringResource(R.string.files_clear_done))
                                    }
                                }
                            }
                        }

                        item {
                            SectionHeader(
                                title = stringResource(R.string.files_section_active, activeJobs.size),
                                expanded = activeExpanded,
                                onToggle = { activeExpanded = !activeExpanded },
                            )
                        }
                        if (activeExpanded) {
                            items(activeJobs, key = { it.jobId }) { job ->
                                TransferJobCard(
                                    job = job,
                                    onCancel = { controller.cancelJob(job.jobId) },
                                    onOpen = {},
                                )
                            }
                        }

                        item {
                            SectionHeader(
                                title = stringResource(R.string.files_section_received, receivedJobs.size),
                                expanded = receivedExpanded,
                                onToggle = { receivedExpanded = !receivedExpanded },
                            )
                        }
                        if (receivedExpanded) {
                            items(receivedJobs, key = { it.jobId }) { job ->
                                TransferJobCard(
                                    job = job,
                                    onCancel = {},
                                    onOpen = { job.openUri?.let { SafBridge.openDownloadedFile(ctx, it, job.openMime) } },
                                )
                            }
                        }

                        item {
                            SectionHeader(
                                title = stringResource(R.string.files_section_sent, sentJobs.size),
                                expanded = sentExpanded,
                                onToggle = { sentExpanded = !sentExpanded },
                            )
                        }
                        if (sentExpanded) {
                            items(sentJobs, key = { it.jobId }) { job ->
                                TransferJobCard(
                                    job = job,
                                    onCancel = {},
                                    onOpen = {},
                                )
                            }
                        }
                    }
                }

                // 底部 PC 端接收路径提示 + 随时更改接收位置按钮
                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f))
                Surface(color = MaterialTheme.colorScheme.surface) {
                    Column(
                        Modifier
                            .fillMaxWidth()
                            .navigationBarsPadding()
                            .padding(horizontal = 20.dp, vertical = 14.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Text(
                            stringResource(R.string.files_receive_dir_label),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Spacer(Modifier.height(2.dp))
                        Text(
                            uploadDestDir.ifBlank { stringResource(R.string.files_receive_dir_loading) },
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurface,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                            textAlign = TextAlign.Center,
                        )
                        Spacer(Modifier.height(8.dp))
                        OutlinedButton(
                            onClick = { openRemoteBrowser(RemoteBrowseMode.PICK_UPLOAD_DIR) },
                            contentPadding = PaddingValues(horizontal = 18.dp, vertical = 6.dp),
                        ) {
                            Text(stringResource(R.string.files_change_receive_dir))
                        }
                    }
                }
            }
        }
    } else {
        // 远端 PC 目录浏览器（参考 UU 图5 快捷路径 & 图6 目录浏览）
        RemoteBrowserView(
            mode = currentMode,
            inRootsList = inRootsList,
            roots = roots,
            currentPath = currentPath,
            parentPath = parentPath,
            entries = remoteEntries,
            nextCursor = nextCursor,
            loading = loadingDir,
            loadingMore = loadingMore,
            error = remoteError,
            selected = selectedRemote,
            sort = sort,
            onToggleSort = { field -> sort = nextFileSort(sort, field) },
            onBack = ::handleBrowseBack,
            onExitToHub = { browseMode = null },
            onRefreshRoots = { controller.refreshRoots() },
            onOpenRoot = { root ->
                inRootsList = false
                controller.openDir(root.path)
            },
            onOpenDir = { entry ->
                controller.openDir(joinRemotePath(currentPath, entry.name))
            },
            onToggleSelect = { name ->
                selectedRemote = if (name in selectedRemote) selectedRemote - name else selectedRemote + name
            },
            onToggleSelectAll = {
                selectedRemote = if (selectedRemote.size == remoteEntries.size && remoteEntries.isNotEmpty()) {
                    emptySet()
                } else {
                    remoteEntries.map { it.name }.toSet()
                }
            },
            onLoadMore = { controller.loadMore() },
            onNewFolder = { newFolderDialog = true },
            onConfirmDownload = {
                val paths = selectedRemote.map { joinRemotePath(currentPath, it) }
                if (paths.isNotEmpty()) {
                    controller.downloadPaths(paths)
                    Toast.makeText(ctx, ctx.getString(R.string.files_download_started, paths.size), Toast.LENGTH_SHORT).show()
                }
                selectedRemote = emptySet()
                browseMode = null
            },
            onConfirmPickDir = {
                if (currentPath.isNotBlank()) {
                    controller.setUploadDestDir(currentPath)
                    Toast.makeText(ctx, ctx.getString(R.string.files_receive_dir_updated), Toast.LENGTH_SHORT).show()
                    browseMode = null
                }
            },
            modifier = modifier,
        )
    }

    if (settingsOpen) {
        ModalBottomSheet(
            onDismissRequest = { settingsOpen = false },
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        ) {
            Column(
                Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .padding(horizontal = 20.dp, vertical = 8.dp),
            ) {
                Text(stringResource(R.string.files_settings_title), style = MaterialTheme.typography.titleMedium)
                Spacer(Modifier.height(14.dp))
                Text(stringResource(R.string.files_rate_limit), style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Spacer(Modifier.height(6.dp))
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    FsRateLimit.entries.take(3).forEach { limit ->
                        FilterChip(
                            selected = rateLimit == limit,
                            onClick = { controller.setRateLimit(limit) },
                            label = { Text(rateLimitLabel(limit), maxLines = 1) },
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    FsRateLimit.entries.drop(3).forEach { limit ->
                        FilterChip(
                            selected = rateLimit == limit,
                            onClick = { controller.setRateLimit(limit) },
                            label = { Text(rateLimitLabel(limit), maxLines = 1) },
                            modifier = Modifier.weight(1f),
                        )
                    }
                }

                Spacer(Modifier.height(14.dp))
                Text(stringResource(R.string.files_conflict), style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Spacer(Modifier.height(6.dp))
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    FsConflict.entries.forEach { policy ->
                        FilterChip(
                            selected = conflict == policy,
                            onClick = { controller.setConflict(policy) },
                            label = { Text(conflictLabel(policy), maxLines = 1) },
                            modifier = Modifier.weight(1f),
                        )
                    }
                }

                if (onDisconnect != null) {
                    Spacer(Modifier.height(16.dp))
                    HorizontalDivider()
                    Spacer(Modifier.height(12.dp))
                    OutlinedButton(
                        onClick = {
                            settingsOpen = false
                            onDisconnect()
                        },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Icon(Icons.Outlined.LinkOff, null, tint = MaterialTheme.colorScheme.error, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(8.dp))
                        Text(stringResource(R.string.files_disconnect), color = MaterialTheme.colorScheme.error)
                    }
                }
                Spacer(Modifier.height(12.dp))
            }
        }
    }

    if (newFolderDialog) {
        EditTextDialog(
            title = stringResource(R.string.files_new_folder),
            initial = "",
            placeholder = stringResource(R.string.files_new_folder_hint),
            onDismiss = { newFolderDialog = false },
            onSave = { name ->
                newFolderDialog = false
                if (currentPath.isNotBlank()) controller.mkdir(currentPath, name)
            },
        )
    }
}

@Composable
private fun HubActionButton(
    icon: ImageVector,
    label: String,
    iconTint: Color,
    badgeBg: Color,
    modifier: Modifier,
    onClick: () -> Unit,
) {
    Column(
        modifier
            .clip(RoundedCornerShape(14.dp))
            .clickable(onClick = onClick)
            .padding(vertical = 6.dp, horizontal = 4.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(
            Modifier
                .size(56.dp)
                .clip(CircleShape)
                .background(badgeBg),
            contentAlignment = Alignment.Center,
        ) {
            Icon(icon, null, tint = iconTint, modifier = Modifier.size(28.dp))
        }
        Spacer(Modifier.height(8.dp))
        Text(
            label,
            style = MaterialTheme.typography.bodySmall,
            textAlign = TextAlign.Center,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun SectionHeader(
    title: String,
    expanded: Boolean,
    onToggle: () -> Unit,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(8.dp))
            .clickable(onClick = onToggle)
            .padding(vertical = 8.dp, horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            title,
            style = MaterialTheme.typography.titleSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.weight(1f),
        )
        Icon(
            if (expanded) Icons.Outlined.ExpandLess else Icons.Outlined.ExpandMore,
            null,
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.size(18.dp),
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun RemoteBrowserView(
    mode: RemoteBrowseMode,
    inRootsList: Boolean,
    roots: List<FsRoot>,
    currentPath: String,
    parentPath: String?,
    entries: List<FsEntry>,
    nextCursor: String?,
    loading: Boolean,
    loadingMore: Boolean,
    error: String?,
    selected: Set<String>,
    sort: FileSort,
    onToggleSort: (FileSortField) -> Unit,
    onBack: () -> Unit,
    onExitToHub: () -> Unit,
    onRefreshRoots: () -> Unit,
    onOpenRoot: (FsRoot) -> Unit,
    onOpenDir: (FsEntry) -> Unit,
    onToggleSelect: (String) -> Unit,
    onToggleSelectAll: () -> Unit,
    onLoadMore: () -> Unit,
    onNewFolder: () -> Unit,
    onConfirmDownload: () -> Unit,
    onConfirmPickDir: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val sortedEntries = remember(entries, sort) { sortFsEntries(entries, sort) }
    val listState = rememberLazyListState()
    val nearEnd by remember(sortedEntries, nextCursor) {
        derivedStateOf {
            if (nextCursor == null || sortedEntries.isEmpty()) return@derivedStateOf false
            val last = listState.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0
            last >= sortedEntries.size - 16
        }
    }
    LaunchedEffect(nearEnd) {
        if (nearEnd && !inRootsList) onLoadMore()
    }

    Scaffold(
        modifier = modifier,
        topBar = {
            CenterAlignedTopAppBar(
                navigationIcon = {
                    if (inRootsList) {
                        IconButton(onClick = onExitToHub) {
                            Icon(Icons.Outlined.Close, stringResource(R.string.close))
                        }
                    } else {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            IconButton(onClick = onBack) {
                                Icon(Icons.AutoMirrored.Outlined.ArrowBack, stringResource(R.string.back))
                            }
                            IconButton(onClick = onExitToHub) {
                                Icon(Icons.Outlined.Close, stringResource(R.string.close))
                            }
                        }
                    }
                },
                title = {
                    Text(
                        if (inRootsList) {
                            stringResource(
                                if (mode == RemoteBrowseMode.DOWNLOAD) R.string.files_browse_download_title
                                else R.string.files_browse_pick_dir_title,
                            )
                        } else {
                            folderTitle(currentPath)
                        },
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
                actions = {
                    if (inRootsList) {
                        IconButton(onClick = onRefreshRoots) {
                            Icon(Icons.Outlined.Refresh, stringResource(R.string.files_refresh))
                        }
                    } else {
                        IconButton(onClick = onNewFolder, enabled = currentPath.isNotBlank()) {
                            Icon(Icons.Outlined.CreateNewFolder, stringResource(R.string.files_new_folder))
                        }
                        if (mode == RemoteBrowseMode.DOWNLOAD && entries.isNotEmpty()) {
                            val allSelected = selected.size == entries.size
                            TextButton(onClick = onToggleSelectAll) {
                                Text(
                                    stringResource(if (allSelected) R.string.files_deselect_all else R.string.files_select_all),
                                )
                            }
                        }
                    }
                },
            )
        },
        bottomBar = {
            if (!inRootsList) {
                if (mode == RemoteBrowseMode.DOWNLOAD) {
                    AnimatedVisibility(selected.isNotEmpty()) {
                        Surface(tonalElevation = 3.dp) {
                            Box(
                                Modifier
                                    .fillMaxWidth()
                                    .navigationBarsPadding()
                                    .padding(horizontal = 16.dp, vertical = 12.dp),
                                contentAlignment = Alignment.Center,
                            ) {
                                Button(
                                    onClick = onConfirmDownload,
                                    modifier = Modifier.widthIn(max = 480.dp).fillMaxWidth(),
                                ) {
                                    Text(stringResource(R.string.files_download_selected, selected.size))
                                }
                            }
                        }
                    }
                } else {
                    Surface(tonalElevation = 3.dp) {
                        Column(
                            Modifier
                                .fillMaxWidth()
                                .navigationBarsPadding()
                                .padding(horizontal = 16.dp, vertical = 12.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                        ) {
                            Text(
                                stringResource(R.string.files_current_folder, currentPath),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Spacer(Modifier.height(8.dp))
                            Button(
                                onClick = onConfirmPickDir,
                                enabled = currentPath.isNotBlank(),
                                modifier = Modifier.widthIn(max = 480.dp).fillMaxWidth(),
                            ) {
                                Text(stringResource(R.string.files_set_receive_dir))
                            }
                        }
                    }
                }
            }
        },
    ) { padding ->
        Box(
            Modifier.fillMaxSize().padding(padding),
            contentAlignment = Alignment.TopCenter,
        ) {
            if (inRootsList) {
                if (roots.isEmpty()) {
                    CircularProgressIndicator(Modifier.align(Alignment.Center))
                } else {
                    LazyColumn(
                        Modifier.widthIn(max = 760.dp).fillMaxSize(),
                        contentPadding = PaddingValues(vertical = 8.dp),
                    ) {
                        item {
                            Text(
                                stringResource(R.string.files_quick_paths),
                                style = MaterialTheme.typography.labelLarge,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.padding(horizontal = 20.dp, vertical = 8.dp),
                            )
                        }
                        items(roots, key = { it.id + ":" + it.path }) { root ->
                            Row(
                                Modifier
                                    .fillMaxWidth()
                                    .clickable { onOpenRoot(root) }
                                    .padding(horizontal = 20.dp, vertical = 14.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Icon(
                                    when (root.kind) {
                                        "drive", "volume" -> Icons.Outlined.Storage
                                        "home" -> Icons.Outlined.Home
                                        else -> Icons.Outlined.Folder
                                    },
                                    null,
                                    tint = if (root.kind == "drive" || root.kind == "volume") {
                                        MaterialTheme.colorScheme.onSurfaceVariant
                                    } else {
                                        Color(0xFFF59E0B)
                                    },
                                    modifier = Modifier.size(26.dp),
                                )
                                Spacer(Modifier.width(16.dp))
                                Text(
                                    rootLabel(root),
                                    style = MaterialTheme.typography.bodyLarge,
                                    modifier = Modifier.weight(1f),
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Icon(
                                    Icons.AutoMirrored.Outlined.KeyboardArrowRight,
                                    null,
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                            HorizontalDivider(
                                Modifier.padding(start = 62.dp, end = 20.dp),
                                color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.4f),
                            )
                        }
                    }
                }
            } else {
                when {
                    loading && entries.isEmpty() -> CircularProgressIndicator(Modifier.align(Alignment.Center))
                    error != null && entries.isEmpty() -> Text(
                        error,
                        color = MaterialTheme.colorScheme.error,
                        style = MaterialTheme.typography.bodyMedium,
                        modifier = Modifier.align(Alignment.Center).padding(24.dp),
                    )
                    entries.isEmpty() -> Text(
                        stringResource(R.string.files_remote_empty),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.align(Alignment.Center),
                    )
                    else -> Column(
                        Modifier.widthIn(max = 760.dp).fillMaxSize(),
                    ) {
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 16.dp, vertical = 6.dp),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            SortChip(
                                label = stringResource(R.string.files_sort_name),
                                selected = sort.field == FileSortField.NAME,
                                dir = sort.dir,
                                onClick = { onToggleSort(FileSortField.NAME) },
                            )
                            SortChip(
                                label = stringResource(R.string.files_sort_time),
                                selected = sort.field == FileSortField.MTIME,
                                dir = sort.dir,
                                onClick = { onToggleSort(FileSortField.MTIME) },
                            )
                        }
                        HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.35f))
                        LazyColumn(
                            state = listState,
                            modifier = Modifier.weight(1f).fillMaxWidth(),
                        ) {
                            items(sortedEntries, key = { it.name }) { entry ->
                                val checked = entry.name in selected
                                val iconSpec = fileIconSpec(entry)
                                Row(
                                    Modifier
                                        .fillMaxWidth()
                                        .clickable {
                                            if (entry.isDir) {
                                                onOpenDir(entry)
                                            } else if (mode == RemoteBrowseMode.DOWNLOAD) {
                                                onToggleSelect(entry.name)
                                            }
                                        }
                                        .padding(start = 20.dp, end = 12.dp, top = 12.dp, bottom = 12.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Icon(
                                        iconSpec.icon,
                                        null,
                                        tint = iconSpec.tint,
                                        modifier = Modifier.size(28.dp),
                                    )
                                    Spacer(Modifier.width(14.dp))
                                    Column(Modifier.weight(1f)) {
                                        Text(
                                            entry.name,
                                            style = MaterialTheme.typography.bodyLarge,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        val sub = buildRemoteSubtitle(entry)
                                        if (sub.isNotEmpty()) {
                                            Text(
                                                sub,
                                                style = MaterialTheme.typography.bodySmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                    }
                                    if (mode == RemoteBrowseMode.DOWNLOAD) {
                                        Checkbox(
                                            checked = checked,
                                            onCheckedChange = { onToggleSelect(entry.name) },
                                        )
                                    } else if (entry.isDir) {
                                        Icon(
                                            Icons.AutoMirrored.Outlined.KeyboardArrowRight,
                                            null,
                                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                        )
                                    }
                                }
                                HorizontalDivider(
                                    Modifier.padding(start = 62.dp, end = 20.dp),
                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.35f),
                                )
                            }
                            if (nextCursor != null) {
                                item {
                                    Box(Modifier.fillMaxWidth().padding(14.dp), contentAlignment = Alignment.Center) {
                                        if (loadingMore) {
                                            CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                                        } else {
                                            TextButton(onClick = onLoadMore) {
                                                Text(stringResource(R.string.files_load_more))
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SortChip(
    label: String,
    selected: Boolean,
    dir: FileSortDir,
    onClick: () -> Unit,
) {
    FilterChip(
        selected = selected,
        onClick = onClick,
        label = { Text(label, maxLines = 1) },
        trailingIcon = if (selected) {
            {
                Icon(
                    if (dir == FileSortDir.ASC) Icons.Outlined.ArrowUpward else Icons.Outlined.ArrowDownward,
                    null,
                    modifier = Modifier.size(16.dp),
                )
            }
        } else null,
    )
}

@Composable
private fun TransferJobCard(
    job: TransferJob,
    onCancel: () -> Unit,
    onOpen: () -> Unit,
) {
    val canOpen = job.direction == TransferDirection.DOWNLOAD &&
        job.state == TransferState.COMPLETED &&
        job.openUri != null
    Card(
        onClick = { if (canOpen) onOpen() },
        enabled = canOpen,
        shape = RoundedCornerShape(14.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
    ) {
        Column(Modifier.fillMaxWidth().padding(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(
                    when {
                        job.state == TransferState.COMPLETED -> Icons.Outlined.CheckCircle
                        job.state == TransferState.FAILED || job.state == TransferState.CANCELLED -> Icons.Outlined.ErrorOutline
                        job.direction == TransferDirection.UPLOAD -> Icons.Outlined.ArrowUpward
                        else -> Icons.Outlined.ArrowDownward
                    },
                    null,
                    tint = when (job.state) {
                        TransferState.COMPLETED -> MaterialTheme.colorScheme.primary
                        TransferState.FAILED -> MaterialTheme.colorScheme.error
                        else -> MaterialTheme.colorScheme.onSurfaceVariant
                    },
                    modifier = Modifier.size(20.dp),
                )
                Spacer(Modifier.width(10.dp))
                Column(Modifier.weight(1f)) {
                    Text(
                        job.fileName.ifBlank {
                            stringResource(
                                if (job.direction == TransferDirection.UPLOAD) R.string.files_dir_upload else R.string.files_dir_download,
                            )
                        },
                        fontWeight = FontWeight.Medium,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    val statusText = when (job.state) {
                        TransferState.ACTIVE -> {
                            val dir = stringResource(
                                if (job.direction == TransferDirection.UPLOAD) R.string.files_dir_upload else R.string.files_dir_download,
                            )
                            val count = if (job.totalFiles > 1) " (${job.doneFiles}/${job.totalFiles})" else ""
                            "$dir$count · ${formatBytes(job.doneBytes)} / ${formatBytes(job.totalBytes)} · ${formatSpeed(job.speedBps)}"
                        }
                        TransferState.COMPLETED -> if (canOpen) {
                            "${formatBytes(job.totalBytes)} · ${stringResource(R.string.files_state_completed)}"
                        } else {
                            "${formatBytes(job.totalBytes)} · ${stringResource(R.string.files_state_completed_batch, job.totalFiles.coerceAtLeast(1))}"
                        }
                        TransferState.CANCELLED -> stringResource(R.string.files_state_cancelled)
                        TransferState.FAILED -> stringResource(R.string.files_state_failed, job.error ?: "io")
                    }
                    Text(
                        statusText,
                        style = MaterialTheme.typography.bodySmall,
                        color = if (job.state == TransferState.FAILED) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                if (!job.state.terminal) {
                    IconButton(onClick = onCancel) {
                        Icon(Icons.Outlined.Close, stringResource(R.string.cancel))
                    }
                }
            }
            if (job.state == TransferState.ACTIVE && job.totalBytes > 0) {
                Spacer(Modifier.height(6.dp))
                val progress = (job.doneBytes.toFloat() / job.totalBytes.toFloat()).coerceIn(0f, 1f)
                LinearProgressIndicator(
                    progress = { progress },
                    modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(4.dp)),
                )
            }
        }
    }
}

@Composable
private fun rootLabel(r: FsRoot): String = when (r.kind) {
    "desktop" -> stringResource(R.string.files_root_desktop)
    "documents" -> stringResource(R.string.files_root_documents)
    "downloads" -> stringResource(R.string.files_root_downloads)
    "home" -> stringResource(R.string.files_root_home)
    else -> r.name.ifBlank { r.path }
}

@Composable
private fun rateLimitLabel(limit: FsRateLimit): String = when (limit) {
    FsRateLimit.AUTO -> stringResource(R.string.files_rate_auto)
    FsRateLimit.LIMIT_2M -> stringResource(R.string.files_rate_2m)
    FsRateLimit.LIMIT_5M -> stringResource(R.string.files_rate_5m)
    FsRateLimit.LIMIT_10M -> stringResource(R.string.files_rate_10m)
    FsRateLimit.UNLIMITED -> stringResource(R.string.files_rate_unlimited)
}

@Composable
private fun conflictLabel(c: FsConflict): String = when (c) {
    FsConflict.RENAME -> stringResource(R.string.files_conflict_rename)
    FsConflict.OVERWRITE -> stringResource(R.string.files_conflict_overwrite)
    FsConflict.SKIP -> stringResource(R.string.files_conflict_skip)
}

private fun folderTitle(path: String): String {
    val trimmed = path.trimEnd('\\', '/')
    if (trimmed.isEmpty()) return path
    val last = trimmed.substringAfterLast('\\').substringAfterLast('/')
    return last.ifEmpty { path }
}

private fun buildRemoteSubtitle(entry: FsEntry): String {
    val date = formatRemoteMtime(entry.mtime)
    return if (entry.isDir) {
        date ?: ""
    } else {
        listOfNotNull(date, formatBytes(entry.size)).joinToString(" · ")
    }
}

internal fun joinRemotePath(dir: String, name: String): String {
    if (dir.isEmpty()) return name
    return if (dir.endsWith("\\") || dir.endsWith("/")) {
        "$dir$name"
    } else if (dir.contains('\\')) {
        "$dir\\$name"
    } else {
        "$dir/$name"
    }
}

internal fun formatBytes(bytes: Long): String {
    if (bytes < 1024L) return "$bytes B"
    val kb = bytes / 1024.0
    if (kb < 1024.0) return String.format(Locale.US, "%.1f KB", kb)
    val mb = kb / 1024.0
    if (mb < 1024.0) return String.format(Locale.US, "%.1f MB", mb)
    val gb = mb / 1024.0
    return String.format(Locale.US, "%.2f GB", gb)
}

internal fun formatSpeed(bps: Long): String = "${formatBytes(bps)}/s"
