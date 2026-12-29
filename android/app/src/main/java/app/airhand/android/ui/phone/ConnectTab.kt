package app.airhand.android.ui.phone

import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.ArrowDropDown
import androidx.compose.material.icons.outlined.Check
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.ContentPaste
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.DevicesOther
import androidx.compose.material.icons.outlined.Dns
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.ExpandLess
import androidx.compose.material.icons.outlined.ExpandMore
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.Monitor
import androidx.compose.material.icons.outlined.MoreVert
import androidx.compose.material.icons.outlined.PowerSettingsNew
import androidx.compose.material.icons.outlined.RestartAlt
import androidx.compose.material.icons.outlined.Terminal
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import app.airhand.android.AirhandApp
import app.airhand.android.R
import app.airhand.android.controller.DeviceAction
import app.airhand.android.controller.RemoteSession
import app.airhand.android.controller.RemoteSession.Mode
import app.airhand.android.controller.TerminalSession
import app.airhand.android.core.Code
import app.airhand.android.core.ExtensionPosition
import app.airhand.android.core.ExtensionResolution
import app.airhand.android.core.OsKind
import app.airhand.android.core.Problem
import app.airhand.android.core.ServerState
import app.airhand.android.data.DeviceThumbnails
import app.airhand.android.data.Lan
import app.airhand.android.data.SavedDevice
import app.airhand.android.data.Settings
import app.airhand.android.data.relay
import app.airhand.android.data.selectRelay
import app.airhand.android.data.selectedRelay
import app.airhand.android.data.servers
import app.airhand.android.ui.CodeInput
import app.airhand.android.ui.ConfirmDialog
import app.airhand.android.ui.EditTextDialog
import app.airhand.android.ui.Logo
import app.airhand.android.ui.Messages
import app.airhand.android.ui.OsAvatar
import app.airhand.android.ui.SectionTitle
import app.airhand.android.ui.ServerPill
import app.airhand.android.ui.files.FileManagerActivity
import app.airhand.android.ui.osIcon
import app.airhand.android.ui.screenResolution
import app.airhand.android.ui.session.SessionActivity
import app.airhand.android.ui.terminal.TerminalActivity
import app.airhand.android.ui.theme.Brand
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private fun parseTarget(address: String, input: String): String? =
    if (address == Lan.SERVER) Lan.input(input) else Code.parse(input)

private fun formatTarget(server: String, target: String): String =
    if (server == Lan.SERVER) target else Code.format(target)

private data class PairingPrompt(
    val code: String,
    val problem: Problem,
    val mode: Mode?,
    val extension: ExtensionResolution? = null,
    val files: Boolean = false,
)

private val DeviceAction.label get() = when (this) {
    DeviceAction.LOCK_SCREEN -> R.string.action_lock_screen
    DeviceAction.RESTART -> R.string.action_restart
    DeviceAction.SHUTDOWN -> R.string.action_shutdown
    DeviceAction.POWER_MENU -> R.string.action_power_menu
}

private val DeviceAction.destructive get() = this == DeviceAction.RESTART || this == DeviceAction.SHUTDOWN
private val OsKind.canOpenTerminal get() = this != OsKind.ANDROID && this != OsKind.IOS

private class ConnectBridge(
    val busyCode: String?,
    val waitingCode: String?,
    val termBusyCode: String?,
    val waitingTerminals: Map<String, TerminalSession>,
    val filesBusyCode: String?,
    val filesWaitingCode: String?,
    val error: String?,
    val errorCode: String?,
    val clearError: () -> Unit,
    val connect: (String, Mode, ExtensionResolution?) -> Unit,
    val openTerminal: (String) -> Unit,
    val openFiles: (String, Boolean) -> Unit,
    val showTerminal: (TerminalSession) -> Unit,
    val requestSizeError: () -> Unit,
) {
    fun go(c: String, mode: Mode?, extension: ExtensionResolution? = null) {
        if (mode == null) openTerminal(c) else connect(c, mode, extension)
    }
}
@Composable
private fun rememberConnectBridge(
    onConnectedCode: (String) -> Unit = {},
    onOpenSettings: () -> Unit,
    serverDetails: Boolean,
    onDismissServerDetails: () -> Unit,
): ConnectBridge {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val focus = LocalFocusManager.current
    val settings by app.settings.flow.collectAsState()
    val client = app.controller
    val address = client.address
    val server by client.server.collectAsState()
    var error by remember(client) { mutableStateOf<String?>(null) }
    var errorCode by remember(client) { mutableStateOf<String?>(null) }
    var askUser by remember(client) { mutableStateOf<PairingPrompt?>(null) }
    var replacingFiles by remember(client) { mutableStateOf<String?>(null) }
    val session by app.session.collectAsState()
    val phase = session?.phase?.collectAsState()?.value
    val terminals by app.terminals.collectAsState()
    val phases = terminals.associateWith { t -> key(t) { t.phase.collectAsState().value } }
    val files by app.files.collectAsState()
    val filesPhase = files?.phase?.collectAsState()?.value

    LaunchedEffect(session, phase) {
        val s = session ?: return@LaunchedEffect
        if (s.server != address) {
            if (phase is RemoteSession.Phase.Failed) app.endSession(s)
            return@LaunchedEffect
        }
        if (phase is RemoteSession.Phase.Failed) {
            error = Messages.problem(ctx, phase.reason)
            errorCode = s.code
            if (phase.reason.needsPairing) askUser = PairingPrompt(s.code, phase.reason, s.mode, s.extension)
            app.endSession(s)
        }
        if (phase is RemoteSession.Phase.Live) onConnectedCode(s.code)
    }
    for ((t, p) in phases) key(t) {
        LaunchedEffect(p) {
            if (t.server != address) {
                if (p is RemoteSession.Phase.Failed) app.endTerminal(t)
                return@LaunchedEffect
            }
            if (p is RemoteSession.Phase.Failed) {
                error = Messages.problem(ctx, p.reason)
                errorCode = t.code
                if (p.reason.needsPairing) askUser = PairingPrompt(t.code, p.reason, null)
                app.endTerminal(t)
            }
            if (p is RemoteSession.Phase.Live) onConnectedCode(t.code)
        }
    }
    LaunchedEffect(files, filesPhase) {
        val f = files ?: return@LaunchedEffect
        if (filesPhase is RemoteSession.Phase.Failed) {
            error = Messages.problem(ctx, filesPhase.reason)
            errorCode = f.code
            if (filesPhase.reason.needsPairing) askUser = PairingPrompt(f.code, filesPhase.reason, null, files = true)
            app.endFiles(f)
        }
        if (filesPhase is RemoteSession.Phase.Live) onConnectedCode(f.code)
    }

    fun connect(c: String, mode: Mode, extension: ExtensionResolution?) {
        val parsed = parseTarget(address, c)
        if (parsed == null) {
            error = ctx.getString(if (address == Lan.SERVER) R.string.lan_invalid_address else R.string.problem_invalid_code)
            errorCode = c
            return
        }
        // 已经在连这台了（连点两下、输入法重复提交）
        val cur = app.session.value
        if (cur != null && cur.server == address && cur.code == parsed && cur.mode == mode && cur.extension == extension) {
            when (cur.phase.value) {
                RemoteSession.Phase.Live, is RemoteSession.Phase.Reconnecting -> {
                    ctx.startActivity(Intent(ctx, SessionActivity::class.java))
                    return
                }
                RemoteSession.Phase.Connecting, is RemoteSession.Phase.WaitingHost -> return
                else -> Unit
            }
        }
        error = null
        errorCode = null
        app.startSession(parsed, mode, extension = extension)
        focus.clearFocus()
    }

    fun showTerminal(t: TerminalSession) {
        t.presented = true
        app.selectTerminal(t)
        ctx.startActivity(Intent(ctx, TerminalActivity::class.java))
    }

    fun openTerminal(c: String) {
        val parsed = parseTarget(address, c)
        if (parsed == null) {
            error = ctx.getString(if (address == Lan.SERVER) R.string.lan_invalid_address else R.string.problem_invalid_code)
            errorCode = c
            return
        }
        val cur = app.terminals.value.find { it.server == address && it.code == parsed }
        val p = cur?.phase?.value
        if (cur != null && p != null && p !is RemoteSession.Phase.Failed &&
            p !is RemoteSession.Phase.Ended && p !is RemoteSession.Phase.Closed
        ) {
            if (p is RemoteSession.Phase.Live || cur.presented) showTerminal(cur)
            return
        }
        error = null
        errorCode = null
        app.startTerminal(parsed)
        focus.clearFocus()
    }

    fun openFiles(c: String, confirmed: Boolean = false) {
        val parsed = parseTarget(address, c)
        if (parsed == null) {
            error = ctx.getString(if (address == Lan.SERVER) R.string.lan_invalid_address else R.string.problem_invalid_code)
            errorCode = c
            return
        }
        val cur = app.files.value
        val p = cur?.phase?.value
        if (cur != null && cur.server == address && cur.code == parsed && p != null && p !is RemoteSession.Phase.Failed &&
            p !is RemoteSession.Phase.Ended && p !is RemoteSession.Phase.Closed
        ) {
            if (p is RemoteSession.Phase.Live) ctx.startActivity(Intent(ctx, FileManagerActivity::class.java))
            return
        }
        if (!confirmed && (p is RemoteSession.Phase.Live || p is RemoteSession.Phase.Reconnecting)) {
            replacingFiles = parsed
            return
        }
        error = null
        errorCode = null
        app.startFiles(parsed)
        focus.clearFocus()
    }

    askUser?.let { (c, p, mode, extension, isFiles) ->
        val hint = stringResource(R.string.pairing_hint)
        EditTextDialog(
            title = stringResource(R.string.pairing_title),
            initial = "",
            label = stringResource(R.string.pairing_label),
            supporting = Messages.problem(ctx, p),
            placeholder = "000000",
            keyboardType = KeyboardType.Number,
            validate = { if (it.count(Char::isDigit) == 6) null else hint },
            onDismiss = { askUser = null },
            onSave = {
                askUser = null
                error = null
                errorCode = null
                if (app.controller !== client) return@EditTextDialog
                val digits = it.filter(Char::isDigit)
                when {
                    isFiles -> app.startFiles(c, pairing = digits)
                    mode == null -> app.startTerminal(c, pairing = digits)
                    else -> app.startSession(c, mode, pairing = digits, extension = extension)
                }
            },
        )
    }

    replacingFiles?.let { c ->
        val cur = files
        ConfirmDialog(
            title = stringResource(R.string.files_replace_title),
            text = stringResource(
                R.string.files_replace_text,
                cur?.hostName?.collectAsState()?.value?.ifBlank { null } ?: formatTarget(cur?.server ?: address, cur?.code ?: ""),
            ),
            confirm = stringResource(R.string.files_close),
            destructive = true,
            onDismiss = { replacingFiles = null },
            onConfirm = {
                replacingFiles = null
                openFiles(c, confirmed = true)
            },
        )
    }

    if (serverDetails) {
        androidx.compose.material3.AlertDialog(
            onDismissRequest = onDismissServerDetails,
            title = { Text(stringResource(R.string.server)) },
            text = {
                Column {
                    Text(if (address == Lan.SERVER) stringResource(R.string.lan_direct) else address, style = MaterialTheme.typography.bodyLarge)
                    Spacer(Modifier.height(8.dp))
                    Text(
                        if (address == Lan.SERVER) stringResource(R.string.lan_connect_hint) else Messages.server(ctx, server),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            },
            confirmButton = { TextButton(onClick = onDismissServerDetails) { Text(stringResource(R.string.close)) } },
            dismissButton = {
                TextButton(onClick = {
                    onDismissServerDetails()
                    onOpenSettings()
                }) { Text(stringResource(R.string.open_settings)) }
            },
        )
    }

    val currentSession = session?.takeIf { it.server == address }
    val localTerminals = terminals.filter { it.server == address }
    val currentFiles = files?.takeIf { it.server == address }
    return ConnectBridge(
        busyCode = currentSession?.code.takeIf { phase is RemoteSession.Phase.Connecting },
        waitingCode = currentSession?.code.takeIf { phase is RemoteSession.Phase.WaitingHost },
        termBusyCode = localTerminals.find { phases[it] is RemoteSession.Phase.Connecting }?.code,
        waitingTerminals = localTerminals.filter { !it.presented && phases[it] is RemoteSession.Phase.WaitingHost }.associateBy { it.code },
        filesBusyCode = currentFiles?.code.takeIf { filesPhase is RemoteSession.Phase.Connecting },
        filesWaitingCode = currentFiles?.code.takeIf { filesPhase is RemoteSession.Phase.WaitingHost },
        error = error,
        errorCode = errorCode,
        clearError = {
            error = null
            errorCode = null
        },
        connect = ::connect,
        openTerminal = ::openTerminal,
        openFiles = { code, confirmed -> openFiles(code, confirmed) },
        showTerminal = ::showTerminal,
        requestSizeError = {},
    )
}

/**
 * Tab 0：「我的设备」页。
 *
 * 实时订阅已保存设备的在线/离线状态，按「在线设备」「离线设备」折叠分组展示横向设备卡，
 * 离线设备置灰并禁用远控/电源操作；仍保留正在进行的桌面/终端/文件会话卡片。
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ConnectTab(
    modifier: Modifier,
    snackbar: SnackbarHostState,
    onOpenSettings: () -> Unit,
    onGoAssist: () -> Unit = {},
) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    var serverDetails by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf<SavedDevice?>(null) }
    var confirming by remember { mutableStateOf<Pair<SavedDevice, DeviceAction>?>(null) }
    var deleting by remember { mutableStateOf<SavedDevice?>(null) }
    var editingExtension by remember { mutableStateOf<SavedDevice?>(null) }
    var sheetDevice by remember { mutableStateOf<SavedDevice?>(null) }
    var closingTerminal by remember { mutableStateOf<TerminalSession?>(null) }
    var closingFiles by remember { mutableStateOf(false) }
    var onlineExpanded by rememberSaveable { mutableStateOf(true) }
    var offlineExpanded by rememberSaveable { mutableStateOf(true) }

    val settings by app.settings.flow.collectAsState()
    val client = app.controller
    val address = client.address
    val server by client.server.collectAsState()
    val presence by client.presence.collectAsState()
    val pendingActions by client.pendingActions.collectAsState()
    val devices = app.devices.flow.collectAsState().value.filter { it.server.equals(address, true) }
    val session by app.session.collectAsState()
    val phase = session?.phase?.collectAsState()?.value
    val terminals by app.terminals.collectAsState()
    val phases = terminals.associateWith { t -> key(t) { t.phase.collectAsState().value } }
    val files by app.files.collectAsState()
    val filesPhase = files?.phase?.collectAsState()?.value

    fun cardName(name: String, server: String): String =
        if (settings.relays.isEmpty()) name else "$name · ${settings.relay(server)?.label ?: server}"

    LaunchedEffect(client, devices, server) {
        if (server == ServerState.Connected) {
            client.watchPresence(devices)
        }
    }

    val screen = screenResolution()
    val bridge = rememberConnectBridge(
        onOpenSettings = onOpenSettings,
        serverDetails = serverDetails,
        onDismissServerDetails = { serverDetails = false },
    )

    val onlineDevices = remember(devices, presence) {
        devices.filter { presence[it.code] != false }
            .sortedByDescending { presence[it.code] == true }
    }
    val offlineDevices = remember(devices, presence) {
        devices.filter { presence[it.code] == false }
    }

    LazyColumn(modifier, contentPadding = PaddingValues(bottom = 24.dp)) {
        item {
            Row(
                Modifier
                    .fillMaxWidth()
                    .padding(start = 20.dp, end = 16.dp, top = 16.dp, bottom = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Logo(32.dp)
                Spacer(Modifier.width(12.dp))
                Text(stringResource(R.string.tab_devices), style = MaterialTheme.typography.titleLarge, modifier = Modifier.weight(1f))
                ServerPill(server) { serverDetails = true }
            }
            ServerPicker(
                settings = settings,
                onSelectRelay = { a -> app.updateSettings { it.selectRelay(a) } },
                onSelectLan = { app.updateSettings { it.copy(lanControl = true) } },
            )
        }

        val s = session
        if (s != null && (phase is RemoteSession.Phase.Live || phase is RemoteSession.Phase.Reconnecting)) {
            item {
                ActiveSessionCard(
                    name = cardName(s.hostName.collectAsState().value.ifBlank { formatTarget(s.server, s.code) }, s.server),
                    os = s.hostOs.collectAsState().value,
                    status = stringResource(when {
                        s.access.collectAsState().value.viewOnly -> R.string.view_only
                        s.mode == Mode.EXTENSION -> R.string.extension_mode
                        else -> R.string.session_active
                    }),
                    onOpen = { ctx.startActivity(Intent(ctx, SessionActivity::class.java)) },
                    onDisconnect = { app.endSession(s) },
                )
            }
        }
        for ((t, p) in phases) {
            if (p !is RemoteSession.Phase.Live && p !is RemoteSession.Phase.Reconnecting &&
                p !is RemoteSession.Phase.Ended && !(p is RemoteSession.Phase.WaitingHost && t.presented)
            ) continue
            item(key = "terminal-${t.deviceId}") {
                val count = t.tabs.collectAsState().value.size
                ActiveSessionCard(
                    name = cardName(t.hostName.collectAsState().value.ifBlank { formatTarget(t.server, t.code) }, t.server),
                    os = t.hostOs.collectAsState().value,
                    status = when (p) {
                        is RemoteSession.Phase.Ended -> stringResource(R.string.session_ended)
                        is RemoteSession.Phase.Reconnecting, is RemoteSession.Phase.WaitingHost -> stringResource(R.string.session_reconnecting)
                        else -> stringResource(R.string.terminal_active, count)
                    },
                    action = stringResource(R.string.disconnect),
                    onOpen = { bridge.showTerminal(t) },
                    onDisconnect = { closingTerminal = t },
                )
            }
        }
        val f = files
        if (f != null && (filesPhase is RemoteSession.Phase.Live || filesPhase is RemoteSession.Phase.Reconnecting)) {
            item {
                ActiveSessionCard(
                    name = f.hostName.collectAsState().value.ifBlank { formatTarget(f.server, f.code) },
                    os = f.hostOs.collectAsState().value,
                    status = stringResource(R.string.files_active),
                    action = stringResource(R.string.files_close),
                    onOpen = { ctx.startActivity(Intent(ctx, FileManagerActivity::class.java)) },
                    onDisconnect = { closingFiles = true },
                )
            }
        }
        if (server is ServerState.Disconnected) {
            item {
                ServerProblemCard((server as ServerState.Disconnected).let { Messages.problem(ctx, it.reason) }, onOpenSettings)
            }
        }

        if (devices.isEmpty()) {
            item { EmptyDevices(onGoAssist) }
        } else {
            if (onlineDevices.isNotEmpty()) {
                item(key = "header-online") {
                    GroupHeader(
                        title = stringResource(R.string.devices_online_group, onlineDevices.size),
                        expanded = onlineExpanded,
                        dotColor = Brand.good,
                        onToggle = { onlineExpanded = !onlineExpanded },
                    )
                }
                if (onlineExpanded) {
                    items(onlineDevices, key = { "on-${it.code}" }) { d ->
                        val onlineState = presence[d.code]
                        DeviceCard(
                            d = d,
                            os = OsKind.of(d.hostOs),
                            onlineState = onlineState,
                            connecting = bridge.busyCode == d.code || bridge.termBusyCode == d.code ||
                                bridge.filesBusyCode == d.code || d.code in pendingActions,
                            waiting = bridge.waitingCode == d.code || bridge.filesWaitingCode == d.code ||
                                d.code in bridge.waitingTerminals,
                            error = if (bridge.errorCode == d.code) bridge.error else null,
                            onClick = { bridge.go(d.code, Mode.CONTROL) },
                            onMore = { sheetDevice = d },
                            onCancel = {
                                when {
                                    bridge.filesWaitingCode == d.code -> app.endFiles()
                                    else -> bridge.waitingTerminals[d.code]?.let { app.endTerminal(it) } ?: app.endSession()
                                }
                            },
                        )
                    }
                }
            }
            if (offlineDevices.isNotEmpty()) {
                item(key = "header-offline") {
                    GroupHeader(
                        title = stringResource(R.string.devices_offline_group, offlineDevices.size),
                        expanded = offlineExpanded,
                        dotColor = MaterialTheme.colorScheme.outline,
                        onToggle = { offlineExpanded = !offlineExpanded },
                    )
                }
                if (offlineExpanded) {
                    items(offlineDevices, key = { "off-${it.code}" }) { d ->
                        DeviceCard(
                            d = d,
                            os = OsKind.of(d.hostOs),
                            onlineState = false,
                            connecting = false,
                            waiting = bridge.waitingCode == d.code || bridge.filesWaitingCode == d.code ||
                                d.code in bridge.waitingTerminals,
                            error = if (bridge.errorCode == d.code) bridge.error else null,
                            onClick = {
                                scope.launch { snackbar.showSnackbar(ctx.getString(R.string.device_offline_hint)) }
                            },
                            onMore = { sheetDevice = d },
                            onCancel = {
                                when {
                                    bridge.filesWaitingCode == d.code -> app.endFiles()
                                    else -> bridge.waitingTerminals[d.code]?.let { app.endTerminal(it) } ?: app.endSession()
                                }
                            },
                        )
                    }
                }
            }
        }
    }

    sheetDevice?.let { raw ->
        val d = devices.firstOrNull { it.code == raw.code } ?: raw
        val os = OsKind.of(d.hostOs)
        val isOffline = presence[d.code] == false
        val onlineState = presence[d.code]
        val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
        ModalBottomSheet(onDismissRequest = { sheetDevice = null }, sheetState = sheetState) {
            Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(bottom = 20.dp)) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    OsAvatar(d.hostOs, 42.dp)
                    Spacer(Modifier.width(12.dp))
                    Column(Modifier.weight(1f)) {
                        Text(
                            d.title().ifBlank { formatTarget(d.server, d.code) },
                            style = MaterialTheme.typography.titleMedium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            listOf(formatTarget(d.server, d.code), d.hostOs).filter { it.isNotBlank() }.joinToString(" · "),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    if (onlineState != null) {
                        StatusChip(online = onlineState)
                    }
                }
                if (isOffline) {
                    Text(
                        stringResource(R.string.device_offline_hint),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(horizontal = 20.dp, vertical = 4.dp),
                    )
                }
                HorizontalDivider(Modifier.padding(vertical = 8.dp))

                @Composable
                fun SheetAction(
                    labelRes: Int,
                    icon: ImageVector,
                    enabled: Boolean = true,
                    destructive: Boolean = false,
                    onClick: () -> Unit,
                ) {
                    val tint = when {
                        !enabled -> MaterialTheme.colorScheme.onSurface.copy(alpha = 0.38f)
                        destructive -> MaterialTheme.colorScheme.error
                        else -> MaterialTheme.colorScheme.onSurface
                    }
                    ListItem(
                        headlineContent = { Text(stringResource(labelRes), color = tint) },
                        leadingContent = { Icon(icon, null, tint = tint) },
                        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable(enabled = enabled) {
                                sheetDevice = null
                                onClick()
                            }
                            .padding(horizontal = 4.dp),
                    )
                }

                if (os != OsKind.IOS) {
                    SheetAction(R.string.control, Icons.Outlined.Computer, enabled = !isOffline) {
                        bridge.go(d.code, Mode.CONTROL)
                    }
                }
                SheetAction(R.string.files_open, Icons.Outlined.FolderOpen, enabled = !isOffline) {
                    bridge.openFiles(d.code, false)
                }
                SheetAction(R.string.view_only, Icons.Outlined.Visibility, enabled = !isOffline) {
                    bridge.go(d.code, Mode.VIEW_ONLY)
                }
                if (os.canOpenTerminal) {
                    SheetAction(R.string.terminal_open, Icons.Outlined.Terminal, enabled = !isOffline) {
                        bridge.go(d.code, null)
                    }
                }
                if (os == OsKind.WINDOWS || os == OsKind.MAC) {
                    val activeExt = d.extensionResolution ?: screen.copy(follow = true)
                    val extTint = if (isOffline) MaterialTheme.colorScheme.onSurface.copy(alpha = 0.38f) else MaterialTheme.colorScheme.onSurface
                    ListItem(
                        headlineContent = {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Text(stringResource(R.string.extension_mode), color = extTint)
                                Text(
                                    "${activeExt.width} × ${activeExt.height}",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = if (isOffline) 0.5f else 1f),
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        },
                        leadingContent = { Icon(Icons.Outlined.Monitor, null, tint = extTint) },
                        trailingContent = {
                            IconButton(onClick = { editingExtension = d }) {
                                Icon(
                                    Icons.Outlined.Edit,
                                    contentDescription = stringResource(R.string.extension_resolution),
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        },
                        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable(enabled = !isOffline) {
                                sheetDevice = null
                                bridge.go(d.code, Mode.EXTENSION, extension = activeExt)
                            }
                            .padding(horizontal = 4.dp),
                    )
                }

                val powerActions = DeviceAction.forHost(os)
                if (powerActions.isNotEmpty()) {
                    HorizontalDivider(Modifier.padding(vertical = 4.dp))
                    for (action in powerActions) {
                        val icon = when (action) {
                            DeviceAction.LOCK_SCREEN -> Icons.Outlined.Lock
                            DeviceAction.RESTART -> Icons.Outlined.RestartAlt
                            DeviceAction.SHUTDOWN, DeviceAction.POWER_MENU -> Icons.Outlined.PowerSettingsNew
                        }
                        SheetAction(action.label, icon, enabled = !isOffline, destructive = action.destructive) {
                            confirming = d to action
                        }
                    }
                }

                HorizontalDivider(Modifier.padding(vertical = 4.dp))
                SheetAction(if (d.server == Lan.SERVER) R.string.lan_copy_address else R.string.copy_code, Icons.Outlined.ContentCopy) {
                    app.clipboard.write(formatTarget(d.server, d.code))
                    scope.launch { snackbar.showSnackbar(ctx.getString(R.string.copied)) }
                }
                SheetAction(R.string.device_rename, Icons.Outlined.Edit) {
                    renaming = d
                }
                SheetAction(R.string.delete, Icons.Outlined.DeleteOutline, destructive = true) {
                    deleting = d
                }
            }
        }
    }

    confirming?.let { (device, action) ->
        val name = listOf(device.title(), formatTarget(device.server, device.code)).filter { it.isNotBlank() }.joinToString(" · ")
        val label = stringResource(action.label)
        val message = when (action) {
            DeviceAction.LOCK_SCREEN -> R.string.device_lock_confirm
            DeviceAction.RESTART -> R.string.device_restart_confirm
            DeviceAction.SHUTDOWN -> R.string.device_shutdown_confirm
            DeviceAction.POWER_MENU -> R.string.device_power_menu_confirm
        }
        ConfirmDialog(
            title = label,
            text = stringResource(message, name),
            confirm = label,
            destructive = action.destructive,
            onDismiss = { confirming = null },
            onConfirm = {
                if (confirming == null) return@ConfirmDialog
                confirming = null
                if (bridge.errorCode == device.code) bridge.clearError()
                scope.launch {
                    val problem = client.deviceAction(device, action)
                    val result = if (problem == null) {
                        ctx.getString(R.string.device_action_received, name, label)
                    } else "$name · ${Messages.problem(ctx, problem)}"
                    snackbar.showSnackbar(result)
                }
            },
        )
    }

    closingTerminal?.let { cur ->
        val count = cur.tabs.collectAsState().value.size
        ConfirmDialog(
            title = stringResource(R.string.disconnect_title),
            text = stringResource(R.string.terminal_close_all_text, cur.hostName.collectAsState().value.ifBlank { formatTarget(cur.server, cur.code) }, count),
            confirm = stringResource(R.string.disconnect),
            destructive = false,
            onDismiss = { closingTerminal = null },
            onConfirm = {
                closingTerminal = null
                app.endTerminal(cur)
            },
        )
    }
    if (closingFiles) {
        val cur = files
        if (cur == null) {
            closingFiles = false
        } else {
            ConfirmDialog(
                title = stringResource(R.string.files_close_title),
                text = stringResource(
                    R.string.files_close_text,
                    cur.hostName.collectAsState().value.ifBlank { null } ?: formatTarget(cur.server, cur.code),
                ),
                confirm = stringResource(R.string.files_close),
                destructive = true,
                onDismiss = { closingFiles = false },
                onConfirm = {
                    closingFiles = false
                    app.endFiles(cur)
                },
            )
        }
    }
    renaming?.let { d ->
        EditTextDialog(
            title = stringResource(R.string.device_rename),
            initial = d.title(),
            placeholder = d.hostName.ifBlank { formatTarget(d.server, d.code) },
            onDismiss = { renaming = null },
            onSave = {
                app.devices.rename(d.id, it.takeIf { n -> n != d.hostName })
                renaming = null
            },
        )
    }
    deleting?.let { d ->
        ConfirmDialog(
            title = stringResource(R.string.device_delete_title),
            text = stringResource(
                if (d.server == Lan.SERVER) R.string.lan_delete_text else R.string.device_delete_text,
                d.title().ifBlank { formatTarget(d.server, d.code) },
            ),
            confirm = stringResource(R.string.delete),
            destructive = true,
            onDismiss = { deleting = null },
            onConfirm = {
                deleting = null
                val removed = d
                app.devices.delete(d.id)
                scope.launch {
                    val r = snackbar.showSnackbar(ctx.getString(R.string.device_deleted), ctx.getString(R.string.undo), withDismissAction = true)
                    if (r == SnackbarResult.ActionPerformed) app.devices.restore(removed)
                }
            },
        )
    }
    editingExtension?.let { d ->
        ExtensionResolutionDialog(
            initial = d.extensionResolution,
            screen = screen,
            onDismiss = { editingExtension = null },
            onSave = { res ->
                app.devices.setExtensionResolution(d.code, res)
                editingExtension = null
            },
        )
    }
}

@Composable
private fun ExtensionResolutionDialog(
    initial: ExtensionResolution?,
    screen: ExtensionResolution,
    onDismiss: () -> Unit,
    onSave: (ExtensionResolution?) -> Unit,
) {
    val presets = remember(screen) { screen.presets() }
    var matchScreen by remember(initial) { mutableStateOf(initial == null) }
    var localLandscape by remember(initial) { mutableStateOf<Boolean?>(null) }
    var followCustom by remember(initial) { mutableStateOf(initial?.follow ?: false) }
    var width by remember(initial) { mutableStateOf(initial?.width?.toString() ?: "") }
    var height by remember(initial) { mutableStateOf(initial?.height?.toString() ?: "") }
    var sizeError by remember { mutableStateOf(false) }
    val custom = ExtensionResolution(width.toIntOrNull() ?: 0, height.toIntOrNull() ?: 0)
    val chosenSize = when {
        matchScreen -> screen.oriented(localLandscape ?: screen.landscape, follow = localLandscape == null)
        followCustom -> custom.oriented(screen.landscape, follow = true)
        else -> custom
    }
    fun setCustom(size: ExtensionResolution) {
        width = size.width.toString()
        height = size.height.toString()
        followCustom = size.follow
        sizeError = false
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.extension_resolution)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    ModeButton(
                        primary = matchScreen,
                        enabled = true,
                        onClick = { matchScreen = true; sizeError = false },
                        modifier = Modifier.weight(1f),
                    ) {
                        Text(stringResource(R.string.extension_local))
                    }
                    ModeButton(
                        primary = !matchScreen,
                        enabled = true,
                        onClick = {
                            if (width.isEmpty() && height.isEmpty()) {
                                setCustom(if (chosenSize.valid) chosenSize.copy(follow = false) else presets.firstOrNull() ?: screen)
                            }
                            matchScreen = false
                            sizeError = false
                        },
                        modifier = Modifier.weight(1f),
                    ) {
                        Text(stringResource(R.string.extension_custom))
                    }
                }
                if (matchScreen) {
                    Text(
                        "${chosenSize.width} × ${chosenSize.height} px",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                } else {
                    if (presets.isNotEmpty()) ResolutionPresets(screen, presets, true, ::setCustom)
                    val shownWidth = if (followCustom) chosenSize.width.toString() else width
                    val shownHeight = if (followCustom) chosenSize.height.toString() else height
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        for (isWidth in listOf(true, false)) {
                            OutlinedTextField(
                                value = if (isWidth) shownWidth else shownHeight,
                                onValueChange = {
                                    if (it.all(Char::isDigit)) {
                                        width = if (isWidth) it else shownWidth
                                        height = if (isWidth) shownHeight else it
                                        followCustom = false
                                        sizeError = false
                                    }
                                },
                                label = { Text(stringResource(if (isWidth) R.string.extension_width else R.string.extension_height)) },
                                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                                singleLine = true,
                                isError = sizeError,
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }
                }
                if (chosenSize.valid && chosenSize.width != chosenSize.height) {
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        for ((wide, label) in listOf(
                            null to R.string.extension_follow,
                            true to R.string.extension_landscape,
                            false to R.string.extension_portrait,
                        )) {
                            val active = if (chosenSize.follow) wide == null else wide == chosenSize.landscape
                            ModeButton(
                                primary = active,
                                enabled = true,
                                onClick = {
                                    if (matchScreen) localLandscape = wide
                                    else setCustom(chosenSize.oriented(wide ?: screen.landscape, follow = wide == null))
                                    sizeError = false
                                },
                                modifier = Modifier.weight(1f),
                            ) {
                                Text(stringResource(label))
                            }
                        }
                    }
                }
                if (sizeError) {
                    Text(
                        stringResource(R.string.extension_invalid),
                        color = MaterialTheme.colorScheme.error,
                        style = MaterialTheme.typography.bodySmall,
                    )
                }
            }
        },
        confirmButton = {
            TextButton(onClick = {
                if (matchScreen && localLandscape == null) {
                    onSave(null)
                } else if (!chosenSize.valid) {
                    sizeError = true
                } else {
                    onSave(chosenSize)
                }
            }) {
                Text(stringResource(R.string.save))
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(stringResource(R.string.cancel))
            }
        },
    )
}

/**
 * Tab 1：「远程协助」页（合并“连接新设备”与“共享本机”）。
 */
@Composable
fun AssistTab(modifier: Modifier, snackbar: SnackbarHostState, onOpenSettings: () -> Unit) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val server by app.controller.server.collectAsState()
    val session by app.session.collectAsState()
    val settings by app.settings.flow.collectAsState()
    val isLan = settings.lanControl
    val selected = when {
        settings.preferTerminal -> null
        settings.preferViewOnly -> Mode.VIEW_ONLY
        settings.preferExtension -> Mode.EXTENSION
        else -> Mode.CONTROL
    }

    var code by rememberSaveable { mutableStateOf("") }
    var lanAddress by rememberSaveable { mutableStateOf("") }
    var serverDetails by remember { mutableStateOf(false) }
    var matchScreen by rememberSaveable { mutableStateOf(true) }
    var localLandscape by rememberSaveable { mutableStateOf<Boolean?>(null) }
    var followCustom by rememberSaveable { mutableStateOf(false) }
    var width by rememberSaveable { mutableStateOf("") }
    var height by rememberSaveable { mutableStateOf("") }
    var sizeError by remember { mutableStateOf(false) }
    val screen = screenResolution()
    val presets = remember(screen) { screen.presets() }
    val custom = ExtensionResolution(width.toIntOrNull() ?: 0, height.toIntOrNull() ?: 0)
    val chosenSize = when {
        matchScreen -> screen.oriented(localLandscape ?: screen.landscape, follow = localLandscape == null)
        followCustom -> custom.oriented(screen.landscape, follow = true)
        else -> custom
    }
    fun setCustom(size: ExtensionResolution) {
        width = size.width.toString()
        height = size.height.toString()
        followCustom = size.follow
        sizeError = false
    }
    val clipHasText = rememberClipHasText()

    val bridge = rememberConnectBridge(
        onConnectedCode = { liveCode ->
            if (isLan) {
                if (Lan.input(lanAddress) == liveCode) lanAddress = ""
            } else if (Code.parse(code) == liveCode) {
                code = ""
            }
        },
        onOpenSettings = onOpenSettings,
        serverDetails = serverDetails,
        onDismissServerDetails = { serverDetails = false },
    )
    val scanLan = rememberLanScanner(snackbar) { addr ->
        lanAddress = addr
        if (!isLan) app.updateSettings { it.copy(lanControl = true) }
        bridge.clearError()
    }

    fun choose(mode: Mode?) {
        if (selected != mode) {
            app.updateSettings {
                it.copy(
                    preferTerminal = mode == null,
                    preferViewOnly = if (mode == null) it.preferViewOnly else mode == Mode.VIEW_ONLY,
                    preferExtension = if (mode == null) it.preferExtension else mode == Mode.EXTENSION,
                )
            }
        }
    }

    fun go(c: String, mode: Mode? = selected) {
        val resolution = if (mode == Mode.EXTENSION) {
            val size = if (selected != Mode.EXTENSION) screen.copy(follow = true) else chosenSize
            if (!size.valid) {
                sizeError = true
                return
            }
            size
        } else null
        bridge.go(c, mode, resolution)
    }

    Column(modifier.verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
        Row(
            Modifier
                .fillMaxWidth()
                .padding(start = 20.dp, end = 16.dp, top = 16.dp, bottom = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(stringResource(R.string.tab_assist), style = MaterialTheme.typography.titleLarge, modifier = Modifier.weight(1f))
            ServerPill(server) { serverDetails = true }
        }

        if (!isLan && server is ServerState.Disconnected) {
            ServerProblemCard((server as ServerState.Disconnected).let { Messages.problem(ctx, it.reason) }, onOpenSettings)
        }

        SectionTitle(stringResource(R.string.assist_connect_new))
        Card(
            Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 4.dp),
            shape = RoundedCornerShape(24.dp),
            colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
        ) {
            Column(Modifier.padding(16.dp)) {
                val modes = listOf(
                    Mode.CONTROL to R.string.control,
                    Mode.VIEW_ONLY to R.string.view_only,
                    Mode.EXTENSION to R.string.extension_mode,
                    null to R.string.terminal,
                )
                for (row in modes.chunked(if (LocalConfiguration.current.screenWidthDp < 480) 2 else 4)) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        for ((mode, label) in row) {
                            val busy = if (mode == null) bridge.termBusyCode else bridge.busyCode?.takeIf { session?.mode == mode }
                            ModeButton(
                                primary = selected == mode,
                                enabled = bridge.busyCode == null && bridge.termBusyCode == null,
                                onClick = { choose(mode) },
                                modifier = Modifier.weight(1f),
                            ) {
                                if (busy != null && busy == parseTarget(app.controller.address, if (isLan) lanAddress else code)) {
                                    CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp, color = LocalContentColor.current)
                                } else {
                                    Text(stringResource(label))
                                }
                            }
                        }
                    }
                }
                Text(
                    stringResource(when (selected) {
                        Mode.VIEW_ONLY -> R.string.view_only_hint
                        Mode.EXTENSION -> R.string.extension_off
                        null -> R.string.terminal_connect_hint
                        else -> R.string.control_hint
                    }),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(top = 6.dp, bottom = 10.dp),
                )
                if (selected == Mode.EXTENSION) {
                    val enabled = bridge.busyCode == null && bridge.termBusyCode == null
                    Text(stringResource(R.string.extension_resolution), style = MaterialTheme.typography.labelLarge)
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        ModeButton(matchScreen, enabled, { matchScreen = true; sizeError = false }, Modifier.weight(1f)) {
                            Text(stringResource(R.string.extension_local))
                        }
                        ModeButton(!matchScreen, enabled, {
                            if (width.isEmpty() && height.isEmpty()) {
                                setCustom(if (chosenSize.valid) chosenSize.copy(follow = false) else presets.firstOrNull() ?: screen)
                            }
                            matchScreen = false
                            sizeError = false
                        }, Modifier.weight(1f)) {
                            Text(stringResource(R.string.extension_custom))
                        }
                    }
                    if (matchScreen) {
                        Text("${chosenSize.width} × ${chosenSize.height} px", style = MaterialTheme.typography.bodySmall)
                    } else {
                        if (presets.isNotEmpty()) ResolutionPresets(screen, presets, enabled, ::setCustom)
                        val shownWidth = if (followCustom) chosenSize.width.toString() else width
                        val shownHeight = if (followCustom) chosenSize.height.toString() else height
                        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            for (isWidth in listOf(true, false)) {
                                OutlinedTextField(
                                    value = if (isWidth) shownWidth else shownHeight,
                                    onValueChange = {
                                        if (it.all(Char::isDigit)) {
                                            width = if (isWidth) it else shownWidth
                                            height = if (isWidth) shownHeight else it
                                            followCustom = false
                                            sizeError = false
                                        }
                                    },
                                    label = { Text(stringResource(if (isWidth) R.string.extension_width else R.string.extension_height)) },
                                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                                    singleLine = true, enabled = enabled, isError = sizeError, modifier = Modifier.weight(1f),
                                )
                            }
                        }
                    }
                    if (chosenSize.valid && chosenSize.width != chosenSize.height) {
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            for ((wide, label) in listOf(
                                null to R.string.extension_follow,
                                true to R.string.extension_landscape,
                                false to R.string.extension_portrait,
                            )) {
                                val active = if (chosenSize.follow) wide == null else wide == chosenSize.landscape
                                ModeButton(active, enabled, {
                                    if (matchScreen) localLandscape = wide
                                    else setCustom(chosenSize.oriented(wide ?: screen.landscape, follow = wide == null))
                                    sizeError = false
                                }, Modifier.weight(1f)) { Text(stringResource(label)) }
                            }
                        }
                    }
                    if (sizeError) {
                        Text(
                            stringResource(R.string.extension_invalid),
                            color = MaterialTheme.colorScheme.error,
                            style = MaterialTheme.typography.bodySmall,
                        )
                    }
                }
                Row(
                    Modifier.fillMaxWidth().padding(bottom = 10.dp),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    ModeButton(
                        primary = !isLan,
                        enabled = bridge.busyCode == null && bridge.termBusyCode == null && bridge.filesBusyCode == null,
                        onClick = {
                            if (isLan) app.updateSettings { it.copy(lanControl = false) }
                        },
                        modifier = Modifier.weight(1f),
                    ) { Text(stringResource(R.string.lan_via_code)) }
                    ModeButton(
                        primary = isLan,
                        enabled = bridge.busyCode == null && bridge.termBusyCode == null && bridge.filesBusyCode == null,
                        onClick = {
                            if (!isLan) app.updateSettings { it.copy(lanControl = true) }
                        },
                        modifier = Modifier.weight(1f),
                    ) { Text(stringResource(R.string.lan_direct)) }
                }
                if (isLan) {
                    Text(
                        stringResource(R.string.lan_connect_hint),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(bottom = 10.dp),
                    )
                    LanInput(
                        value = lanAddress,
                        busy = bridge.busyCode != null || bridge.termBusyCode != null,
                        isError = bridge.error != null && bridge.errorCode == lanAddress,
                        onEdit = {
                            lanAddress = it
                            if (bridge.errorCode != null) bridge.clearError()
                        },
                        onScan = scanLan,
                        onPaste = if (clipHasText) ({
                            val pasted = app.clipboard.read()?.trim().orEmpty()
                            val parsed = Lan.input(pasted)
                            if (parsed != null) {
                                lanAddress = parsed
                                bridge.clearError()
                            } else {
                                scope.launch { snackbar.showSnackbar(ctx.getString(R.string.lan_invalid_address)) }
                            }
                        }) else null,
                        onSubmit = { go(lanAddress) },
                        onCancel = {
                            app.session.value?.let { app.endSession(it) }
                            app.terminals.value.filter { it.server == Lan.SERVER }.forEach { app.endTerminal(it) }
                        },
                    )
                } else {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(stringResource(R.string.connect_hint), Modifier.weight(1f).padding(vertical = 10.dp), style = MaterialTheme.typography.labelLarge)
                        if (code.length == 6) {
                            TextButton(onClick = { go(code) }, enabled = bridge.busyCode == null && bridge.termBusyCode == null) {
                                Text(stringResource(R.string.connect))
                            }
                        } else if (clipHasText && bridge.busyCode == null && bridge.termBusyCode == null) {
                            TextButton(onClick = {
                                val found = Code.find(app.clipboard.read())
                                if (found != null) {
                                    code = found
                                    go(found)
                                } else {
                                    scope.launch { snackbar.showSnackbar(ctx.getString(R.string.connect_no_code_in_clipboard)) }
                                }
                            }) {
                                Icon(Icons.Outlined.ContentPaste, null, Modifier.size(16.dp))
                                Spacer(Modifier.width(6.dp))
                                Text(stringResource(R.string.connect_paste))
                            }
                        }
                    }
                    val codeLabel = stringResource(R.string.connect_title)
                    CodeInput(
                        value = code,
                        onValueChange = {
                            code = it
                            if (bridge.errorCode != null) bridge.clearError()
                        },
                        onComplete = { go(it) },
                        enabled = bridge.busyCode == null && bridge.termBusyCode == null && bridge.filesBusyCode == null,
                        isError = bridge.error != null && bridge.errorCode == code,
                        modifier = Modifier.fillMaxWidth().semantics { contentDescription = codeLabel },
                    )
                }
                val activeInput = if (isLan) lanAddress else code
                AnimatedVisibility(bridge.error != null && (bridge.errorCode == null || bridge.errorCode == activeInput || activeInput.isEmpty())) {
                    Text(
                        bridge.error ?: "",
                        color = MaterialTheme.colorScheme.error,
                        style = MaterialTheme.typography.bodyMedium,
                        modifier = Modifier.padding(top = 12.dp),
                    )
                }
                val canOpenFiles = if (isLan) Lan.input(lanAddress) != null else code.length == 6
                if (canOpenFiles || bridge.filesBusyCode != null) {
                    Spacer(Modifier.height(10.dp))
                    OutlinedButton(
                        enabled = bridge.busyCode == null && bridge.termBusyCode == null && bridge.filesBusyCode == null,
                        onClick = { bridge.openFiles(activeInput, false) },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        if (bridge.filesBusyCode != null && bridge.filesBusyCode == parseTarget(app.controller.address, activeInput)) {
                            CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp, color = LocalContentColor.current)
                        } else {
                            Icon(Icons.Outlined.FolderOpen, null, Modifier.size(16.dp))
                        }
                        Spacer(Modifier.width(6.dp))
                        Text(stringResource(R.string.files_open))
                    }
                }
            }
        }

        SectionTitle(stringResource(R.string.assist_share_this))
        ShareContent(snackbar = snackbar, showHeader = true)
    }
}

@Composable
private fun GroupHeader(
    title: String,
    expanded: Boolean,
    dotColor: Color,
    onToggle: () -> Unit,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(onClick = onToggle)
            .padding(start = 20.dp, end = 16.dp, top = 14.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(8.dp).clip(CircleShape).background(dotColor))
        Spacer(Modifier.width(8.dp))
        Text(
            title,
            style = MaterialTheme.typography.titleSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.weight(1f),
        )
        Icon(
            if (expanded) Icons.Outlined.ExpandLess else Icons.Outlined.ExpandMore,
            contentDescription = null,
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.size(20.dp),
        )
    }
}

@Composable
private fun StatusChip(online: Boolean) {
    val dot = if (online) Brand.good else MaterialTheme.colorScheme.outline
    val label = stringResource(if (online) R.string.device_status_online else R.string.device_status_offline)
    Surface(
        shape = CircleShape,
        color = if (online) Brand.good.copy(alpha = 0.14f) else MaterialTheme.colorScheme.surfaceContainerHighest,
    ) {
        Row(Modifier.padding(horizontal = 8.dp, vertical = 3.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(6.dp).clip(CircleShape).background(dot))
            Spacer(Modifier.width(5.dp))
            Text(
                label,
                style = MaterialTheme.typography.labelSmall,
                color = if (online) Brand.good else MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

private fun coverGradient(os: OsKind): Brush = when (os) {
    OsKind.WINDOWS -> Brush.linearGradient(listOf(Color(0xFF1D3566), Color(0xFF28559A)))
    OsKind.MAC -> Brush.linearGradient(listOf(Color(0xFF2B244D), Color(0xFF4A3B7A)))
    OsKind.LINUX -> Brush.linearGradient(listOf(Color(0xFF1B3A42), Color(0xFF2A5B63)))
    OsKind.ANDROID -> Brush.linearGradient(listOf(Color(0xFF163D33), Color(0xFF226150)))
    OsKind.IOS -> Brush.linearGradient(listOf(Color(0xFF22283A), Color(0xFF343E59)))
    OsKind.UNKNOWN -> Brush.linearGradient(listOf(Color(0xFF22283A), Color(0xFF2E364D)))
}

@Composable
private fun DeviceCard(
    d: SavedDevice,
    os: OsKind,
    onlineState: Boolean?,
    connecting: Boolean,
    waiting: Boolean,
    error: String?,
    onClick: () -> Unit,
    onMore: () -> Unit,
    onCancel: () -> Unit,
) {
    val ctx = LocalContext.current
    val title = d.title().ifBlank { formatTarget(d.server, d.code) }
    val isOffline = onlineState == false
    val thumbVersion by DeviceThumbnails.version.collectAsState()
    val thumb by produceState(initialValue = DeviceThumbnails.peek(d.code), d.code, thumbVersion) {
        value = withContext(Dispatchers.IO) { DeviceThumbnails.load(ctx, d.code) }
    }

    Card(
        onClick = { if (!connecting && !waiting) onClick() },
        shape = RoundedCornerShape(16.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 5.dp)
            .alpha(if (isOffline) 0.6f else 1f),
    ) {
        Row(
            Modifier.padding(start = 10.dp, top = 10.dp, bottom = 10.dp, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                Modifier
                    .width(104.dp)
                    .height(60.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .background(coverGradient(os)),
            ) {
                val bmp = thumb
                if (bmp != null) {
                    Image(
                        bitmap = bmp.asImageBitmap(),
                        contentDescription = null,
                        contentScale = ContentScale.Crop,
                        modifier = Modifier.fillMaxSize(),
                    )
                } else {
                    Icon(
                        osIcon(d.hostOs),
                        contentDescription = null,
                        tint = Color.White.copy(alpha = 0.85f),
                        modifier = Modifier.size(26.dp).align(Alignment.Center),
                    )
                }
            }
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    if (onlineState != null) {
                        StatusChip(online = onlineState)
                    }
                    Text(
                        title,
                        style = MaterialTheme.typography.titleMedium,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                }
                val sub = listOf(formatTarget(d.server, d.code), d.hostOs, Messages.ago(ctx, d.lastUsed))
                    .filter { it.isNotBlank() }
                    .joinToString(" · ")
                Text(
                    sub,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                when {
                    waiting -> Text(stringResource(R.string.device_waiting), style = MaterialTheme.typography.bodySmall, color = Brand.warn)
                    error != null -> Text(error, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
                }
            }
            when {
                connecting -> Box(Modifier.size(48.dp), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator(Modifier.size(22.dp), strokeWidth = 2.dp)
                }
                waiting -> TextButton(onClick = onCancel) { Text(stringResource(R.string.cancel)) }
                else -> IconButton(onClick = onMore) {
                    Icon(Icons.Outlined.MoreVert, "$title · ${stringResource(R.string.more)}")
                }
            }
        }
    }
}

@Composable
private fun ResolutionPresets(
    screen: ExtensionResolution,
    presets: List<ExtensionResolution>,
    enabled: Boolean,
    onSelect: (ExtensionResolution) -> Unit,
) {
    var open by remember { mutableStateOf(false) }
    Box {
        TextButton(onClick = { open = true }, enabled = enabled) { Text(stringResource(R.string.extension_presets)) }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            for (size in presets) {
                DropdownMenuItem(
                    text = {
                        val direction = if (size.width == size.height) null
                            else stringResource(if (size.landscape) R.string.extension_landscape else R.string.extension_portrait)
                        val native = if (size == screen.oriented(size.landscape)) stringResource(R.string.extension_native) else null
                        Text(listOfNotNull("${size.width} × ${size.height}", direction, native).joinToString(" · "))
                    },
                    onClick = { open = false; onSelect(size) },
                )
            }
        }
    }
}

@Composable
internal fun ExtensionPositionPicker(
    position: ExtensionPosition,
    enabled: Boolean,
    modifier: Modifier = Modifier,
    onChange: (ExtensionPosition) -> Unit,
) {
    val fontScale = androidx.compose.ui.platform.LocalDensity.current.fontScale.coerceAtLeast(1f)
    BoxWithConstraints(modifier.fillMaxWidth()) {
        val columns = if (maxWidth >= 248.dp * fontScale) 4 else 2
        Column(Modifier.fillMaxWidth()) {
            Text(stringResource(R.string.extension_position), style = MaterialTheme.typography.labelLarge)
            for (row in ExtensionPosition.entries.chunked(columns)) {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    for (side in row) {
                        val label = when (side) {
                            ExtensionPosition.LEFT -> R.string.extension_left
                            ExtensionPosition.RIGHT -> R.string.extension_right
                            ExtensionPosition.ABOVE -> R.string.extension_above
                            ExtensionPosition.BELOW -> R.string.extension_below
                        }
                        ModeButton(position == side, enabled, { onChange(side) }, Modifier.weight(1f)) {
                            Text(stringResource(label), textAlign = androidx.compose.ui.text.style.TextAlign.Center)
                        }
                    }
                }
            }
        }
    }
}

/** 首页的连接方式：输满控制码时用的那种是实心的 */
@Composable
private fun ModeButton(
    primary: Boolean,
    enabled: Boolean,
    onClick: () -> Unit,
    modifier: Modifier,
    content: @Composable RowScope.() -> Unit,
) {
    val padding = PaddingValues(horizontal = 4.dp, vertical = 10.dp)
    val choice = modifier.semantics { selected = primary }
    if (primary) {
        Button(onClick = onClick, modifier = choice, enabled = enabled, contentPadding = padding, content = content)
    } else {
        OutlinedButton(onClick = onClick, modifier = choice, enabled = enabled, contentPadding = padding, content = content)
    }
}

@Composable
private fun ActiveSessionCard(
    name: String,
    os: String,
    onOpen: () -> Unit,
    onDisconnect: () -> Unit,
    status: String = stringResource(R.string.session_active),
    action: String = stringResource(R.string.disconnect),
) {
    Card(
        onClick = onOpen,
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 4.dp),
        shape = RoundedCornerShape(16.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.primaryContainer),
    ) {
        Row(Modifier.padding(start = 16.dp, end = 8.dp, top = 12.dp, bottom = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            OsAvatar(os, 40.dp)
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                Text(name, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(status, style = MaterialTheme.typography.bodySmall)
            }
            TextButton(onClick = onDisconnect) { Text(action) }
        }
    }
}

@Composable
private fun ServerProblemCard(text: String, onOpenSettings: () -> Unit) {
    Card(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 4.dp),
        shape = RoundedCornerShape(16.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer),
    ) {
        Row(Modifier.padding(start = 16.dp, end = 8.dp, top = 12.dp, bottom = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(
                text,
                color = MaterialTheme.colorScheme.onErrorContainer,
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.weight(1f),
            )
            TextButton(onClick = onOpenSettings) { Text(stringResource(R.string.open_settings)) }
        }
    }
}

@Composable
private fun EmptyDevices(onGoAssist: () -> Unit) {
    Column(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 32.dp, vertical = 32.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Icon(
            Icons.Outlined.DevicesOther,
            null,
            tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f),
            modifier = Modifier.size(48.dp),
        )
        Spacer(Modifier.height(12.dp))
        Text(
            stringResource(R.string.my_devices_empty),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(Modifier.height(16.dp))
        OutlinedButton(onClick = onGoAssist) {
            Text(stringResource(R.string.devices_empty_go_assist))
        }
    }
}

@Composable
private fun ServerPicker(
    settings: Settings,
    onSelectRelay: (String) -> Unit,
    onSelectLan: () -> Unit,
) {
    val isLan = settings.lanControl
    val current = settings.selectedRelay
    var open by remember { mutableStateOf(false) }
    Box {
        TextButton(onClick = { open = true }, modifier = Modifier.fillMaxWidth()) {
            Icon(Icons.Outlined.Dns, stringResource(R.string.server))
            Text(
                if (isLan) stringResource(R.string.lan_direct) else current.label,
                Modifier.weight(1f).padding(horizontal = 10.dp),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Icon(Icons.Outlined.ArrowDropDown, null)
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            DropdownMenuItem(
                modifier = Modifier.semantics { this.selected = isLan },
                text = { Text(stringResource(R.string.lan_direct)) },
                trailingIcon = { if (isLan) Icon(Icons.Outlined.Check, null) },
                onClick = { open = false; onSelectLan() },
            )
            HorizontalDivider()
            for (relay in settings.servers) {
                val selected = !isLan && relay.server == current.server
                DropdownMenuItem(
                    modifier = Modifier.semantics { this.selected = selected },
                    text = {
                        Column {
                            val label = if (relay.server == settings.server) stringResource(R.string.server_primary) else relay.label
                            Text(label)
                            if (label != relay.server) Text(relay.server, style = MaterialTheme.typography.bodySmall)
                        }
                    },
                    trailingIcon = { if (selected) Icon(Icons.Outlined.Check, null) },
                    onClick = { open = false; onSelectRelay(relay.server) },
                )
            }
        }
    }
}

/** 剪贴板里有没有文本（只看描述，不读内容：Android 12+ 读剪贴板会弹出提示） */
@Composable
private fun rememberClipHasText(): Boolean {
    val ctx = LocalContext.current
    val owner = LocalLifecycleOwner.current
    var has by remember { mutableStateOf(false) }
    DisposableEffect(owner) {
        val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        fun check() {
            has = runCatching {
                cm.hasPrimaryClip() && cm.primaryClipDescription?.let {
                    it.hasMimeType(ClipDescription.MIMETYPE_TEXT_PLAIN) || it.hasMimeType(ClipDescription.MIMETYPE_TEXT_HTML)
                } == true
            }.getOrDefault(false)
        }
        val listener = ClipboardManager.OnPrimaryClipChangedListener { check() }
        val obs = LifecycleEventObserver { _, e -> if (e == Lifecycle.Event.ON_RESUME) check() }
        owner.lifecycle.addObserver(obs)
        cm.addPrimaryClipChangedListener(listener)
        check()
        onDispose {
            owner.lifecycle.removeObserver(obs)
            cm.removePrimaryClipChangedListener(listener)
        }
    }
    return has
}
