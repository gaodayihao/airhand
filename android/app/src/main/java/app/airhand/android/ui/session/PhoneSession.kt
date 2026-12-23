package app.airhand.android.ui.session

import android.Manifest
import android.content.pm.PackageManager
import android.view.HapticFeedbackConstants
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.systemGestureExclusion
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.automirrored.outlined.KeyboardArrowRight
import androidx.compose.material.icons.outlined.ArrowDownward
import androidx.compose.material.icons.outlined.ArrowUpward
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.ContentPaste
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.DesktopWindows
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.Gesture
import androidx.compose.material.icons.outlined.GridView
import androidx.compose.material.icons.automirrored.outlined.HelpOutline
import androidx.compose.material.icons.outlined.HighQuality
import androidx.compose.material.icons.outlined.Keyboard
import androidx.compose.material.icons.outlined.KeyboardCommandKey
import androidx.compose.material.icons.outlined.KeyboardHide
import androidx.compose.material.icons.outlined.LinkOff
import androidx.compose.material.icons.outlined.LockOpen
import androidx.compose.material.icons.outlined.Mic
import androidx.compose.material.icons.outlined.Monitor
import androidx.compose.material.icons.outlined.Mouse
import androidx.compose.material.icons.outlined.Security
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material.icons.outlined.SportsEsports
import androidx.compose.material.icons.outlined.StayCurrentLandscape
import androidx.compose.material.icons.outlined.StayCurrentPortrait
import androidx.compose.material.icons.outlined.TouchApp
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material.icons.outlined.VisibilityOff
import androidx.compose.material.icons.automirrored.outlined.VolumeOff
import androidx.compose.material.icons.automirrored.outlined.VolumeUp
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.Badge
import androidx.compose.material3.Button
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.VerticalDivider
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.lerp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import app.airhand.android.AirhandApp
import app.airhand.android.R
import app.airhand.android.controller.RemoteSession
import app.airhand.android.ui.files.FileManagerScreen
import app.airhand.android.core.Code
import app.airhand.android.core.Codec
import app.airhand.android.core.ExtensionState
import app.airhand.android.core.GamepadSupport
import app.airhand.android.core.MicState
import app.airhand.android.core.OsKind
import app.airhand.android.core.PrivacyMode
import app.airhand.android.core.PrivacyPresets
import app.airhand.android.core.PrivacyState
import app.airhand.android.core.SystemAction
import app.airhand.android.data.DeviceThumbnails
import app.airhand.android.data.GameLayout
import app.airhand.android.data.Settings
import app.airhand.android.data.SavedShortcut
import app.airhand.android.data.ShortcutDefaults
import app.airhand.android.data.TouchMode
import app.airhand.android.data.VirtualMouse
import app.airhand.android.data.WheelMode
import app.airhand.android.ui.ConfirmDialog
import app.airhand.android.ui.Messages
import app.airhand.android.ui.OsAvatar
import app.airhand.android.ui.QualityControls
import app.airhand.android.ui.phone.ExtensionPositionPicker
import app.airhand.android.ui.phone.wheelModeDesc
import app.airhand.android.ui.phone.wheelModeName
import app.airhand.android.ui.screenResolution
import app.airhand.android.ui.snapPercent
import app.airhand.android.ui.theme.Brand
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.util.Locale
import kotlin.concurrent.thread
import kotlin.math.roundToInt

/** 手机上看到的操作方式：触控板 / 触屏 / 原生触屏（控制手机时只有触控板 / 触屏） */
private enum class UiMode { TRACKPAD, TOUCH, NATIVE_TOUCH }

private fun isMobileHost(os: OsKind) = os == OsKind.ANDROID || os == OsKind.IOS

/** 实际的手势方式：原生触屏与手机触屏在对方支持触摸时走多点触摸，不支持时回退 */
private fun gestureMode(m: UiMode, os: OsKind, touch: Boolean) = when {
    m == UiMode.TRACKPAD -> Gestures.Mode.TRACKPAD
    m == UiMode.NATIVE_TOUCH -> when {
        touch -> Gestures.Mode.MULTITOUCH
        isMobileHost(os) -> Gestures.Mode.PASSTHROUGH
        else -> Gestures.Mode.TOUCH
    }
    isMobileHost(os) -> if (touch) Gestures.Mode.MULTITOUCH else Gestures.Mode.PASSTHROUGH
    else -> Gestures.Mode.TOUCH
}

private fun initialMode(setting: TouchMode, os: OsKind, touch: Boolean) = when (setting) {
    TouchMode.TRACKPAD -> UiMode.TRACKPAD
    TouchMode.TOUCH -> UiMode.TOUCH
    TouchMode.NATIVE_TOUCH -> if (!isMobileHost(os) && touch) UiMode.NATIVE_TOUCH else UiMode.TOUCH
    TouchMode.AUTO -> if (isMobileHost(os)) UiMode.TOUCH else UiMode.TRACKPAD
}

private fun UiMode.toSetting() = when (this) {
    UiMode.TRACKPAD -> TouchMode.TRACKPAD
    UiMode.TOUCH -> TouchMode.TOUCH
    UiMode.NATIVE_TOUCH -> TouchMode.NATIVE_TOUCH
}

private enum class Page { MAIN, VIDEO, SECURITY, PRIVACY_MODE, PRIVACY_PRESET, PERIPHERALS, SHORTCUTS, HELP }

/**
 * 手机上的远程画面。
 *
 * 画面占满屏幕，只有一个可以拖动的小圆钮（点开是菜单），尽量不挡画面。
 * 打开键盘时上面多一排特殊键（Esc、Tab、Ctrl、方向键……）。画面不缩小：键盘上面放得下就挪到键盘上面，
 * 放不下（横屏、对方是竖着的手机）就跟着光标挪，光标所在的地方一直在键盘上面（[RemoteView.setKeyboardInset]）。
 * 控制手机时底部有返回 / 主页 / 最近任务三个键。第一次使用某种操作方式时先说明手势。
 * 控制电脑时可以在画面上叠一层游戏按键（菜单 → 屏幕按键，见 [GameControls]），编辑方案时盖上 [GameEditOverlay]。
 * 设置里打开状态信息时画面上方显示它（[StatsHud]）。
 * 横屏还是竖屏：默认跟着手机的方向，设置里关掉自动旋转则跟着对方画面走，菜单里都可以换
 * （[landscape] 是现在的方向，[onRotate] 换到另一个方向，见 [SessionActivity]）。
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun PhoneSession(
    session: RemoteSession,
    view: RemoteView,
    kb: KeyboardController,
    keyboardOpen: MutableState<Boolean>,
    landscape: Boolean,
    onRotate: () -> Unit,
    onExit: () -> Unit,
) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val settings by app.settings.flow.collectAsState()
    val video by session.videoSize.collectAsState()
    val cursor by session.cursor.collectAsState()
    val hello by session.hello.collectAsState()
    val hostOs by session.hostOs.collectAsState()
    val name by session.hostName.collectAsState()
    val notices by session.notices.collectAsState()
    val audioError by session.audioError.collectAsState()
    val mic by session.mic.status.collectAsState()
    val failedDecoder by session.decoderFailure.collectAsState()
    val quality by session.quality.collectAsState()
    val privacy by session.privacyState.collectAsState()
    val privacyDetail by session.privacyDetail.collectAsState()
    val extendedDisplay by session.extensionDisplay.collectAsState()
    val virtual by session.virtualDisplay.collectAsState()
    val extension = extendedDisplay?.state
    val phase by session.phase.collectAsState()
    val access by session.access.collectAsState()
    // 连上之后以对方报告的平台为准
    val os = hello?.platform?.takeIf { it != OsKind.UNKNOWN } ?: OsKind.of(hostOs)
    val touch = hello?.touch == true
    val actions = if (access.viewOnly) emptyList() else hello?.actions ?: emptyList()

    var mode by remember(os, touch) { mutableStateOf(initialMode(settings.touchMode, os, touch)) }
    var menu by remember { mutableStateOf(false) }
    var filesOpen by remember { mutableStateOf(false) }
    // 键盘换成了快捷键面板（控制电脑时）；关了键盘再打开是系统键盘
    var shortcutsOpen by remember { mutableStateOf(false) }
    LaunchedEffect(keyboardOpen.value) { if (!keyboardOpen.value) shortcutsOpen = false }
    var page by remember { mutableStateOf(Page.MAIN) }
    var confirmExit by remember { mutableStateOf(false) }
    var dismissed by remember { mutableStateOf(setOf<String>()) }
    // 防窥模式没能打开：菜单关着时也要让用户知道（关掉提示之后再失败一次时重新显示）
    LaunchedEffect(privacy) { if (privacy != PrivacyState.FAILED) dismissed = dismissed - PRIVACY_NOTICE }
    LaunchedEffect(failedDecoder) {
        if (failedDecoder == null) dismissed = dismissed.filterNot { it.startsWith("decoder:") }.toSet()
    }
    LaunchedEffect(extension) {
        if (extension == ExtensionState.ON) view.fit()
    }
    LaunchedEffect(phase, video) {
        if (phase == RemoteSession.Phase.Live && video != null) {
            delay(2500)
            view.captureThumbnail { bmp ->
                scope.launch(Dispatchers.IO) { DeviceThumbnails.save(ctx.applicationContext, session.code, bmp) }
            }
        }
    }
    virtual?.takeIf { it.editable && it.size.follow && phase == RemoteSession.Phase.Live }?.let { display ->
        val local = screenResolution().copy(follow = true)
        LaunchedEffect(display, local) {
            if (local.valid && local != display.size) {
                delay(250)
                session.configureVirtualDisplay(local, display.scale)
            }
        }
    }
    extendedDisplay?.takeIf { it.canRotate && it.size.follow && phase == RemoteSession.Phase.Live }?.let { display ->
        val screen = screenResolution()
        LaunchedEffect(display, screen) {
            if (screen.width != screen.height && display.size.landscape != screen.landscape) {
                delay(250)
                if (session.extension?.follow == true) session.orientExtension(screen.landscape)
            }
        }
    }
    val gm = gestureMode(mode, os, touch)
    val tipKey = if (gm == Gestures.Mode.MULTITOUCH && !isMobileHost(os)) "native_touch" else gm.name.lowercase()
    val showTips = !access.viewOnly && phase == RemoteSession.Phase.Live && video != null && tipKey !in settings.tipsSeen

    // 游戏按键：只在控制电脑时有（手机那边是触摸，没有键盘可按）
    val games by app.games.flow.collectAsState()
    val gameLayout = games.layoutFor(session.deviceId)
    val controlComputer = !access.viewOnly && os != OsKind.ANDROID && os != OsKind.IOS
    val gameOn = controlComputer && games.isOn(session.deviceId) && gameLayout != null
    val mouse = games.mouseFor(session.deviceId)
    var editor by remember { mutableStateOf<LayoutEditor?>(null) }
    LaunchedEffect(editor) { view.editor = editor }
    DisposableEffect(Unit) {
        onDispose {
            view.editor = null
            view.captureSuppressed = false
        }
    }

    val trackpadDragging by view.trackpadDragging.collectAsState()
    val displays by session.displays.collectAsState()
    val currentDisplay by session.currentDisplay.collectAsState()
    val mouseLock by session.mouseLock.collectAsState()
    val isLocked by session.isLocked.collectAsState()
    val hostKey by session.hostKeyFlow.collectAsState()
    var hasSavedCred by remember(hostKey) { mutableStateOf(!hostKey.isNullOrEmpty() && app.credentials.has(hostKey!!)) }
    var unlockDialogOpen by remember { mutableStateOf(false) }
    var unlockEditing by remember { mutableStateOf(false) }
    var unlocking by remember { mutableStateOf(false) }
    LaunchedEffect(isLocked) {
        if (!isLocked) {
            unlocking = false
            view.noteKeyboardInput()
        }
    }
    LaunchedEffect(isLocked, unlocking) {
        view.captureSuppressed = isLocked || unlocking
    }
    LaunchedEffect(unlocking) {
        if (unlocking) {
            delay(1500)
            unlocking = false
        }
    }
    var debugTouchpadLog by remember { mutableStateOf(view.debugTouchpadLog) }
    LaunchedEffect(debugTouchpadLog) { view.debugTouchpadLog = debugTouchpadLog }
    LaunchedEffect(video) { video?.let { view.setVideoSize(it.first, it.second) } }
    LaunchedEffect(cursor, extension, settings.localCursor) {
        // 扩展屏里始终带着电脑的真实指针。手机不再叠加上次触摸位置的指针，外接鼠标的系统指针也仍然隐藏。
        val extended = extension == ExtensionState.ON
        view.localCursor = !extended && settings.localCursor
        view.setCursor(if (extended) cursor.copy(inFrame = true) else cursor)
    }
    LaunchedEffect(mouseLock) { view.mouseLock = mouseLock }
    LaunchedEffect(settings.reverseWheel, settings.wheelSpeed, settings.wheelMode, settings.smoothWheel) {
        view.setWheel(settings.reverseWheel, settings.wheelSpeed, settings.wheelMode, settings.smoothWheel)
    }
    LaunchedEffect(settings.touchScrollSpeed, settings.touchScrollFling) {
        view.setTouchScroll(settings.touchScrollSpeed, settings.touchScrollFling)
    }
    // 相对移动按对方屏幕的像素换算
    LaunchedEffect(displays, currentDisplay) {
        displays.firstOrNull { it.index == currentDisplay }?.let { view.setRemoteSize(it.width, it.height) }
    }
    var lastDisplay by remember { mutableStateOf(currentDisplay) }
    LaunchedEffect(currentDisplay) {
        if (currentDisplay != lastDisplay) {
            lastDisplay = currentDisplay
            view.centerCursor()
        }
    }
    LaunchedEffect(gm, os, access.viewOnly) {
        view.interactive = !access.viewOnly
        if (access.viewOnly) {
            keyboardOpen.value = false
            filesOpen = false
            editor = null
        }
        view.gestures.cancel()
        view.gestures.mode = gm
        view.gestures.multitouchRipple = isMobileHost(os)
        view.showCursor = !access.viewOnly && (gm == Gestures.Mode.TRACKPAD || gm == Gestures.Mode.TOUCH)
    }

    // 键盘：按钮 / 三指点击打开；用系统的返回收起时同步状态。
    // 控制电脑时特殊键那一排上有“快捷键”：把系统键盘换成快捷键面板，再点换回来
    val imeVisible = WindowInsets.isImeVisible
    var imeWasVisible by remember { mutableStateOf(false) }
    val hasShortcuts = ShortcutDefaults.supports(os)
    val shortcutPanel = hasShortcuts && keyboardOpen.value && shortcutsOpen
    LaunchedEffect(keyboardOpen.value, shortcutPanel) {
        if (keyboardOpen.value && !shortcutPanel) view.showKeyboard() else view.hideKeyboard()
    }
    LaunchedEffect(imeVisible) {
        // 换成快捷键面板时系统键盘是我们收起来的，不算关键盘
        if (imeWasVisible && !imeVisible && !shortcutPanel) keyboardOpen.value = false
        imeWasVisible = imeVisible
    }
    // 特殊键那一排：控制电脑时键盘一打开就有（换成快捷键面板、接着实体键盘没弹出系统键盘时也在），控制手机时跟着系统键盘
    val inputBar = !access.viewOnly && (if (hasShortcuts) keyboardOpen.value else imeVisible)

    BackHandler(enabled = !menu && editor == null) { confirmExit = true }
    // 系统键盘没弹出来（快捷键面板、实体键盘）时返回键关掉键盘；弹出来时返回键是系统键盘自己收
    BackHandler(enabled = inputBar && !imeVisible && !menu && editor == null) { keyboardOpen.value = false }

    val imeBottom = WindowInsets.ime.asPaddingValues().calculateBottomPadding()
    val keyRow = if (landscape) 36.dp else 44.dp
    // 快捷键面板和刚才的系统键盘一样高，换的时候画面不跳；这个方向上还没弹出过系统键盘时用个差不多的高度
    var imeHeight by remember(landscape) { mutableStateOf(0.dp) }
    LaunchedEffect(imeBottom) { if (imeVisible && imeBottom > imeHeight) imeHeight = imeBottom }
    val panelHeight = if (imeHeight >= 120.dp) imeHeight else if (landscape) 180.dp else 260.dp
    val keysBar = when {
        shortcutPanel -> keyRow + panelHeight
        inputBar -> keyRow
        else -> 0.dp
    }
    // 特殊键下面是系统键盘；快捷键面板时它们在最下面
    val barBottom = if (shortcutPanel) 0.dp else imeBottom
    val navActions = listOf(SystemAction.BACK, SystemAction.HOME, SystemAction.RECENTS).filter { it in actions }
    val navBar = if (navActions.isNotEmpty() && settings.navKeys && !inputBar) 48.dp else 0.dp
    // 画面不跟着键盘缩小：键盘和特殊键挡着多高告诉 RemoteView，它把画面（放不下时是光标所在的地方）挪到键盘上面
    val density = LocalDensity.current
    val imeInsetPx = if (inputBar) with(density) { (barBottom + keysBar).toPx() } else 0f
    LaunchedEffect(imeInsetPx, landscape) { view.setKeyboardInset(imeInsetPx) }

    Box(Modifier.fillMaxSize().background(Color.Black)) {
        AndroidView(
            factory = { view },
            modifier = Modifier
                .fillMaxSize()
                .padding(bottom = navBar),
        )

        val covered = SessionStatus(session, big = false, onExit = onExit)
        LaunchedEffect(menu, filesOpen, covered, phase) {
            view.overlayOpen = menu || filesOpen || covered || phase != RemoteSession.Phase.Live
        }
        DisposableEffect(view) {
            onDispose { view.overlayOpen = false }
        }

        // 游戏按键：连上了、没盖住、没开键盘（键盘会挡住）、没在编辑时才显示；收起、换方案都先松开按着的键
        val live = phase == RemoteSession.Phase.Live && video != null
        val showControls = controlComputer && live && !covered && !inputBar && editor == null
        val showGame = showControls && gameOn
        val showGameTips = showGame && GAME_TIPS !in settings.tipsSeen
        if (hasShortcuts && controlComputer && live && !covered && !menu && !filesOpen && !confirmExit &&
            !unlockDialogOpen && editor == null && !showTips && !showGameTips) {
            CaptureSystemShortcuts(session, view)
        }
        val shownMouse = mouse.takeIf { showControls && it.enabled }
        LaunchedEffect(showGame, gameLayout, shownMouse) { view.setGame(if (showGame) gameLayout else null, shownMouse) }
        // 画面上的手柄：只是收起时放回原位、不拔掉（游戏不会以为手柄断开了）；关掉游戏按键、换成没有手柄的方案时拔掉
        val padLayout = gameOn && gameLayout.usesPad
        LaunchedEffect(padLayout) { if (!padLayout) view.screenPadGone() }

        AnimatedVisibility(
            visible = trackpadDragging && !covered && editor == null,
            enter = fadeIn(tween(120)),
            exit = fadeOut(tween(150)),
            modifier = Modifier
                .align(Alignment.TopStart)
                .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Start))
                .padding(top = 10.dp, start = 12.dp),
        ) {
            Box(
                Modifier
                    .clip(RoundedCornerShape(8.dp))
                    .background(Color.Black.copy(alpha = 0.65f))
                    .border(1.dp, Color.White.copy(alpha = 0.22f), RoundedCornerShape(8.dp))
                    .padding(horizontal = 10.dp, vertical = 5.dp),
            ) {
                Text(
                    stringResource(R.string.dragging_indicator),
                    color = Color.White,
                    fontSize = 12.sp,
                    fontWeight = FontWeight.Medium,
                )
            }
        }

        // 被控端的提示（采集失败、不能操作……）和本机的问题
        val messages = notices.entries.filter { it.key !in dismissed }.mapNotNull {
            val n = if (access.viewOnly) Messages.forViewer(it.value) ?: return@mapNotNull null else it.value
            it.key to Messages.notice(ctx, n, os)
        } +
            listOfNotNull(
                if (access.viewOnly && live) "viewOnly" to stringResource(
                    if (access.locked == true) R.string.view_only_locked else R.string.view_only,
                ) else null,
                audioError?.let { "localAudio" to ctx.getString(R.string.audio_playback_failed, it) },
                mic.failure?.let { "localMic" to Messages.micHint(ctx, mic) },
                failedDecoder?.let {
                    "decoder:${it.wire}" to if (it == quality.codec) ctx.getString(R.string.decoder_failed, it.label)
                    else ctx.getString(R.string.decoder_fallback, it.label, quality.codec.label)
                },
                (PRIVACY_NOTICE to ctx.getString(R.string.privacy_failed, privacyDetail ?: "—")).takeIf { privacy == PrivacyState.FAILED },
            ).filter { it.first !in dismissed }
        if (editor == null) {
            Column(
                Modifier
                    .align(Alignment.TopCenter)
                    .windowInsetsPadding(WindowInsets.safeDrawing)
                    .padding(top = 6.dp, start = 12.dp, end = 12.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                // 收起侧栏后也能看到正在使用麦克风，点一下就能关闭。
                if (mic.enabled && !covered) {
                    IconButton(onClick = { session.mic.stop() }) {
                        Icon(
                            Icons.Outlined.Mic,
                            stringResource(R.string.mic_stop),
                            Modifier.size(32.dp).background(Color.Black.copy(alpha = 0.8f), RoundedCornerShape(50)).padding(5.dp),
                            tint = if (mic.live) Brand.good else Color.White,
                        )
                    }
                }
                // 横屏开着键盘时不显示状态信息：本来就没剩多高了
                if (settings.showStats && !covered && !(inputBar && landscape)) StatsHud(session)
                val showUnlock = live && isLocked && !access.viewOnly && !hostKey.isNullOrEmpty() && !covered
                if (showUnlock) {
                    UnlockPill(
                        hasSaved = hasSavedCred,
                        unlocking = unlocking,
                        onPrimaryClick = {
                            if (!hasSavedCred) {
                                unlockEditing = false
                                unlockDialogOpen = true
                            } else if (!unlocking) {
                                val pwd = app.credentials.get(hostKey!!)
                                if (pwd != null) {
                                    unlocking = true
                                    session.unlock(pwd)
                                } else {
                                    hasSavedCred = false
                                    unlockEditing = false
                                    unlockDialogOpen = true
                                }
                            }
                        },
                        onEditClick = {
                            unlockEditing = true
                            unlockDialogOpen = true
                        },
                    )
                }
                messages.forEach { (key, text) ->
                    Box(Modifier.padding(horizontal = 44.dp)) {
                        NoticePill(text) { dismissed = dismissed + key }
                    }
                }
            }
        }

        // 组字中的文字（拼音等），显示在特殊键上方
        if (imeVisible && kb.composing.isNotEmpty()) {
            Surface(
                shape = RoundedCornerShape(10.dp),
                color = Color.Black.copy(alpha = 0.8f),
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .padding(bottom = imeBottom + keysBar + 8.dp),
            ) {
                Text(kb.composing, color = Color.White, modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp), fontSize = 18.sp)
            }
        }

        if (inputBar) {
            KeysBar(
                kb,
                os,
                compact = landscape,
                shortcuts = shortcutPanel,
                onShortcuts = if (hasShortcuts) ({ shortcutsOpen = !shortcutsOpen }) else null,
                onHide = { keyboardOpen.value = false },
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .padding(bottom = barBottom)
                    .height(keysBar),
            )
        } else if (navBar > 0.dp) {
            AndroidNavBar(
                navActions,
                { session.system(it) },
                Modifier
                    .align(Alignment.BottomCenter)
                    .height(navBar),
            )
        }

        if (!covered && editor == null) {
            MenuHandle(
                bottomInset = barBottom + keysBar + navBar,
                keepOpen = menu || showTips || showGameTips,
                doubleTapKeyboard = !access.viewOnly && settings.doubleTapKeyboard,
                savedX = settings.menuHandleX,
                savedY = settings.menuHandleY,
                onPositionChanged = { nx, ny ->
                    app.updateSettings { it.copy(menuHandleX = nx, menuHandleY = ny) }
                },
                onClick = {
                    page = Page.MAIN
                    menu = true
                },
                onDoubleTap = { keyboardOpen.value = !keyboardOpen.value },
            )
        }

        if (showTips && !covered) {
            GestureTips(gm, os, onDone = {
                app.updateSettings { it.copy(tipsSeen = it.tipsSeen + tipKey) }
            })
        } else if (showGameTips) {
            // 第一次打开游戏按键：说明怎么按、空白处怎么转视角、在哪里改
            GameTips(onDone = {
                app.updateSettings { it.copy(tipsSeen = it.tipsSeen + GAME_TIPS) }
            })
        }

        editor?.let { ed ->
            GameEditOverlay(
                ed,
                onCancel = { editor = null },
                onDone = {
                    app.games.save(ed.layout)
                    editor = null
                },
            )
        }
    }

    SessionDrawerOverlay(
        open = menu,
        page = page,
        landscape = landscape,
        session = session,
        name = name,
        os = os,
        gm = gm,
        touch = touch,
        mode = mode,
        gameOn = gameOn,
        mouse = mouse,
        settings = settings,
        actions = actions,
        debugTouchpadLog = debugTouchpadLog,
        onDebugTouchpadLog = { debugTouchpadLog = it },
        onMode = { m ->
            mode = m
            app.updateSettings { it.copy(touchMode = m.toSetting()) }
        },
        onToggleGameKeys = {
            app.games.setDevice(session.deviceId, on = !gameOn, layout = gameLayout?.id)
        },
        onEditGameLayout = { l ->
            menu = false
            keyboardOpen.value = false
            app.games.setDevice(session.deviceId, on = true, layout = l.id)
            editor = view.newEditor(l)
        },
        onUpdateSettings = { update -> app.updateSettings(update) },
        onFit = if (view.zoomed) ({ view.fit(); menu = false }) else null,
        onRotate = {
            menu = false
            onRotate()
        },
        onKeyboard = {
            menu = false
            keyboardOpen.value = true
        },
        onFiles = {
            menu = false
            filesOpen = true
        },
        onDesktop = {
            menu = false
            if (isMobileHost(os)) session.system(SystemAction.HOME)
            else if (os == OsKind.MAC) kb.chord(listOf("F11"))
            else kb.chord(listOf("MetaLeft", "KeyD"))
        },
        onWindows = {
            menu = false
            if (isMobileHost(os)) session.system(SystemAction.RECENTS)
            else if (os == OsKind.MAC) kb.chord(listOf("ControlLeft", "ArrowUp"))
            else kb.chord(listOf("MetaLeft", "Tab"))
        },
        onSendCombo = { codes ->
            kb.chord(codes)
            menu = false
        },
        onSendAction = { a ->
            session.system(a)
            menu = false
        },
        onPage = { page = it },
        onClose = { menu = false },
        onDisconnect = {
            menu = false
            confirmExit = true
        },
    )

    if (unlockDialogOpen && !hostKey.isNullOrEmpty()) {
        UnlockPasswordDialog(
            editing = unlockEditing,
            locked = isLocked,
            onDismiss = { unlockDialogOpen = false },
            onSave = { pwd ->
                val key = hostKey!!
                app.credentials.save(key, pwd)
                hasSavedCred = true
                unlockDialogOpen = false
                if (isLocked) {
                    unlocking = true
                    session.unlock(pwd)
                }
            },
            onClear = {
                app.credentials.clear(hostKey!!)
                hasSavedCred = false
                unlockDialogOpen = false
            },
        )
    }

    if (confirmExit) {
        ConfirmDialog(
            title = stringResource(R.string.disconnect_title),
            text = stringResource(R.string.disconnect_text, name.ifBlank { Code.format(session.code) }),
            confirm = stringResource(R.string.disconnect),
            destructive = true,
            onDismiss = { confirmExit = false },
            onConfirm = {
                confirmExit = false
                view.captureThumbnail { bmp ->
                    thread(isDaemon = true) { DeviceThumbnails.save(ctx.applicationContext, session.code, bmp) }
                }
                onExit()
            },
        )
    }

    if (filesOpen) {
        Dialog(
            onDismissRequest = { filesOpen = false },
            properties = DialogProperties(
                usePlatformDefaultWidth = false,
                decorFitsSystemWindows = false,
            ),
        ) {
            Surface(Modifier.fillMaxSize()) {
                FileManagerScreen(
                    controller = session.fileManager,
                    deviceTitle = name.ifBlank { Code.format(session.code) },
                    onClose = { filesOpen = false },
                )
            }
        }
    }
}

/** 看过游戏按键的说明（Settings.tipsSeen） */
private const val GAME_TIPS = "game"

/** 画面上方“防窥模式没能打开”的提示（关掉了就记在 dismissed 里） */
private const val PRIVACY_NOTICE = "privacy"

// ───────────────────────────── 浮动圆钮 ─────────────────────────────

/** 松手贴到最近的左 / 右边缘，闲置后收成一条线。线和圆钮共用同一套单击、双击、拖动手势。 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun MenuHandle(
    bottomInset: androidx.compose.ui.unit.Dp,
    keepOpen: Boolean,
    doubleTapKeyboard: Boolean,
    savedX: Float,
    savedY: Float,
    onPositionChanged: (Float, Float) -> Unit,
    onClick: () -> Unit,
    onDoubleTap: () -> Unit,
) {
    val density = LocalDensity.current
    val currentClick by rememberUpdatedState(onClick)
    val currentDoubleTap by rememberUpdatedState(onDoubleTap)
    val currentOnPositionChanged by rememberUpdatedState(onPositionChanged)
    var right by remember(savedX) { mutableStateOf(savedX >= 0.5f) }
    var fy by remember(savedY) { mutableFloatStateOf(savedY.coerceIn(0f, 1f)) }
    val interaction = remember { MutableInteractionSource() }
    val hovered by interaction.collectIsHoveredAsState()
    val pressed by interaction.collectIsPressedAsState()
    val focused by interaction.collectIsFocusedAsState()
    val size = 48.dp
    BoxWithConstraints(
        Modifier
            .fillMaxSize()
            // safeDrawing 已包含输入法高度，和键盘上方的按键栏取并集，横屏时不重复扣掉键盘。
            .windowInsetsPadding(WindowInsets.safeDrawing.union(WindowInsets(bottom = bottomInset))),
    ) {
        val maxX = with(density) { (maxWidth - size).toPx().coerceAtLeast(0f) }
        val maxY = with(density) { (maxHeight - size).toPx().coerceAtLeast(0f) }
        val margin = ((maxWidth - size) / 2).coerceIn(0.dp, 8.dp)
        val restX = with(density) { if (right) maxX - margin.toPx() else margin.toPx() }
        val rest = Offset(restX, fy * maxY)
        var drag by remember(maxX, maxY) { mutableStateOf<Offset?>(null) }
        val busy = keepOpen || hovered || pressed || focused || drag != null
        var collapsed by remember { mutableStateOf(false) }
        LaunchedEffect(busy) {
            collapsed = false
            if (!busy) {
                delay(1800)
                collapsed = true
            }
        }
        val reveal by animateFloatAsState(if (collapsed) 0f else 1f, tween(160), label = "menu")
        val progress = if (drag == null) reveal else 1f
        val width = lerp(4.dp, size, progress)
        // 展开时热区一直延伸到边缘，否则指针停在细线上会反复触发展开和收起。
        val gap = if (drag == null) margin * progress else 0.dp
        val hitWidth = maxOf(24.dp, width + gap)
        val x = if (right) with(density) { (maxWidth - hitWidth).toPx() } else 0f
        Box(
            Modifier
                .offset { IntOffset((drag?.x ?: x).roundToInt(), (drag?.y ?: rest.y).roundToInt()) }
                .size(hitWidth, size)
                .systemGestureExclusion()
                .pointerInput(maxX, maxY, rest) {
                    detectDragGestures(
                        onDragStart = { drag = rest },
                        onDragEnd = {
                            val pos = drag ?: return@detectDragGestures
                            val nextRight = pos.x >= maxX / 2
                            val nextFy = if (maxY > 0f) (pos.y / maxY).coerceIn(0f, 1f) else fy
                            right = nextRight
                            fy = nextFy
                            drag = null
                            currentOnPositionChanged(if (nextRight) 1f else 0f, nextFy)
                        },
                        onDragCancel = { drag = null },
                    ) { change, amount ->
                        change.consume()
                        val pos = (drag ?: rest) + amount
                        drag = Offset(pos.x.coerceIn(0f, maxX), pos.y.coerceIn(0f, maxY))
                    }
                }
                .combinedClickable(
                    interactionSource = interaction, indication = null, role = Role.Button,
                    onClick = { currentClick() },
                    onDoubleClick = if (doubleTapKeyboard) ({ currentDoubleTap() }) else null,
                ),
            contentAlignment = if (right) Alignment.CenterEnd else Alignment.CenterStart,
        ) {
            Box(
                Modifier.offset(x = if (right) -gap else gap)
                    .size(width, size)
                    .alpha(if (pressed || drag != null || focused) 1f else 0.72f)
                    .clip(CircleShape)
                    .background(Color.Black.copy(alpha = 0.55f))
                    .border(1.dp, Color.White.copy(alpha = 0.25f), CircleShape),
                contentAlignment = Alignment.Center,
            ) {
                Box(Modifier.size(30.dp, lerp(40.dp, 30.dp, progress)).clip(RoundedCornerShape(8.dp)).background(Brand.gradient)) {
                    androidx.compose.foundation.Image(
                        painterResource(R.drawable.ic_launcher_foreground), stringResource(R.string.menu),
                        Modifier.fillMaxSize(), alpha = progress,
                    )
                }
            }
        }
    }
}

// ───────────────────────────── 画面上方的状态信息 ─────────────────────────────

/**
 * 远程画面上方的状态信息（设置里打开）：走的路、编码格式、帧率、分辨率、码率、解码器、解码耗时、延迟、抖动、卡顿帧；
 * 还不知道的是 "--"。会话的状态自己取：每秒、每半秒都在变，放在 [PhoneSession] 里取的话整个画面跟着重组（关着也一样）。
 * 没有接着点击的东西，按在上面照样落到下面的画面上。
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun StatsHud(session: RemoteSession) {
    val stats by session.stats.collectAsState()
    val encoder by session.encoder.collectAsState()
    val decoder by session.decoderStats.collectAsState()
    val video by session.videoSize.collectAsState()
    val st = stats
    val dec = decoder
    val none = "--"
    val (w, h) = video ?: st?.takeIf { it.width > 0 }?.let { it.width to it.height } ?: (0 to 0)
    val link = st?.let { stringResource(if (it.direct) R.string.hud_path_direct else R.string.hud_path_relayed) } ?: none
    val codec = (dec?.codec ?: encoder?.codec)?.label ?: none
    val fps = st?.let { "%.1f fps".format(Locale.US, it.fps) } ?: none
    val resolution = if (w > 0) "$w×$h" else none
    val bitrate = st?.kbps?.takeIf { it > 0f }?.let {
        if (it >= 1000f) "%.1f Mbps".format(Locale.US, it / 1000f) else "${it.roundToInt()} kbps"
    } ?: none
    val hardware = dec?.let { stringResource(if (it.hardware) R.string.hud_decoder_hw else R.string.hud_decoder_sw) } ?: none
    val decodeTime = dec?.decodeMs?.let { "%.1f ms".format(Locale.US, it) } ?: none
    val rtt = st?.rttMs?.let { "${it.roundToInt()} ms" } ?: none
    val jitter = st?.jitterMs?.let { "%.1f ms".format(Locale.US, it) } ?: none
    val stall = st?.let { "%.1f%%".format(Locale.US, it.stallPct) } ?: none

    Box(
        Modifier
            .widthIn(max = 680.dp)
            .clip(RoundedCornerShape(10.dp))
            .background(Color.Black.copy(alpha = 0.65f))
            .border(1.dp, Color.White.copy(alpha = 0.22f), RoundedCornerShape(10.dp))
            .padding(horizontal = 12.dp, vertical = 7.dp),
    ) {
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            HudItem(stringResource(R.string.hud_connection), link)
            HudItem(stringResource(R.string.hud_codec), codec)
            HudItem(stringResource(R.string.hud_fps), fps)
            HudItem(stringResource(R.string.hud_resolution), resolution)
            HudItem(stringResource(R.string.hud_bitrate), bitrate)
            HudItem(stringResource(R.string.hud_decoder), hardware)
            HudItem(stringResource(R.string.hud_decode_time), decodeTime)
            HudItem(stringResource(R.string.hud_rtt), rtt)
            HudItem(stringResource(R.string.hud_jitter), jitter)
            HudItem(stringResource(R.string.hud_stall), stall)
        }
    }
}

@Composable
private fun HudItem(label: String, value: String) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(
            "$label: ",
            color = Color.White.copy(alpha = 0.7f),
            fontSize = 11.sp,
            lineHeight = 14.sp,
            maxLines = 1,
        )
        Text(
            value,
            color = Color.White,
            fontSize = 11.sp,
            lineHeight = 14.sp,
            fontWeight = FontWeight.SemiBold,
            style = MaterialTheme.typography.labelSmall.copy(fontFeatureSettings = "tnum"),
            maxLines = 1,
        )
    }
}

// ───────────────────────────── 右侧边滑出菜单 ─────────────────────────────

private val DrawerDarkColors = darkColorScheme(
    primary = Brand.accent,
    onPrimary = Color.White,
    primaryContainer = Color(0xFF26305E),
    onPrimaryContainer = Color(0xFFDDE1FF),
    background = Color(0xFF14171F),
    onBackground = Color(0xFFF3F5FA),
    surface = Color(0xFF181B22),
    onSurface = Color(0xFFF3F5FA),
    onSurfaceVariant = Color(0xFFB4BCD0),
    surfaceContainer = Color(0xFF1E222B),
    surfaceContainerHigh = Color(0xFF252A36),
    surfaceContainerHighest = Color(0xFF2F3545),
    outline = Color(0xFF454C60),
    outlineVariant = Color(0xFF2C3140),
    error = Brand.bad,
    errorContainer = Color(0xFF4A1A22),
    onErrorContainer = Color(0xFFFFDADC),
)

@Composable
private fun SessionDrawerOverlay(
    open: Boolean,
    page: Page,
    landscape: Boolean,
    session: RemoteSession,
    name: String,
    os: OsKind,
    gm: Gestures.Mode,
    touch: Boolean,
    mode: UiMode,
    gameOn: Boolean,
    mouse: VirtualMouse,
    settings: Settings,
    actions: List<SystemAction>,
    debugTouchpadLog: Boolean,
    onDebugTouchpadLog: (Boolean) -> Unit,
    onMode: (UiMode) -> Unit,
    onToggleGameKeys: () -> Unit,
    onEditGameLayout: (GameLayout) -> Unit,
    onUpdateSettings: ((Settings) -> Settings) -> Unit,
    onFit: (() -> Unit)?,
    onRotate: () -> Unit,
    onKeyboard: () -> Unit,
    onFiles: () -> Unit,
    onDesktop: () -> Unit,
    onWindows: () -> Unit,
    onSendCombo: (List<String>) -> Unit,
    onSendAction: (SystemAction) -> Unit,
    onPage: (Page) -> Unit,
    onClose: () -> Unit,
    onDisconnect: () -> Unit,
) {
    BackHandler(enabled = open) {
        if (page != Page.MAIN) {
            onPage(
                when (page) {
                    Page.PRIVACY_PRESET -> Page.PRIVACY_MODE
                    Page.PRIVACY_MODE -> Page.SECURITY
                    else -> Page.MAIN
                },
            )
        } else {
            onClose()
        }
    }

    MaterialTheme(colorScheme = DrawerDarkColors) {
        CompositionLocalProvider(LocalContentColor provides DrawerDarkColors.onSurface) {
            BoxWithConstraints(Modifier.fillMaxSize()) {
            val railWidth = 56.dp
            val panelWidth = if (landscape) {
                336.dp.coerceAtMost((maxWidth - railWidth - 24.dp).coerceAtLeast(240.dp))
            } else {
                (maxWidth - railWidth - 28.dp).coerceIn(240.dp, 336.dp)
            }

            AnimatedVisibility(
                visible = open,
                enter = fadeIn(tween(180)),
                exit = fadeOut(tween(160)),
            ) {
                Box(
                    Modifier
                        .fillMaxSize()
                        .background(Color.Black.copy(alpha = 0.36f))
                        .clickable(
                            interactionSource = remember { MutableInteractionSource() },
                            indication = null,
                            onClick = onClose,
                        ),
                )
            }

            AnimatedVisibility(
                visible = open,
                enter = slideInHorizontally(tween(220)) { it },
                exit = slideOutHorizontally(tween(180)) { it },
                modifier = Modifier.align(Alignment.CenterEnd),
            ) {
                val menuScroll = rememberScrollState()
                LaunchedEffect(page) { menuScroll.scrollTo(0) }
                Row(
                    Modifier
                        .fillMaxHeight()
                        .clickable(
                            interactionSource = remember { MutableInteractionSource() },
                            indication = null,
                            onClick = {},
                        ),
                ) {
                    Column(
                        Modifier
                            .width(panelWidth)
                            .fillMaxHeight()
                            .background(Color(0xEE181B22))
                            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Vertical))
                            .verticalScroll(menuScroll)
                            .padding(bottom = 20.dp),
                    ) {
                        when (page) {
                            Page.MAIN -> MainMenu(
                                session = session,
                                name = name,
                                os = os,
                                touch = touch,
                                landscape = landscape,
                                gameOn = gameOn,
                                mode = mode,
                                onMode = onMode,
                                onToggleGameKeys = onToggleGameKeys,
                                onFit = onFit,
                                onRotate = onRotate,
                                onFiles = onFiles,
                                onPage = onPage,
                                onClose = onClose,
                                onDisconnect = onDisconnect,
                            )
                            Page.VIDEO -> SubPage(stringResource(R.string.menu_display_quality), { onPage(Page.MAIN) }, onClose) {
                                VideoCategoryPage(
                                    session = session,
                                    settings = settings,
                                    onUpdate = onUpdateSettings,
                                    onDisplaySelected = onClose,
                                )
                            }
                            Page.SECURITY -> SubPage(stringResource(R.string.menu_security_privacy), { onPage(Page.MAIN) }, onClose) {
                                SecurityCategoryPage(
                                    session = session,
                                    settings = settings,
                                    onAutoPrivacy = { on -> onUpdateSettings { it.copy(autoPrivacy = on) } },
                                    onOpenPrivacyMode = { onPage(Page.PRIVACY_MODE) },
                                )
                                SecurityCard {
                                    ClipboardActions(session, onDone = onClose)
                                }
                            }
                            Page.PRIVACY_MODE -> SubPage(stringResource(R.string.security_privacy_mode), { onPage(Page.SECURITY) }, onClose) {
                                PrivacyModePage(
                                    session = session,
                                    settings = settings,
                                    onOpenPresets = { onPage(Page.PRIVACY_PRESET) },
                                )
                            }
                            Page.PRIVACY_PRESET -> SubPage(stringResource(R.string.security_privacy_presets), { onPage(Page.PRIVACY_MODE) }, onClose) {
                                PrivacyPresetPage(
                                    session = session,
                                    settings = settings,
                                    landscape = landscape,
                                )
                            }
                            Page.PERIPHERALS -> SubPage(stringResource(R.string.menu_peripherals_input), { onPage(Page.MAIN) }, onClose) {
                                PeripheralsCategoryPage(
                                    session = session,
                                    os = os,
                                    settings = settings,
                                    mouse = mouse,
                                    debugTouchpadLog = debugTouchpadLog,
                                    onDebugTouchpadLog = onDebugTouchpadLog,
                                    onUpdate = onUpdateSettings,
                                    onEditGameLayout = onEditGameLayout,
                                    onClose = onClose,
                                )
                            }
                            Page.SHORTCUTS -> SubPage(stringResource(R.string.menu_system_shortcuts), { onPage(Page.MAIN) }, onClose) {
                                if (actions.isNotEmpty()) {
                                    SystemActions(actions, onSendAction)
                                } else {
                                    if (ShortcutDefaults.supports(os)) ShortcutCaptureRow(session)
                                    if (os == OsKind.MAC) SwapCtrlCommand(session)
                                    Shortcuts(os, onSendCombo)
                                }
                            }
                            Page.HELP -> SubPage(stringResource(R.string.menu_help), { onPage(Page.MAIN) }, onClose) {
                                GestureHelp(gm, os)
                            }
                        }
                    }

                    VerticalDivider(color = Color(0xFF2C3140), thickness = 1.dp)

                    QuickRail(
                        session = session,
                        railWidth = railWidth,
                        onOps = { onPage(Page.MAIN) },
                        onKeyboard = onKeyboard,
                        onFiles = onFiles,
                        onDesktop = onDesktop,
                        onWindows = onWindows,
                    )
                }
            }
        }
        }
    }
}

@Composable
private fun QuickRail(
    session: RemoteSession,
    railWidth: androidx.compose.ui.unit.Dp,
    onOps: () -> Unit,
    onKeyboard: () -> Unit,
    onFiles: () -> Unit,
    onDesktop: () -> Unit,
    onWindows: () -> Unit,
) {
    val displays by session.displays.collectAsState()
    val currentDisplay by session.currentDisplay.collectAsState()
    val activeFileJobs by session.fileManager.activeJobCount.collectAsState()
    val access by session.access.collectAsState()
    val canSwitchDisplay = displays.size > 1 && session.extension == null
    val view = LocalView.current
    val ctx = LocalContext.current
    val density = LocalDensity.current
    val swipeThresholdPx = with(density) { 48.dp.toPx() }

    fun cycleDisplay(step: Int) {
        if (!canSwitchDisplay) return
        val curIdx = displays.indexOfFirst { it.index == currentDisplay }.coerceAtLeast(0)
        val nextIdx = (curIdx + step + displays.size) % displays.size
        val next = displays[nextIdx]
        session.selectDisplay(next.index)
        view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
        Toast.makeText(ctx, ctx.getString(R.string.rail_display_switched, next.index + 1), Toast.LENGTH_SHORT).show()
    }

    val dragModifier = if (canSwitchDisplay) {
        Modifier.pointerInput(displays, currentDisplay) {
            var dragY = 0f
            var switched = false
            detectVerticalDragGestures(
                onDragStart = {
                    dragY = 0f
                    switched = false
                },
                onDragCancel = {
                    dragY = 0f
                    switched = false
                },
                onVerticalDrag = { _, dragAmount ->
                    dragY += dragAmount
                    if (!switched && dragY <= -swipeThresholdPx) {
                        switched = true
                        cycleDisplay(1)
                    } else if (!switched && dragY >= swipeThresholdPx) {
                        switched = true
                        cycleDisplay(-1)
                    }
                },
            )
        }
    } else Modifier

    Column(
        Modifier
            .fillMaxHeight()
            .background(Color(0xF512151B))
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Vertical + WindowInsetsSides.End))
            .width(railWidth)
            .then(dragModifier)
            .padding(vertical = 8.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterVertically),
    ) {
        RailButton(Icons.Outlined.Tune, stringResource(R.string.rail_ops), active = true, onClick = onOps)
        if (!access.viewOnly) {
            RailButton(Icons.Outlined.Keyboard, stringResource(R.string.rail_keyboard), onClick = onKeyboard)
            RailButton(
                Icons.Outlined.FolderOpen,
                stringResource(R.string.rail_files),
                badge = activeFileJobs,
                onClick = onFiles,
            )
            RailButton(Icons.Outlined.DesktopWindows, stringResource(R.string.rail_desktop), onClick = onDesktop)
            RailButton(Icons.Outlined.GridView, stringResource(R.string.rail_windows), onClick = onWindows)
        }
    }
}

@Composable
private fun RailButton(
    icon: ImageVector,
    label: String,
    active: Boolean = false,
    badge: Int = 0,
    onClick: () -> Unit,
) {
    val c = MaterialTheme.colorScheme
    Column(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 4.dp)
            .clip(RoundedCornerShape(12.dp))
            .background(if (active) c.primaryContainer.copy(alpha = 0.65f) else Color.Transparent)
            .clickable(onClick = onClick)
            .padding(vertical = 8.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box {
            Icon(
                icon,
                contentDescription = label,
                tint = if (active) c.primary else c.onSurface,
                modifier = Modifier.size(20.dp),
            )
            if (badge > 0) {
                Badge(Modifier.align(Alignment.TopEnd).offset(x = 6.dp, y = (-4).dp)) {
                    Text("$badge", fontSize = 9.sp)
                }
            }
        }
        Spacer(Modifier.height(3.dp))
        Text(
            label,
            fontSize = 10.sp,
            color = if (active) Color(0xFFDDE1FF) else c.onSurfaceVariant,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun MainMenu(
    session: RemoteSession,
    name: String,
    os: OsKind,
    touch: Boolean,
    landscape: Boolean,
    gameOn: Boolean,
    mode: UiMode,
    onMode: (UiMode) -> Unit,
    onToggleGameKeys: () -> Unit,
    onFit: (() -> Unit)?,
    onRotate: () -> Unit,
    onFiles: () -> Unit,
    onPage: (Page) -> Unit,
    onClose: () -> Unit,
    onDisconnect: () -> Unit,
) {
    val stats by session.stats.collectAsState()
    val video by session.videoSize.collectAsState()
    val encoder by session.encoder.collectAsState()
    val audioOn by session.audioOn.collectAsState()
    val mouseLock by session.mouseLock.collectAsState()
    val hostOs by session.hostOs.collectAsState()
    val safety by session.safety.collectAsState()
    val privacy by session.privacyState.collectAsState()
    val hostMuted by session.hostMuted.collectAsState()
    val displays by session.displays.collectAsState()
    val currentDisplay by session.currentDisplay.collectAsState()
    val activeFileJobs by session.fileManager.activeJobCount.collectAsState()
    val access by session.access.collectAsState()
    val quality by session.quality.collectAsState()
    val mobileHost = isMobileHost(os)
    val extension by session.extensionDisplay.collectAsState()
    val rotateFromLandscape = extension?.takeIf { it.canRotate }?.size?.landscape ?: landscape

    Row(Modifier.padding(start = 16.dp, end = 8.dp, top = 12.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        OsAvatar(hostOs, 34.dp)
        Spacer(Modifier.width(10.dp))
        Column(Modifier.weight(1f)) {
            Text(name.ifBlank { Code.format(session.code) }, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
            val parts = listOfNotNull(
                if (access.viewOnly) stringResource(R.string.view_only) else null,
                if (session.extension != null) stringResource(R.string.extension_mode) else null,
                encoder?.codec?.label,
                (video ?: stats?.takeIf { it.width > 0 }?.let { it.width to it.height })?.let { "${it.first}×${it.second}" },
                stats?.let { "${it.fps.roundToInt()} fps" },
                stats?.rttMs?.let { "${it.roundToInt()} ms" },
            )
            Text(
                parts.joinToString(" · ").ifEmpty { Code.format(session.code) },
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            val subParts = listOfNotNull(
                safety?.let { stringResource(R.string.session_safety, it) },
                stats?.let { stringResource(if (it.direct) R.string.path_direct else R.string.path_relayed) },
                stats?.let { if (it.kbps >= 1000) "%.1f Mbps".format(it.kbps / 1000) else "${it.kbps.roundToInt()} kbps" },
            )
            if (subParts.isNotEmpty()) {
                Text(
                    subParts.joinToString(" · "),
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            val routeText = stats?.route?.let { Messages.routeDetails(LocalContext.current, it) }
            if (routeText != null) {
                Text(
                    routeText,
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        IconButton(onClick = onClose, modifier = Modifier.size(36.dp)) {
            Icon(Icons.Outlined.Close, stringResource(R.string.close), modifier = Modifier.size(20.dp))
        }
    }

    if (displays.size > 1 && session.extension == null) {
        Row(
            Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState())
                .padding(horizontal = 14.dp, vertical = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            displays.forEach { d ->
                FilterChip(
                    selected = d.index == currentDisplay,
                    onClick = { session.selectDisplay(d.index) },
                    leadingIcon = { Icon(Icons.Outlined.Monitor, null, Modifier.size(15.dp)) },
                    label = { Text(stringResource(R.string.display_short_n, d.index + 1), fontSize = 12.sp) },
                )
            }
        }
    }

    Spacer(Modifier.height(4.dp))

    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        QuickTile(
            icon = Icons.Outlined.LinkOff,
            label = stringResource(R.string.menu_exit_remote),
            modifier = Modifier.weight(1f),
            danger = true,
            onClick = onDisconnect,
        )
        QuickTile(
            icon = if (rotateFromLandscape) Icons.Outlined.StayCurrentPortrait else Icons.Outlined.StayCurrentLandscape,
            label = stringResource(R.string.menu_rotate),
            modifier = Modifier.weight(1f),
            onClick = onRotate,
        )
        QuickTile(
            icon = if (audioOn) Icons.AutoMirrored.Outlined.VolumeUp else Icons.AutoMirrored.Outlined.VolumeOff,
            label = stringResource(R.string.menu_sound),
            modifier = Modifier.weight(1f),
            active = audioOn,
            onClick = { session.setAudio(!audioOn) },
        )
        if (!access.viewOnly) {
            QuickTile(
                icon = Icons.Outlined.FolderOpen,
                label = stringResource(R.string.rail_files),
                modifier = Modifier.weight(1f),
                active = activeFileJobs > 0,
                badge = activeFileJobs,
                onClick = onFiles,
            )
        }
    }

    if (access.locked != null) {
        Spacer(Modifier.height(10.dp))
        Surface(
            shape = RoundedCornerShape(14.dp),
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp),
        ) {
            ToggleRow(
                title = stringResource(R.string.view_only),
                desc = stringResource(if (access.locked == true) R.string.view_only_locked else R.string.view_only_hint),
                checked = access.viewOnly,
                enabled = access.locked == false && !access.pending,
                onChange = session::setViewOnly,
            )
        }
    }

    if (!access.viewOnly) {
        Spacer(Modifier.height(10.dp))
        val modes = buildList {
            add(Triple(UiMode.TRACKPAD, R.string.mode_trackpad, true))
            add(Triple(UiMode.TOUCH, R.string.mode_touch, true))
            if (!mobileHost) add(Triple(UiMode.NATIVE_TOUCH, R.string.mode_native_touch, touch))
        }
        Surface(
            shape = RoundedCornerShape(14.dp),
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp),
        ) {
            Row(Modifier.padding(4.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                modes.forEach { (m, labelRes, enabled) ->
                    val selected = mode == m
                    Box(
                        Modifier
                            .weight(1f)
                            .clip(RoundedCornerShape(10.dp))
                            .background(if (selected) MaterialTheme.colorScheme.primary else Color.Transparent)
                            .alpha(if (enabled) 1f else 0.4f)
                            .clickable(enabled = enabled) { onMode(m) }
                            .padding(vertical = 8.dp, horizontal = 4.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            stringResource(labelRes),
                            style = MaterialTheme.typography.labelMedium,
                            color = if (selected) Color.White else MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }

        if (!mobileHost) {
            Spacer(Modifier.height(8.dp))
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp),
            ) {
                Column {
                    DrawerToggleItem(
                        icon = Icons.Outlined.SportsEsports,
                        title = stringResource(R.string.menu_game_keys_toggle),
                        checked = gameOn,
                        onToggle = { onToggleGameKeys() },
                    )
                    HorizontalDivider(Modifier.padding(horizontal = 12.dp), color = MaterialTheme.colorScheme.outlineVariant)
                    DrawerToggleItem(
                        icon = Icons.Outlined.Mouse,
                        title = stringResource(R.string.menu_mouse_lock_short),
                        checked = mouseLock,
                        onToggle = { session.mouseLock.value = it },
                    )
                }
            }
        }
        val mic by session.mic.status.collectAsState()
        val micCtx = LocalContext.current
        val hasMic = remember(micCtx) { micCtx.packageManager.hasSystemFeature(PackageManager.FEATURE_MICROPHONE) }
        if (mic.host != MicState.UNSUPPORTED && hasMic) {
            Spacer(Modifier.height(8.dp))
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp),
            ) {
                MicrophoneRow(session)
            }
        }
    }
    extension?.takeIf { it.state == ExtensionState.ON }?.let { display ->
        if (display.positionSupported) {
            ExtensionPositionPicker(
                display.size.position,
                display.canMove,
                Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                session::positionExtension,
            )
        }
        if (display.size.width != display.size.height) {
            Spacer(Modifier.height(8.dp))
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp),
            ) {
                if (display.canRotate) {
                    DrawerToggleItem(
                        icon = Icons.Outlined.StayCurrentLandscape,
                        title = stringResource(R.string.extension_auto),
                        checked = display.size.follow,
                        onToggle = session::followExtension,
                    )
                } else {
                    Text(
                        stringResource(if (display.shared) R.string.extension_shared else R.string.extension_update),
                        Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
    }
    val virtual by session.virtualDisplay.collectAsState()
    virtual?.let { display ->
        Spacer(Modifier.height(8.dp))
        Surface(
            shape = RoundedCornerShape(14.dp),
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp),
        ) {
            VirtualDisplayRow(session, display)
        }
    }

    if (onFit != null) {
        Spacer(Modifier.height(8.dp))
        Surface(
            onClick = onFit,
            shape = RoundedCornerShape(14.dp),
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp),
        ) {
            Row(Modifier.padding(horizontal = 14.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(stringResource(R.string.menu_fit), style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
                Text(stringResource(R.string.menu_fit_desc), style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }

    Spacer(Modifier.height(10.dp))
    Surface(
        shape = RoundedCornerShape(14.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp),
    ) {
        Column {
            val resText = "${quality.fps} fps"
            DrawerGroupRow(Icons.Outlined.HighQuality, stringResource(R.string.menu_display_quality), resText) {
                onPage(Page.VIDEO)
            }
            if (!access.viewOnly && session.extension == null) {
                HorizontalDivider(Modifier.padding(horizontal = 12.dp), color = MaterialTheme.colorScheme.outlineVariant)
                val secStatus = if (privacy?.active == true || hostMuted) stringResource(R.string.security_mode_overlay) else null
                DrawerGroupRow(
                    Icons.Outlined.Security,
                    stringResource(R.string.menu_security_privacy),
                    subtitle = null,
                    highlight = privacy?.active == true || hostMuted,
                ) { onPage(Page.SECURITY) }
            }
            if (!access.viewOnly) {
                HorizontalDivider(Modifier.padding(horizontal = 12.dp), color = MaterialTheme.colorScheme.outlineVariant)
                DrawerGroupRow(Icons.Outlined.Mouse, stringResource(R.string.menu_peripherals_input)) {
                    onPage(Page.PERIPHERALS)
                }
                HorizontalDivider(Modifier.padding(horizontal = 12.dp), color = MaterialTheme.colorScheme.outlineVariant)
                DrawerGroupRow(Icons.Outlined.KeyboardCommandKey, stringResource(R.string.menu_system_shortcuts)) {
                    onPage(Page.SHORTCUTS)
                }
                HorizontalDivider(Modifier.padding(horizontal = 12.dp), color = MaterialTheme.colorScheme.outlineVariant)
                DrawerGroupRow(Icons.AutoMirrored.Outlined.HelpOutline, stringResource(R.string.menu_help)) {
                    onPage(Page.HELP)
                }
            }
        }
    }
}

@Composable
private fun QuickTile(
    icon: ImageVector,
    label: String,
    modifier: Modifier = Modifier,
    active: Boolean = false,
    danger: Boolean = false,
    badge: Int = 0,
    onClick: () -> Unit,
) {
    val c = MaterialTheme.colorScheme
    val bg = when {
        danger -> c.errorContainer
        active -> c.primary
        else -> c.surfaceContainerHigh
    }
    val fg = when {
        danger -> c.error
        active -> Color.White
        else -> c.onSurface
    }
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(14.dp),
        color = bg,
        modifier = modifier,
    ) {
        Column(
            Modifier.padding(vertical = 10.dp, horizontal = 4.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Box {
                Icon(icon, null, tint = fg, modifier = Modifier.size(20.dp))
                if (badge > 0) {
                    Badge(Modifier.align(Alignment.TopEnd).offset(x = 6.dp, y = (-4).dp)) {
                        Text("$badge", fontSize = 9.sp)
                    }
                }
            }
            Spacer(Modifier.height(5.dp))
            Text(label, fontSize = 11.sp, color = fg, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

@Composable
private fun DrawerToggleItem(
    icon: ImageVector,
    title: String,
    checked: Boolean,
    onToggle: (Boolean) -> Unit,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .toggleable(checked, role = Role.Switch, onValueChange = onToggle)
            .padding(horizontal = 14.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, null, tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.size(18.dp))
        Spacer(Modifier.width(10.dp))
        Text(title, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
        Switch(checked = checked, onCheckedChange = null)
    }
}

@Composable
private fun DrawerGroupRow(
    icon: ImageVector,
    title: String,
    subtitle: String? = null,
    highlight: Boolean = false,
    onClick: () -> Unit,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 13.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            icon,
            null,
            tint = if (highlight) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.size(19.dp),
        )
        Spacer(Modifier.width(12.dp))
        Text(title, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
        if (subtitle != null) {
            Text(subtitle, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Spacer(Modifier.width(4.dp))
        }
        Icon(Icons.AutoMirrored.Outlined.KeyboardArrowRight, null, tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.size(18.dp))
    }
}

@Composable
private fun SubPage(title: String, onBack: () -> Unit, onClose: () -> Unit, content: @Composable () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Outlined.ArrowBack, stringResource(R.string.back)) }
        Text(title, style = MaterialTheme.typography.titleMedium, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
        IconButton(onClick = onClose) { Icon(Icons.Outlined.Close, stringResource(R.string.close)) }
    }
    HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
    Spacer(Modifier.height(6.dp))
    content()
}

/** 控制 Mac 时互换外接键盘的 Ctrl 和 ⌘：只换键盘上的键，下面的快捷键和键盘上方的特殊键不变。按设备记住 */
@Composable
private fun SwapCtrlCommand(session: RemoteSession) {
    val on by session.swapCtrlCommand.collectAsState()
    ListItem(
        headlineContent = { Text(stringResource(R.string.swap_ctrl_command)) },
        supportingContent = { Text(stringResource(R.string.swap_ctrl_command_desc)) },
        trailingContent = { Switch(checked = on, onCheckedChange = null) },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier
            .fillMaxWidth()
            .toggleable(on, role = Role.Switch, onValueChange = session::setSwapCtrlCommand)
            .padding(horizontal = 8.dp),
    )
    HorizontalDivider(Modifier.padding(vertical = 8.dp, horizontal = 16.dp))
}

/**
 * 快捷键（控制电脑时）：菜单 → 键盘与输入里是一列，键盘的快捷键面板（[panel]）里是一格格的按钮，点了就发。
 * 两处都能添加、编辑（点名字改名字和按键、上下移、删自己加的）；按被控端的系统分开存，两处看的是同一份（[ShortcutStore]）
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Shortcuts(os: OsKind, onSend: (List<String>) -> Unit, panel: Boolean = false) {
    if (!ShortcutDefaults.supports(os)) return
    val store = AirhandApp.instance.shortcuts
    val saved by store.flow.collectAsState()
    val items = store.list(os, saved)
    val context = LocalContext.current
    val labels = remember(os) { ShortcutDefaults.forOs(os).associate { it.id to it.label } }
    fun defaultName(item: SavedShortcut): String? = labels[item.id]?.let { context.getString(it) }
    fun name(item: SavedShortcut): String = item.title ?: defaultName(item) ?: item.id
    var editing by remember(os) { mutableStateOf(false) }
    var selected by remember(os) { mutableStateOf<SavedShortcut?>(null) }
    fun move(index: Int, by: Int) = store.save(os, items.toMutableList().apply { add(index + by, removeAt(index)) })

    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
        TextButton(onClick = { selected = SavedShortcut.custom() }) { Text(stringResource(R.string.shortcut_add)) }
        Spacer(Modifier.weight(1f))
        TextButton(onClick = { editing = !editing }) {
            Text(stringResource(if (editing) R.string.shortcut_done else R.string.shortcut_edit))
        }
    }
    if (panel && !editing) {
        FlowRow(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            items.forEach { item -> Key(name(item), compact = true, feedback = true) { onSend(item.codes) } }
        }
    } else items.forEachIndexed { index, item ->
        Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(
                name(item),
                style = MaterialTheme.typography.bodyLarge,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier
                    .weight(1f)
                    .clickable { if (editing) selected = item else onSend(item.codes) }
                    .padding(horizontal = 8.dp, vertical = 12.dp),
            )
            if (editing) {
                IconButton(onClick = { move(index, -1) }, enabled = index > 0) {
                    Icon(Icons.Outlined.ArrowUpward, stringResource(R.string.shortcut_move_up))
                }
                IconButton(onClick = { move(index, 1) }, enabled = index < items.lastIndex) {
                    Icon(Icons.Outlined.ArrowDownward, stringResource(R.string.shortcut_move_down))
                }
                if (item.custom) {
                    IconButton(onClick = { store.save(os, items.filterNot { it.id == item.id }) }) {
                        Icon(Icons.Outlined.Delete, stringResource(R.string.delete))
                    }
                } else {
                    Spacer(Modifier.size(48.dp))
                }
            }
        }
    }
    selected?.let { item ->
        ShortcutDialog(
            os,
            item,
            isNew = items.none { it.id == item.id },
            defaultName = defaultName(item),
            onDismiss = { selected = null },
            onSave = { changed ->
                store.save(os, if (items.any { it.id == changed.id }) items.map { if (it.id == changed.id) changed else it } else items + changed)
                selected = null
            },
        )
    }
}

/** 添加 / 编辑一个快捷键：名字和按键（选键时名字还空着就先填上按键）。名字和内置的一样时不存，换了语言跟着变 */
@Composable
private fun ShortcutDialog(
    os: OsKind,
    item: SavedShortcut,
    isNew: Boolean,
    defaultName: String?,
    onDismiss: () -> Unit,
    onSave: (SavedShortcut) -> Unit,
) {
    val context = LocalContext.current
    val text: (Int) -> String = { context.getString(it) }
    fun keysName(codes: List<String>) = codes.joinToString("+") { keyLabel(it, os == OsKind.MAC, text) }
    var title by remember { mutableStateOf(item.title ?: defaultName.orEmpty()) }
    var codes by remember { mutableStateOf(item.codes) }
    var picking by remember { mutableStateOf(false) }
    if (picking) {
        KeyPicker(
            initial = codes,
            onStick = null,
            onPick = {
                codes = SavedShortcut.ordered(it)
                if (title.isBlank()) title = keysName(codes)
                picking = false
            },
            onDismiss = { picking = false },
            keyboardOnly = true,
            macKeys = os == OsKind.MAC,
            maxKeys = SavedShortcut.MAX_KEYS,
        )
        return
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(if (isNew) R.string.shortcut_add else R.string.shortcut_edit)) },
        text = {
            Column {
                OutlinedTextField(
                    value = title,
                    onValueChange = { title = it },
                    label = { Text(stringResource(R.string.shortcut_name)) },
                    singleLine = true,
                )
                TextButton(onClick = { picking = true }) {
                    Text(if (codes.isEmpty()) stringResource(R.string.shortcut_pick) else keysName(codes))
                }
            }
        },
        confirmButton = {
            TextButton(
                onClick = {
                    val name = title.trim()
                    onSave(item.copy(title = name.takeUnless { it == defaultName }, codes = codes))
                },
                enabled = title.isNotBlank() && codes.isNotEmpty(),
            ) { Text(stringResource(R.string.save)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.cancel)) } },
    )
}

/** 系统操作的名字 */
@Composable
fun actionLabel(a: SystemAction): String = stringResource(
    when (a) {
        SystemAction.BACK -> R.string.action_back
        SystemAction.HOME -> R.string.action_home
        SystemAction.RECENTS -> R.string.action_recents
        SystemAction.NOTIFICATIONS -> R.string.action_notifications
        SystemAction.QUICK_SETTINGS -> R.string.action_quick_settings
        SystemAction.SCREENSHOT -> R.string.action_screenshot
        SystemAction.LOCK_SCREEN -> R.string.action_lock_screen
        SystemAction.POWER_MENU -> R.string.action_power_menu
        SystemAction.VOLUME_UP -> R.string.action_volume_up
        SystemAction.VOLUME_DOWN -> R.string.action_volume_down
    },
)

@Composable
private fun SystemActions(actions: List<SystemAction>, onSend: (SystemAction) -> Unit) {
    actions.forEach { a ->
        Text(
            actionLabel(a),
            style = MaterialTheme.typography.bodyLarge,
            modifier = Modifier
                .fillMaxWidth()
                .clickable { onSend(a) }
                .padding(horizontal = 24.dp, vertical = 14.dp),
        )
    }
}

@Composable
private fun Displays(session: RemoteSession, onDone: () -> Unit) {
    val displays by session.displays.collectAsState()
    val current by session.currentDisplay.collectAsState()
    displays.forEach { d ->
        Row(
            Modifier
                .fillMaxWidth()
                .clickable {
                    session.selectDisplay(d.index)
                    onDone()
                }
                .padding(horizontal = 16.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            RadioButton(selected = d.index == current, onClick = null)
            Spacer(Modifier.width(12.dp))
            Column {
                Text(
                    stringResource(R.string.display_n, d.index + 1) + if (d.primary) " · " + stringResource(R.string.display_primary) else "",
                    style = MaterialTheme.typography.bodyLarge,
                )
                Text("${d.width} × ${d.height}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}

@Composable
private fun VideoCategoryPage(
    session: RemoteSession,
    settings: Settings,
    onUpdate: ((Settings) -> Settings) -> Unit,
    onDisplaySelected: () -> Unit,
) {
    val q by session.quality.collectAsState()
    val hello by session.hello.collectAsState()
    val encoder by session.encoder.collectAsState()
    val audioOn by session.audioOn.collectAsState()
    val avSyncOn by session.avSyncOn.collectAsState()
    val displays by session.displays.collectAsState()

    if (displays.size > 1 && session.extension == null) {
        MenuSection(stringResource(R.string.menu_displays))
        Displays(session, onDone = onDisplaySelected)
        HorizontalDivider(Modifier.padding(vertical = 8.dp, horizontal = 16.dp))
    }

    QualityControls(
        q = q,
        preferred = Codec.fromWire(settings.codec),
        available = if (hello != null) session.usableCodecs() else emptyList(),
        onQuality = session::setQuality,
        onCodec = session::setCodec,
        inSession = true,
    )
    encoder?.let { e ->
        Text(
            stringResource(R.string.encoder_info, e.codec.label, e.width, e.height, e.name, stringResource(if (e.hardware) R.string.hardware else R.string.software)),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 24.dp, vertical = 8.dp),
        )
    }
    ToggleRow(
        title = stringResource(R.string.av_sync),
        desc = stringResource(R.string.av_sync_desc),
        checked = avSyncOn,
        enabled = audioOn,
        onChange = session::setAvSync,
    )
    ToggleRow(
        title = stringResource(R.string.show_stats),
        desc = stringResource(R.string.show_stats_desc),
        checked = settings.showStats,
    ) { v -> onUpdate { it.copy(showStats = v) } }
    if (session.extension == null) ToggleRow(
        title = stringResource(R.string.auto_rotate),
        desc = stringResource(R.string.auto_rotate_desc),
        checked = settings.autoRotate,
    ) { v -> onUpdate { it.copy(autoRotate = v) } }
}

/** 虚拟鼠标独立于游戏方案，两个菜单入口编辑同一份偏好。 */
@Composable
private fun VirtualMouseOptions(code: String, mouse: VirtualMouse) {
    fun save(next: VirtualMouse) = AirhandApp.instance.games.setDevice(code, mouse = next)
    ToggleRow(
        title = stringResource(R.string.virtual_mouse),
        desc = stringResource(R.string.virtual_mouse_desc),
        checked = mouse.enabled,
    ) { save(mouse.copy(enabled = it)) }
    if (mouse.enabled) {
        val size = VirtualMouse.SIZE
        val opacity = VirtualMouse.OPACITY
        PercentSliderRow(stringResource(R.string.game_size), mouse.size, size.first, size.last, 5) { save(mouse.copy(size = it)) }
        PercentSliderRow(stringResource(R.string.game_opacity), mouse.opacity, opacity.first, opacity.last, 5) { save(mouse.copy(opacity = it)) }
    }
}

/** 外设与输入（虚拟鼠标、本地光标、外接鼠标滚轮、屏幕双指滑动、手柄/游戏按键、键盘选项） */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PeripheralsCategoryPage(
    session: RemoteSession,
    os: OsKind,
    settings: Settings,
    mouse: VirtualMouse,
    debugTouchpadLog: Boolean,
    onDebugTouchpadLog: (Boolean) -> Unit,
    onUpdate: ((Settings) -> Settings) -> Unit,
    onEditGameLayout: (GameLayout) -> Unit,
    onClose: () -> Unit,
) {
    if (os != OsKind.ANDROID && os != OsKind.IOS) {
        VirtualMouseOptions(session.deviceId, mouse)
    }
    ToggleRow(
        title = stringResource(R.string.local_cursor),
        desc = stringResource(R.string.local_cursor_desc),
        checked = settings.localCursor,
    ) { v -> onUpdate { it.copy(localCursor = v) } }

    MenuSection(stringResource(R.string.scroll_section_mouse))
    PercentSliderRow(
        label = stringResource(R.string.wheel_speed),
        value = settings.wheelSpeed,
        min = Settings.WHEEL_SPEED_MIN,
        max = Settings.WHEEL_SPEED_MAX,
        step = Settings.WHEEL_SPEED_STEP,
    ) { v -> onUpdate { it.copy(wheelSpeed = v) } }
    Text(
        stringResource(R.string.wheel_mode),
        style = MaterialTheme.typography.bodyMedium,
        modifier = Modifier.padding(start = 24.dp, end = 24.dp, top = 6.dp, bottom = 4.dp),
    )
    FlowRow(Modifier.padding(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        WheelMode.entries.forEach { m ->
            FilterChip(
                selected = settings.wheelMode == m,
                onClick = { onUpdate { it.copy(wheelMode = m) } },
                label = { Text(wheelModeName(m)) },
            )
        }
    }
    Text(
        wheelModeDesc(settings.wheelMode),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(horizontal = 24.dp, vertical = 2.dp),
    )
    ToggleRow(
        title = stringResource(R.string.smooth_wheel),
        desc = stringResource(R.string.smooth_wheel_desc),
        checked = settings.smoothWheel,
    ) { v -> onUpdate { it.copy(smoothWheel = v) } }
    ToggleRow(
        title = stringResource(R.string.reverse_wheel),
        desc = stringResource(R.string.reverse_wheel_desc),
        checked = settings.reverseWheel,
    ) { v -> onUpdate { it.copy(reverseWheel = v) } }

    MenuSection(stringResource(R.string.scroll_section_touch))
    PercentSliderRow(
        label = stringResource(R.string.touch_scroll_speed),
        value = settings.touchScrollSpeed,
        min = Settings.TOUCH_SCROLL_MIN,
        max = Gestures.maxScrollPercent(LocalDensity.current.density, Settings.TOUCH_SCROLL_STEP),
        step = Settings.TOUCH_SCROLL_STEP,
    ) { v -> onUpdate { it.copy(touchScrollSpeed = v) } }
    ToggleRow(
        title = stringResource(R.string.touch_scroll_fling),
        desc = stringResource(R.string.touch_scroll_fling_desc),
        checked = settings.touchScrollFling,
    ) { v -> onUpdate { it.copy(touchScrollFling = v) } }

    if (os != OsKind.ANDROID && os != OsKind.IOS) {
        MicrophoneSection(session)
        GamepadSection(session, os)
        MenuSection(stringResource(R.string.menu_gaming))
        GamePage(
            session.deviceId,
            onEdit = onEditGameLayout,
            onClose = onClose,
        )
    } else {
        MenuSection(stringResource(R.string.cat_on_screen_keys))
        ToggleRow(
            title = stringResource(R.string.nav_keys),
            desc = stringResource(R.string.nav_keys_desc),
            checked = settings.navKeys,
        ) { v -> onUpdate { it.copy(navKeys = v) } }
    }

    MenuSection(stringResource(R.string.cat_keyboard))
    ToggleRow(
        title = stringResource(R.string.double_tap_keyboard),
        desc = stringResource(R.string.double_tap_keyboard_desc),
        checked = settings.doubleTapKeyboard,
    ) { v -> onUpdate { it.copy(doubleTapKeyboard = v) } }
    ToggleRow(
        title = stringResource(R.string.right_alt_as_win),
        desc = stringResource(R.string.right_alt_as_win_desc),
        checked = settings.rightAltAsWin,
    ) { v -> onUpdate { it.copy(rightAltAsWin = v) } }
    if (ShortcutDefaults.supports(os)) ShortcutCaptureRow(session)
    if (os == OsKind.MAC) SwapCtrlCommand(session)

    HorizontalDivider(Modifier.padding(vertical = 8.dp, horizontal = 16.dp))
    ToggleRow(
        title = stringResource(R.string.touchpad_debug_log),
        desc = stringResource(R.string.touchpad_debug_log_desc),
        checked = debugTouchpadLog,
    ) { v -> onDebugTouchpadLog(v) }
}

/**
 * 手柄：对方说了它能不能接才显示（和桌面版工具栏的手柄菜单一样）：开关、现在怎么样（接不了的话为什么）、
 * 这里用过的手柄
 */
@Composable
private fun MicrophoneSection(session: RemoteSession) {
    val ctx = LocalContext.current
    val mic by session.mic.status.collectAsState()
    val access by session.access.collectAsState()
    val hasMic = remember(ctx) { ctx.packageManager.hasSystemFeature(PackageManager.FEATURE_MICROPHONE) }
    if (access.viewOnly || mic.host == MicState.UNSUPPORTED || !hasMic) return
    HorizontalDivider(Modifier.padding(vertical = 8.dp, horizontal = 16.dp))
    MicrophoneRow(session)
}

@Composable
private fun MicrophoneRow(session: RemoteSession) {
    val ctx = LocalContext.current
    val mic by session.mic.status.collectAsState()
    val access by session.access.collectAsState()
    val hasMic = remember(ctx) { ctx.packageManager.hasSystemFeature(PackageManager.FEATURE_MICROPHONE) }
    if (access.viewOnly || mic.host == MicState.UNSUPPORTED || !hasMic) return

    var pending by remember(session) { mutableStateOf<((Boolean) -> Unit)?>(null) }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        pending?.invoke(granted)
        pending = null
    }
    ToggleRow(
        title = stringResource(R.string.mic_toggle),
        desc = Messages.micHint(ctx, mic),
        checked = mic.enabled,
        enabled = mic.enabled || (mic.host == MicState.READY && pending == null),
        warning = mic.failure != null || (mic.host != MicState.READY && mic.host != MicState.PREPARING),
    ) { on ->
        if (!on) {
            session.mic.stop()
        } else {
            pending = session.mic.requestPermission() ?: return@ToggleRow
            permission.launch(Manifest.permission.RECORD_AUDIO)
        }
    }
}

@Composable
private fun GamepadSection(session: RemoteSession, os: OsKind) {
    val state by session.gamepadState.collectAsState()
    val detail by session.gamepadDetail.collectAsState()
    val enabled by session.gamepadEnabled.collectAsState()
    val pads by session.localPads.collectAsState()
    val s = state ?: return
    val ctx = LocalContext.current
    MenuSection(stringResource(R.string.gamepads))
    ListItem(
        headlineContent = { Text(stringResource(R.string.gamepad_toggle)) },
        supportingContent = {
            Text(
                Messages.gamepadHint(ctx, s, os, detail),
                color = if (s == GamepadSupport.READY) Color.Unspecified else MaterialTheme.colorScheme.error,
            )
        },
        trailingContent = { Switch(checked = enabled, onCheckedChange = null) },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier
            .fillMaxWidth()
            .toggleable(enabled, role = Role.Switch, onValueChange = session::setGamepadEnabled)
            .padding(horizontal = 8.dp),
    )
    Text(
        if (pads.isEmpty()) {
            stringResource(R.string.gamepad_none)
        } else {
            pads.joinToString("\n") {
                ctx.getString(if (it.rumble) R.string.gamepad_item else R.string.gamepad_no_rumble, it.pad + 1, it.name)
            }
        },
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(horizontal = 24.dp, vertical = 4.dp),
    )
}

/** 菜单二级页里的一节：分隔线加标题 */
@Composable
private fun MenuSection(title: String) {
    HorizontalDivider(Modifier.padding(vertical = 8.dp, horizontal = 16.dp))
    Text(
        title,
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(horizontal = 24.dp, vertical = 4.dp),
    )
}

/**
 * 百分比滑块（[min]..[max]，按 [step] 取整）。拖动时只改显示的值，松手才交给 [onChange]：
 * 设置每改一次就写一次文件，拖一下不该写几十次
 */
@Composable
private fun PercentSliderRow(label: String, value: Int, min: Int, max: Int, step: Int, onChange: (Int) -> Unit) {
    var shown by remember(value, min, max) { mutableIntStateOf(value.coerceIn(min, max)) }
    Column(Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 4.dp)) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
            Text(label, style = MaterialTheme.typography.bodyMedium)
            Text(
                stringResource(R.string.percent, shown),
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.primary,
            )
        }
        Slider(
            value = shown.toFloat(),
            onValueChange = { shown = snapPercent(it, min, max, step) },
            onValueChangeFinished = { if (shown != value) onChange(shown) },
            valueRange = min.toFloat()..max.toFloat(),
        )
    }
}

@Composable
internal fun ToggleRow(
    title: String,
    desc: String,
    checked: Boolean,
    enabled: Boolean = true,
    warning: Boolean = false,
    onChange: (Boolean) -> Unit,
) {
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = { Text(desc, color = if (warning) MaterialTheme.colorScheme.error else Color.Unspecified) },
        trailingContent = { Switch(checked = checked, onCheckedChange = null, enabled = enabled) },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier
            .fillMaxWidth()
            .alpha(if (enabled) 1f else 0.45f)
            .toggleable(checked, enabled = enabled, role = Role.Switch, onValueChange = onChange)
            .padding(horizontal = 8.dp),
    )
}

@Composable
private fun ClipboardActions(session: RemoteSession, onDone: () -> Unit) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    fun withText(f: (String) -> Unit) {
        val t = app.clipboard.read()
        if (t.isNullOrEmpty()) {
            android.widget.Toast.makeText(ctx, R.string.problem_no_clipboard_text, android.widget.Toast.LENGTH_SHORT).show()
        } else {
            f(t)
            onDone()
        }
    }
    MenuRow(stringResource(R.string.clipboard_send), stringResource(R.string.clipboard_send_desc)) {
        withText {
            session.sendClipboard(it)
            android.widget.Toast.makeText(ctx, R.string.clipboard_sent, android.widget.Toast.LENGTH_SHORT).show()
        }
    }
    MenuRow(stringResource(R.string.clipboard_type), stringResource(R.string.clipboard_type_desc)) {
        withText { session.typeText(it) }
    }
}

@Composable
private fun SecurityCard(content: @Composable () -> Unit) {
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 5.dp),
    ) {
        Column(Modifier.padding(vertical = 4.dp)) { content() }
    }
}

@Composable
private fun privacyModeLabel(mode: PrivacyMode): String = stringResource(
    when (mode) {
        PrivacyMode.OFF -> R.string.security_mode_off
        PrivacyMode.OVERLAY -> R.string.security_mode_overlay
        PrivacyMode.DISPLAY_OFF -> R.string.security_mode_display_off
    },
)

@Composable
private fun presetName(id: String): String = stringResource(
    when (id) {
        "bsod" -> R.string.privacy_preset_bsod
        "ai_terminal" -> R.string.privacy_preset_ai_terminal
        "overtime_desk" -> R.string.privacy_preset_overtime_desk
        "no_peeking" -> R.string.privacy_preset_no_peeking
        "coffee_coder" -> R.string.privacy_preset_coffee_coder
        else -> R.string.privacy_preset_black
    },
)

@Composable
private fun presetDesc(id: String): String = stringResource(
    when (id) {
        "bsod" -> R.string.privacy_preset_bsod_desc
        "ai_terminal" -> R.string.privacy_preset_ai_terminal_desc
        "overtime_desk" -> R.string.privacy_preset_overtime_desk_desc
        "no_peeking" -> R.string.privacy_preset_no_peeking_desc
        "coffee_coder" -> R.string.privacy_preset_coffee_coder_desc
        else -> R.string.privacy_preset_black_desc
    },
)

/** 分类 6：安全（结束锁屏、被控端静音、断开恢复音量、自动防窥、防窥模式与隐私屏保） */
@Composable
private fun SecurityCategoryPage(
    session: RemoteSession,
    settings: Settings,
    onAutoPrivacy: (Boolean) -> Unit,
    onOpenPrivacyMode: () -> Unit,
) {
    val privacyState by session.privacyState.collectAsState()
    val privacyMode by session.privacyMode.collectAsState()
    val hostMuted by session.hostMuted.collectAsState()
    val secDetail by session.securityDetail.collectAsState()

    SecurityCard {
        ToggleRow(
            title = stringResource(R.string.security_lock_on_end),
            desc = stringResource(R.string.security_lock_on_end_desc),
            checked = settings.lockOnEnd,
        ) { v -> session.setSecurityConfig(settings.hostMute, settings.restoreAudioOnEnd, v) }
    }

    SecurityCard {
        val muteDesc = when {
            secDetail != null && settings.hostMute && !hostMuted ->
                stringResource(R.string.security_host_mute_failed, secDetail!!)
            hostMuted -> stringResource(R.string.security_host_mute_on)
            else -> stringResource(R.string.security_host_mute_desc)
        }
        ToggleRow(
            title = stringResource(R.string.security_host_mute),
            desc = muteDesc,
            checked = settings.hostMute,
        ) { v -> session.setSecurityConfig(v, settings.restoreAudioOnEnd, settings.lockOnEnd) }
        HorizontalDivider(Modifier.padding(horizontal = 16.dp))
        ToggleRow(
            title = stringResource(R.string.security_restore_audio),
            desc = stringResource(
                if (settings.hostMute) R.string.security_restore_audio_desc else R.string.security_restore_audio_need_mute,
            ),
            checked = settings.restoreAudioOnEnd,
            enabled = settings.hostMute,
        ) { v -> session.setSecurityConfig(settings.hostMute, v, settings.lockOnEnd) }
    }

    SecurityCard {
        ToggleRow(
            title = stringResource(R.string.security_auto_privacy),
            desc = stringResource(R.string.security_auto_privacy_desc),
            checked = settings.autoPrivacy,
            onChange = onAutoPrivacy,
        )
        HorizontalDivider(Modifier.padding(horizontal = 16.dp))
        val activeMode = if (privacyState?.active == true) privacyMode else PrivacyMode.OFF
        ListItem(
            headlineContent = { Text(stringResource(R.string.security_privacy_mode)) },
            supportingContent = {
                Text(
                    if (privacyState == null) stringResource(R.string.security_mode_unsupported) else privacyModeLabel(activeMode),
                )
            },
            trailingContent = {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (privacyState != null) {
                        Text(
                            privacyModeLabel(activeMode),
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Icon(Icons.AutoMirrored.Outlined.KeyboardArrowRight, null)
                }
            },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            modifier = Modifier
                .fillMaxWidth()
                .clickable(onClick = onOpenPrivacyMode)
                .padding(horizontal = 8.dp),
        )
    }

    Text(
        stringResource(R.string.security_note),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(horizontal = 24.dp, vertical = 8.dp),
    )
}

/** 二级页：被控端防窥模式（不启用 / 隐私屏保 / 关闭显示屏） */
@Composable
private fun PrivacyModePage(
    session: RemoteSession,
    settings: Settings,
    onOpenPresets: () -> Unit,
) {
    val state by session.privacyState.collectAsState()
    val detail by session.privacyDetail.collectAsState()
    val activeMode by session.privacyMode.collectAsState()
    val overlayOk by session.overlaySupported.collectAsState()
    val displayOffOk by session.displayOffSupported.collectAsState()
    val current = if (state?.active == true) activeMode else PrivacyMode.OFF

    // 使用 stringResource 取出不可用提示
    @Composable
    fun reasonFor(m: PrivacyMode): String? = when {
        m == PrivacyMode.OFF -> null
        state == null -> stringResource(R.string.security_mode_unsupported)
        state == PrivacyState.NOT_ALLOWED -> stringResource(R.string.privacy_not_allowed)
        m == PrivacyMode.OVERLAY && !overlayOk -> stringResource(R.string.security_mode_overlay_unsupported)
        m == PrivacyMode.DISPLAY_OFF && !displayOffOk -> stringResource(R.string.security_mode_display_off_unsupported)
        else -> null
    }

    val c = MaterialTheme.colorScheme
    Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        listOf(PrivacyMode.OFF, PrivacyMode.OVERLAY, PrivacyMode.DISPLAY_OFF).forEach { m ->
            val reason = reasonFor(m)
            val enabled = reason == null
            val selected = current == m && state != null
            val desc = reason ?: stringResource(
                when (m) {
                    PrivacyMode.OFF -> R.string.security_mode_off_desc
                    PrivacyMode.OVERLAY -> R.string.security_mode_overlay_desc
                    PrivacyMode.DISPLAY_OFF -> R.string.security_mode_display_off_desc
                },
            )
            Surface(
                onClick = { if (enabled) session.setPrivacy(m, settings.privacyPreset) },
                enabled = enabled,
                shape = RoundedCornerShape(16.dp),
                color = if (selected) c.primaryContainer else c.surfaceContainerHigh,
                border = if (selected) androidx.compose.foundation.BorderStroke(2.dp, c.primary) else null,
                modifier = Modifier.fillMaxWidth().alpha(if (enabled) 1f else 0.45f),
            ) {
                Row(
                    Modifier.padding(14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    RadioButton(selected = selected, onClick = null, enabled = enabled)
                    Spacer(Modifier.width(10.dp))
                    Column(Modifier.weight(1f)) {
                        Text(privacyModeLabel(m), style = MaterialTheme.typography.titleSmall)
                        Text(desc, style = MaterialTheme.typography.bodySmall, color = c.onSurfaceVariant)
                    }
                }
            }
        }
        if (state == PrivacyState.FAILED) {
            Text(
                stringResource(R.string.privacy_failed, detail ?: "—"),
                style = MaterialTheme.typography.bodySmall,
                color = c.error,
                modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
            )
        }
        if (current == PrivacyMode.OVERLAY || (current == PrivacyMode.OFF && overlayOk)) {
            Surface(
                onClick = onOpenPresets,
                shape = RoundedCornerShape(16.dp),
                color = c.surfaceContainerHigh,
                modifier = Modifier.fillMaxWidth(),
            ) {
                ListItem(
                    headlineContent = { Text(stringResource(R.string.security_privacy_presets)) },
                    supportingContent = { Text(presetName(settings.privacyPreset)) },
                    trailingContent = { Icon(Icons.AutoMirrored.Outlined.KeyboardArrowRight, null) },
                    colors = ListItemDefaults.colors(containerColor = Color.Transparent),
                )
            }
        }
    }
}

/** 三级页：6 套内置隐私屏保图库（不嵌套 LazyVerticalGrid，避免在 verticalScroll 中崩溃） */
@Composable
private fun PrivacyPresetPage(
    session: RemoteSession,
    settings: Settings,
    landscape: Boolean,
) {
    val activeMode by session.privacyMode.collectAsState()
    val activePreset by session.privacyPreset.collectAsState()
    val state by session.privacyState.collectAsState()
    val usingId = if (state?.active == true && activeMode == PrivacyMode.OVERLAY) activePreset else settings.privacyPreset
    val cols = if (landscape) 3 else 2

    Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        PrivacyPresets.ALL.chunked(cols).forEach { row ->
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                row.forEach { id ->
                    PresetPreviewCard(
                        id = id,
                        using = id == usingId,
                        modifier = Modifier.weight(1f),
                        onClick = { session.setPrivacyPreset(id) },
                    )
                }
                repeat(cols - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
}

@Composable
private fun PresetPreviewCard(
    id: String,
    using: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val c = MaterialTheme.colorScheme
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(14.dp),
        color = c.surfaceContainerHigh,
        border = if (using) androidx.compose.foundation.BorderStroke(2.dp, c.primary) else null,
        modifier = modifier,
    ) {
        Column(Modifier.padding(8.dp)) {
            Box(
                Modifier
                    .fillMaxWidth()
                    .aspectRatio(16f / 9f)
                    .clip(RoundedCornerShape(8.dp)),
            ) {
                when (id) {
                    "overtime_desk" -> Image(
                        painterResource(R.drawable.privacy_overtime_desk),
                        contentDescription = null,
                        contentScale = ContentScale.Crop,
                        modifier = Modifier.fillMaxSize(),
                    )
                    "no_peeking" -> Image(
                        painterResource(R.drawable.privacy_no_peeking),
                        contentDescription = null,
                        contentScale = ContentScale.Crop,
                        modifier = Modifier.fillMaxSize(),
                    )
                    "coffee_coder" -> Image(
                        painterResource(R.drawable.privacy_coffee_coder),
                        contentDescription = null,
                        contentScale = ContentScale.Crop,
                        modifier = Modifier.fillMaxSize(),
                    )
                    "bsod" -> Column(
                        Modifier
                            .fillMaxSize()
                            .background(Color(0xFF0078D7))
                            .padding(horizontal = 12.dp),
                        verticalArrangement = Arrangement.Center,
                    ) {
                        Text(":)", color = Color.White, fontSize = 22.sp, fontWeight = FontWeight.Light)
                        Spacer(Modifier.height(4.dp))
                        Box(Modifier.fillMaxWidth(0.6f).height(3.dp).background(Color.White.copy(alpha = 0.75f)))
                    }
                    "ai_terminal" -> Box(
                        Modifier
                            .fillMaxSize()
                            .background(Color(0xFF0B0E0D))
                            .padding(6.dp),
                    ) {
                        Text(
                            "[codex] analyzing...\n[build] cargo check ok\n[test] 128 passed",
                            color = Color(0xFF2ECC71),
                            fontFamily = FontFamily.Monospace,
                            fontSize = 8.sp,
                            lineHeight = 11.sp,
                        )
                    }
                    else -> Box(
                        Modifier
                            .fillMaxSize()
                            .background(Color(0xFF08090C)),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(Icons.Outlined.Shield, null, tint = Color(0xFF9CA3AF), modifier = Modifier.size(26.dp))
                    }
                }
                if (using) {
                    Surface(
                        color = Color.Black.copy(alpha = 0.7f),
                        shape = RoundedCornerShape(8.dp),
                        modifier = Modifier
                            .align(Alignment.TopEnd)
                            .padding(4.dp),
                    ) {
                        Text(
                            stringResource(R.string.security_preset_using),
                            color = Color.White,
                            fontSize = 10.sp,
                            modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                        )
                    }
                }
            }
            Spacer(Modifier.height(6.dp))
            Text(presetName(id), style = MaterialTheme.typography.labelLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(
                presetDesc(id),
                style = MaterialTheme.typography.bodySmall,
                color = c.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
internal fun MenuRow(title: String, desc: String, onClick: () -> Unit) {
    Column(
        Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(horizontal = 24.dp, vertical = 12.dp),
    ) {
        Text(title, style = MaterialTheme.typography.bodyLarge)
        Text(desc, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

// ───────────────────────────── 手势说明 ─────────────────────────────

private fun gestureList(mode: Gestures.Mode, os: OsKind): List<Pair<Int, Int>> = when (mode) {
    Gestures.Mode.TRACKPAD -> listOf(
        R.string.g_slide to R.string.g_move_pointer,
        R.string.g_tap to R.string.g_left_click,
        R.string.g_hold_release to R.string.g_right_click,
        R.string.g_hold_slide to R.string.g_drag,
        R.string.g_two_tap to R.string.g_right_click,
        R.string.g_two_slide to R.string.g_scroll,
        R.string.g_pinch to R.string.g_zoom,
        R.string.g_three_tap to R.string.g_keyboard,
    )
    Gestures.Mode.TOUCH -> listOf(
        R.string.g_tap to R.string.g_click_there,
        R.string.g_long_press to R.string.g_right_click_there,
        R.string.g_slide to R.string.g_drag,
        R.string.g_two_slide to R.string.g_scroll,
        R.string.g_pinch to R.string.g_zoom_pan,
        R.string.g_two_tap to R.string.g_right_click,
        R.string.g_three_tap to R.string.g_keyboard,
    )
    Gestures.Mode.PASSTHROUGH -> listOf(
        R.string.g_touch to R.string.g_same_as_phone,
        R.string.g_pinch to R.string.g_zoom_pan_local,
        R.string.g_nav_keys to R.string.g_nav_keys_desc,
        R.string.g_three_tap to R.string.g_keyboard,
    )
    Gestures.Mode.MULTITOUCH -> if (isMobileHost(os)) {
        listOf(
            R.string.g_touch to R.string.g_same_as_phone,
            R.string.g_fingers to R.string.g_fingers_desc,
            R.string.g_nav_keys to R.string.g_nav_keys_desc,
            R.string.g_menu_keyboard to R.string.g_keyboard,
        )
    } else {
        listOf(
            R.string.g_native_single to R.string.g_native_single_desc,
            R.string.g_native_long_press to R.string.g_native_long_press_desc,
            R.string.g_native_multi to R.string.g_native_multi_desc,
            R.string.g_menu_keyboard to R.string.g_keyboard,
        )
    }
}

@Composable
private fun GestureHelp(mode: Gestures.Mode, os: OsKind) {
    gestureList(mode, os).forEach { (g, a) ->
        Row(Modifier.padding(horizontal = 24.dp, vertical = 8.dp)) {
            Text(stringResource(g), style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.SemiBold, modifier = Modifier.width(130.dp))
            Text(stringResource(a), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** 第一次用某种操作方式时的手势说明 */
@Composable
private fun GestureTips(mode: Gestures.Mode, os: OsKind, onDone: () -> Unit) {
    Box(
        Modifier
            .fillMaxSize()
            .background(Color.Black.copy(alpha = 0.6f))
            .clickable(onClick = onDone),
        contentAlignment = Alignment.Center,
    ) {
        Surface(shape = RoundedCornerShape(24.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh, modifier = Modifier.widthIn(max = 420.dp).padding(24.dp)) {
            Column(Modifier.padding(vertical = 20.dp)) {
                Text(
                    stringResource(
                        when (mode) {
                            Gestures.Mode.TRACKPAD -> R.string.tips_trackpad
                            Gestures.Mode.TOUCH -> R.string.tips_touch
                            Gestures.Mode.PASSTHROUGH -> R.string.tips_passthrough
                            Gestures.Mode.MULTITOUCH -> if (isMobileHost(os)) R.string.tips_passthrough else R.string.tips_native_touch
                        },
                    ),
                    style = MaterialTheme.typography.titleMedium,
                    modifier = Modifier.padding(horizontal = 24.dp),
                )
                Spacer(Modifier.height(8.dp))
                GestureHelp(mode, os)
                Text(
                    stringResource(R.string.tips_menu),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 24.dp, vertical = 8.dp),
                )
                Button(onClick = onDone, modifier = Modifier.align(Alignment.End).padding(horizontal = 20.dp)) {
                    Text(stringResource(R.string.got_it))
                }
            }
        }
    }
}

// ───────────────────────────── 键盘上方的特殊键 / 手机导航键 ─────────────────────────────

/**
 * 键盘上方的特殊键。控制电脑时右边多一个“快捷键”（[onShortcuts]）：点了把系统键盘换成快捷键面板
 * （[shortcuts]，在特殊键下面），这时它变成“键盘”，再点换回来
 */
@Composable
private fun KeysBar(
    kb: KeyboardController,
    os: OsKind,
    compact: Boolean = false,
    shortcuts: Boolean = false,
    onShortcuts: (() -> Unit)?,
    onHide: () -> Unit,
    modifier: Modifier,
) {
    val meta = if (os == OsKind.MAC) "⌘" else if (os == OsKind.ANDROID) "◯" else "Win"
    Column(modifier.fillMaxWidth().background(Color(0xFF1B1F2B))) {
        Row(Modifier.height(if (compact) 36.dp else 44.dp), verticalAlignment = Alignment.CenterVertically) {
            Row(
                Modifier
                    .weight(1f)
                    .horizontalScroll(rememberScrollState())
                    .padding(horizontal = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Key("Esc", compact) { kb.press("Escape") }
                Key("Tab", compact) { kb.press("Tab") }
                ModKey("Ctrl", kb, KeyboardController.Mod.CTRL, compact)
                ModKey(if (os == OsKind.MAC) "⌥" else "Alt", kb, KeyboardController.Mod.ALT, compact)
                ModKey("⇧", kb, KeyboardController.Mod.SHIFT, compact)
                ModKey(meta, kb, KeyboardController.Mod.META, compact)
                Key("←", compact) { kb.press("ArrowLeft") }
                Key("↑", compact) { kb.press("ArrowUp") }
                Key("↓", compact) { kb.press("ArrowDown") }
                Key("→", compact) { kb.press("ArrowRight") }
                Key("Del", compact) { kb.press("Delete") }
                Key("Home", compact) { kb.press("Home") }
                Key("End", compact) { kb.press("End") }
                Key("PgUp", compact) { kb.press("PageUp") }
                Key("PgDn", compact) { kb.press("PageDown") }
                for (i in 1..12) Key("F$i", compact) { kb.press("F$i") }
            }
            if (onShortcuts != null) {
                Key(stringResource(if (shortcuts) R.string.menu_keyboard else R.string.menu_shortcuts), compact, onClick = onShortcuts)
            }
            IconButton(onClick = onHide, modifier = Modifier.size(if (compact) 36.dp else 44.dp)) {
                Icon(Icons.Outlined.KeyboardHide, stringResource(R.string.hide_keyboard), tint = Color.White)
            }
        }
        if (shortcuts) {
            // 没套 Surface：面板里没写颜色的字和图标用白色（不然是黑色）
            CompositionLocalProvider(LocalContentColor provides Color.White) {
                Column(
                    Modifier
                        .fillMaxWidth()
                        .weight(1f)
                        .verticalScroll(rememberScrollState())
                        .padding(bottom = 8.dp),
                ) {
                    Shortcuts(os, kb::chord, panel = true)
                }
            }
        }
    }
}

@Composable
private fun Key(label: String, compact: Boolean = false, feedback: Boolean = false, onClick: () -> Unit) {
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    var flashSerial by remember { mutableIntStateOf(0) }
    val view = LocalView.current
    LaunchedEffect(flashSerial) {
        if (flashSerial > 0) {
            delay(220)
            flashSerial = 0
        }
    }
    val click = if (feedback) Modifier.clickable(interactionSource = interaction, indication = null) {
        onClick()
        view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
        flashSerial++
    } else Modifier.clickable(onClick = onClick)
    Box(
        Modifier
            .padding(horizontal = 2.dp, vertical = if (compact) 3.dp else 4.dp)
            .widthIn(min = if (compact) 40.dp else 44.dp)
            .height(if (compact) 30.dp else 36.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(if (feedback && (pressed || flashSerial > 0)) Color(0xFF474A53) else Color(0xFF2C3244))
            .then(click)
            .padding(horizontal = if (compact) 8.dp else 10.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, color = Color.White, fontSize = if (compact) 13.sp else 14.sp)
    }
}

@Composable
private fun ModKey(label: String, kb: KeyboardController, m: KeyboardController.Mod, compact: Boolean = false) {
    val st = kb.state(m)
    Box(
        Modifier
            .padding(horizontal = 2.dp, vertical = if (compact) 3.dp else 4.dp)
            .widthIn(min = if (compact) 44.dp else 48.dp)
            .height(if (compact) 30.dp else 36.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(
                when (st) {
                    KeyboardController.Sticky.LOCK -> Brand.accent
                    KeyboardController.Sticky.ONCE -> Brand.accent.copy(alpha = 0.45f)
                    KeyboardController.Sticky.OFF -> Color(0xFF2C3244)
                },
            )
            .then(if (st == KeyboardController.Sticky.LOCK) Modifier.border(2.dp, Color.White.copy(alpha = 0.7f), RoundedCornerShape(8.dp)) else Modifier)
            .clickable { kb.toggle(m) }
            .padding(horizontal = if (compact) 8.dp else 10.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, color = Color.White, fontSize = if (compact) 13.sp else 14.sp, fontWeight = if (st != KeyboardController.Sticky.OFF) FontWeight.Bold else FontWeight.Normal)
    }
}

/** 控制手机时的返回 / 主页 / 最近任务（对方能执行哪些就显示哪些） */
@Composable
private fun AndroidNavBar(actions: List<SystemAction>, onAction: (SystemAction) -> Unit, modifier: Modifier) {
    Row(
        modifier
            .fillMaxWidth()
            .background(Color.Black)
            .windowInsetsPadding(WindowInsets.navigationBars),
        horizontalArrangement = Arrangement.SpaceEvenly,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        for (a in actions) {
            val symbol = when (a) {
                SystemAction.BACK -> "◁"
                SystemAction.HOME -> "○"
                else -> "▢"
            }
            NavKey(symbol, actionLabel(a)) { onAction(a) }
        }
    }
}

@Composable
private fun NavKey(symbol: String, desc: String, onClick: () -> Unit) {
    Box(
        Modifier
            .size(width = 72.dp, height = 44.dp)
            .clip(RoundedCornerShape(22.dp))
            .clickable(onClickLabel = desc, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text(symbol, color = Color.White, fontSize = 22.sp)
    }
}

@Composable
private fun UnlockPill(
    hasSaved: Boolean,
    unlocking: Boolean,
    onPrimaryClick: () -> Unit,
    onEditClick: () -> Unit,
) {
    Surface(
        shape = RoundedCornerShape(22.dp),
        color = Color(0xEA182236),
        border = androidx.compose.foundation.BorderStroke(1.dp, Brand.accent.copy(alpha = 0.65f)),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier = Modifier.padding(start = 14.dp, end = if (hasSaved) 4.dp else 14.dp, top = 4.dp, bottom = 4.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier
                    .clip(RoundedCornerShape(18.dp))
                    .clickable(enabled = !unlocking, onClick = onPrimaryClick)
                    .padding(vertical = 4.dp, horizontal = 2.dp),
            ) {
                Icon(Icons.Outlined.LockOpen, null, tint = Brand.accent, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(8.dp))
                Text(
                    text = stringResource(
                        when {
                            unlocking -> R.string.unlock_logging_in
                            hasSaved -> R.string.unlock_one_click
                            else -> R.string.unlock_setup
                        },
                    ),
                    color = Color.White,
                    style = MaterialTheme.typography.labelLarge,
                    fontWeight = FontWeight.Medium,
                )
            }
            if (hasSaved) {
                IconButton(onClick = onEditClick, modifier = Modifier.size(32.dp)) {
                    Icon(
                        Icons.Outlined.Edit,
                        contentDescription = stringResource(R.string.unlock_edit_desc),
                        tint = Color.White.copy(alpha = 0.8f),
                        modifier = Modifier.size(16.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun UnlockPasswordDialog(
    editing: Boolean,
    locked: Boolean,
    onDismiss: () -> Unit,
    onSave: (String) -> Unit,
    onClear: () -> Unit,
) {
    var password by remember { mutableStateOf("") }
    var visible by remember { mutableStateOf(false) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = {
            Text(stringResource(if (editing) R.string.unlock_dialog_title_edit else R.string.unlock_dialog_title))
        },
        text = {
            Column {
                OutlinedTextField(
                    value = password,
                    onValueChange = { password = it },
                    singleLine = true,
                    label = { Text(stringResource(R.string.unlock_password_label)) },
                    visualTransformation = if (visible) VisualTransformation.None else PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(
                        keyboardType = KeyboardType.Password,
                        imeAction = ImeAction.Done,
                    ),
                    trailingIcon = {
                        IconButton(onClick = { visible = !visible }) {
                            Icon(
                                imageVector = if (visible) Icons.Outlined.VisibilityOff else Icons.Outlined.Visibility,
                                contentDescription = stringResource(
                                    if (visible) R.string.unlock_hide_password else R.string.unlock_show_password,
                                ),
                            )
                        }
                    },
                    modifier = Modifier.fillMaxWidth(),
                )
                Spacer(Modifier.height(8.dp))
                Text(
                    text = stringResource(R.string.unlock_local_hint),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
        confirmButton = {
            Button(
                onClick = { onSave(password) },
                enabled = password.isNotEmpty(),
            ) {
                Text(stringResource(if (locked) R.string.unlock_save_and_login else R.string.unlock_save))
            }
        },
        dismissButton = {
            Row {
                if (editing) {
                    TextButton(onClick = onClear) {
                        Text(stringResource(R.string.unlock_clear), color = MaterialTheme.colorScheme.error)
                    }
                }
                TextButton(onClick = onDismiss) {
                    Text(stringResource(R.string.cancel))
                }
            }
        },
    )
}

@Composable
private fun NoticePill(text: String, onDismiss: () -> Unit) {
    AnimatedVisibility(true, enter = fadeIn(), exit = fadeOut()) {
        Surface(shape = RoundedCornerShape(14.dp), color = Color(0xE6261E10)) {
            Row(Modifier.padding(start = 12.dp, top = 6.dp, bottom = 6.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Outlined.WarningAmber, null, tint = Brand.warn, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(8.dp))
                Text(text, color = Color.White, style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f, fill = false))
                IconButton(onClick = onDismiss, modifier = Modifier.size(32.dp)) {
                    Icon(Icons.Outlined.Close, stringResource(R.string.close), tint = Color.White, modifier = Modifier.size(16.dp))
                }
            }
        }
    }
}
