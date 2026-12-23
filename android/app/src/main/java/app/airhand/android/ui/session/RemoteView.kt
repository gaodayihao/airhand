package app.airhand.android.ui.session

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Rect
import android.graphics.RectF
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.HapticFeedbackConstants
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.PixelCopy
import android.view.PointerIcon
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.ViewConfiguration
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import android.widget.FrameLayout
import androidx.annotation.RequiresApi
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import app.airhand.android.controller.CursorState
import app.airhand.android.controller.Input
import app.airhand.android.controller.PadState
import app.airhand.android.controller.VideoFit
import app.airhand.android.data.GameLayout
import app.airhand.android.data.GameStick
import app.airhand.android.data.ScaleMode
import app.airhand.android.data.VirtualMouse
import app.airhand.android.data.WheelMode
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sign

/**
 * 远程画面：SurfaceView 显示解码出来的画面，上面一层画指针和点按反馈。
 *
 * * 画面按比例缩放到视图里（[content] 是画面在视图里的位置），可以双指放大 / 移动；
 * * 触摸交给 [Gestures]；外接鼠标、键盘直接对应远端的鼠标、键盘；
 * * 被控端的光标隐藏了（游戏里转视角等）或者打开了锁定鼠标：发相对移动（[relative]）。
 *   外接鼠标这时被抓住（Android 8+ 的 pointer capture：系统指针隐藏、不会碰到屏幕边停下），
 *   发鼠标的原始移动量；触摸按画面大小换算成被控端的像素；
 * * 软键盘的输入经 [RemoteInputConnection] 交给 [KeyboardController]；
 * * 开着游戏按键（[setGame]）时，落在按钮上的手指归 [GameControls]，其余的手指照常交给 [Gestures]
 *   （[split]：左手按着摇杆、右手在空白处转视角，对 Gestures 来说只有一个手指）；编辑方案时（[editor]）
 *   触摸都交给 [LayoutEditor]，不发给对方。
 */
@SuppressLint("ViewConstructor")
class RemoteView(context: Context, private val host: Host) : FrameLayout(context), SurfaceHolder.Callback {

    interface Host {
        fun onSurface(surface: Surface?)

        /** 画面放大了 / 缩回去了：整个画面现在显示多大（本机像素），用来向对方要更清楚的画面 */
        fun onZoom(zoomed: Boolean, shownW: Float, shownH: Float)

        /**
         * 视图有多大（本机像素），没放大时不向对方要比它更大的画面；null：不按视图限制
         * （铺满 / 拉伸显示时，画面不是整个放进视图里）
         */
        fun onViewport(size: Pair<Int, Int>?)
        fun onInput(events: List<Any>, now: Boolean)
        fun onToggleKeyboard()
        fun onMouseMoved(mouse: VirtualMouse)

        /**
         * 游戏按键里画面上的手柄现在的样子（交给 Gamepads，和接着的手柄一样插到对方电脑上）；null：方案里没有手柄了，拔掉。
         * [rumble]：游戏让它震动时手机跟着震（方案里的"按下时振动"）
         */
        fun onScreenPad(state: PadState?, rumble: Boolean)
        val keyboard: KeyboardController
    }

    private val surfaceView = SurfaceView(context)
    private val overlay = Overlay(context)
    private val gameLayer = GameLayer(context, this)

    private var videoW = 0
    private var videoH = 0
    private val content = RectF()
    private val density = resources.displayMetrics.density

    /** 仅观看时放开本地设备和手势，返回控制时重新参与焦点导航。 */
    var interactive = true
        set(value) {
            if (field == value) return
            field = value
            isFocusable = value
            isFocusableInTouchMode = value
            if (!value) {
                capturedPadPointerId = MotionEvent.INVALID_POINTER_ID
                lastHoverValid = false
                hiddenMoveStartMs = 0L
                autoCaptureArmed = false
                smooth.cancel()
                touchpad.releaseButtons()
                touchpad.reset()
                gestures.cancel()
                game.releaseAll()
                releaseHardwareKeys()
                hiddenWhilePressed = false
                showCursor = false
            }
            updateCapture()
            updateRelative()
        }

    /** 弹出软键盘时为 true（这时视图才是一个"编辑框"） */
    var keyboardWanted = false

    /** 菜单、文件管理或连接遮罩层打开时为 true，此时外接键盘不拦截 Esc/Back 等按键 */
    var overlayOpen = false

    private val main = Handler(Looper.getMainLooper())
    private val timers = object : Gestures.Timers {
        override fun after(ms: Long, r: () -> Unit): Any {
            val runnable = Runnable { r() }
            main.postDelayed(runnable, ms)
            return runnable
        }

        override fun cancel(token: Any?) {
            (token as? Runnable)?.let { main.removeCallbacks(it) }
        }
    }

    val gestures = Gestures(object : Gestures.Out {
        override fun toRemote(x: Float, y: Float): Pair<Float, Float>? {
            if (content.width() <= 0f || content.height() <= 0f) return null
            return ((x - content.left) / content.width()).coerceIn(0f, 1f) to ((y - content.top) / content.height()).coerceIn(0f, 1f)
        }

        override fun contentSize() = content.width() to content.height()
        override fun move(nx: Float, ny: Float) {
            overlay.invalidate()
            host.onInput(listOf(Input.move(nx, ny)), false)
        }

        override fun delta(nx: Float, ny: Float) {
            // 画面宽 / 高的几分之几 → 被控端的像素（不知道对方屏幕多大时按画面的大小）
            val (w, h) = remoteSize ?: (videoW to videoH)
            sendDelta(nx * w, ny * h)
        }

        override fun button(button: String, down: Boolean) = game.gestureButton(button, down)
        override fun wheel(dx: Int, dy: Int) = host.onInput(listOf(Input.wheel(dx, dy)), false)
        override fun zoom(factor: Float, fx: Float, fy: Float) = zoomBy(factor, fx, fy)
        override fun pan(dx: Float, dy: Float) = panBy(dx, dy)
        override fun follow() = followCursor()
        override fun haptic() {
            performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
        }

        override fun longPressFeedback() {
            overlay.pulseCursor()
        }

        override fun draggingChanged(dragging: Boolean) {
            _trackpadDragging.value = dragging
        }

        override fun ripple(x: Float, y: Float) = overlay.ripple(x, y)
        override fun toggleKeyboard() = host.onToggleKeyboard()

        // 按下 / 抬起马上发，移动和别的移动一起合并着发（8 ms 一批）
        override fun touch(id: Int, phase: String, nx: Float, ny: Float) =
            host.onInput(listOf(Input.touch(id, phase, nx, ny)), phase != Gestures.MOVE)
    }, timers, ViewConfiguration.get(context).scaledTouchSlop.toFloat(), density)

    private val touchSlop = ViewConfiguration.get(context).scaledTouchSlop.toFloat()

    /** 游戏按钮可以放的地方：视图去掉刘海，留一点边（[updateGameArea]） */
    private val gameGeo = GameGeometry(density)

    /** 游戏按键发出去的输入：按键、点击马上发；转视角和别的相对移动一样换算、合并 */
    val game: GameControls = GameControls(object : GameControls.Out {
        override fun key(code: String, down: Boolean) = host.onInput(listOf(Input.key(code, down)), true)
        override fun button(button: String, down: Boolean) = host.onInput(listOf(Input.button(button, down)), true)
        override fun wheel(dy: Int) = host.onInput(listOf(Input.wheel(0, dy)), true)
        override fun mouseMoved(mouse: VirtualMouse) = host.onMouseMoved(mouse)
        override fun look(dx: Float, dy: Float) = lookBy(dx, dy)
        override fun pad(state: PadState) = host.onScreenPad(state, game.layout?.haptics != false)
        override fun haptic() {
            performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY)
        }

        override fun changed() {
            gameLayer.invalidate()
            gestures.virtualButtonHeld = game.pressed(MousePart.LEFT) || game.pressed(MousePart.RIGHT)
            // 按着鼠标键的按钮（开火、右键转视角）和按着外接鼠标的键一样算（updateRelative）
            if (gameMouse != game.holdsMouse) {
                gameMouse = game.holdsMouse
                updateRelative()
            }
        }
    }, timers, gameGeo, touchSlop)

    private var gameMouse = false

    /** 转视角的灵敏度（方案里的） */
    private var lookGain = 1f

    /** 正在编辑的方案：触摸都交给它，不发给对方 */
    var editor: LayoutEditor? = null
        set(v) {
            if (field === v) return
            field = v
            if (v != null) {
                game.releaseAll()
                gestures.cancel()
                freeIds.clear()
                touchpad.releaseButtons()
                touchpad.reset()
            }
            updateCapture()
            gameLayer.invalidate()
        }

    init {
        setBackgroundColor(Color.BLACK)
        surfaceView.holder.addCallback(this)
        surfaceView.pivotX = 0f
        surfaceView.pivotY = 0f
        addView(surfaceView, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        addView(overlay, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        addView(gameLayer, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        isFocusable = true
        isFocusableInTouchMode = true
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            defaultFocusHighlightEnabled = false
        }
    }

    // ───────────────────────────── 画面 ─────────────────────────────

    private val _videoSurface = MutableStateFlow<Surface?>(null)
    internal val videoSurface = _videoSurface.asStateFlow()

    private val _trackpadDragging = MutableStateFlow(false)
    val trackpadDragging = _trackpadDragging.asStateFlow()

    override fun surfaceCreated(holder: SurfaceHolder) {
        host.onSurface(holder.surface)
        _videoSurface.value = holder.surface
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {}

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        _videoSurface.value = null
        host.onSurface(null)
    }

    /** 截取当前远程桌面画面的缩略图（通过 PixelCopy 从 SurfaceView 读取硬件解码帧）。 */
    fun captureThumbnail(onCaptured: (Bitmap) -> Unit) {
        val w = videoW
        val h = videoH
        val surface = surfaceView.holder.surface
        if (w <= 0 || h <= 0 || surface == null || !surface.isValid) return
        val tw = 360
        val th = (360f * h / w).roundToInt().coerceIn(64, 360)
        val bmp = Bitmap.createBitmap(tw, th, Bitmap.Config.ARGB_8888)
        runCatching {
            PixelCopy.request(
                surfaceView,
                bmp,
                { result ->
                    if (result == PixelCopy.SUCCESS) onCaptured(bmp) else bmp.recycle()
                },
                main,
            )
        }.onFailure {
            bmp.recycle()
        }
    }

    fun setVideoSize(w: Int, h: Int) {
        if (w == videoW && h == videoH) return
        // 放大着、画面只是换了分辨率（放大之后向对方要了更清楚的画面，宽高比没变）：保持放大倍数和位置
        val keep = zoomed && scaleMode == ScaleMode.FIT && w > 0 && h > 0 && videoW > 0 && videoH > 0 &&
            content.width() > 0f && abs(w.toFloat() / h - videoW.toFloat() / videoH) < 0.02f * videoW / videoH
        val cx = if (keep) (width / 2f - content.left) / content.width() else 0f
        val cy = if (keep) (height / 2f - content.top) / content.height() else 0f
        videoW = w
        videoH = h
        if (keep) zoomAround(cx, cy) else fit()
    }

    /** 手机一直是完整显示，在此基础上双指放大；电视由菜单和画面里的黑边决定。 */
    private var scaleMode = ScaleMode.FIT
    private var tvCrop = TvCrop.FULL

    internal fun setTvScale(mode: ScaleMode, crop: TvCrop = TvCrop.FULL) {
        if (scaleMode == mode && tvCrop == crop) return
        scaleMode = mode
        tvCrop = crop
        reportViewport()
        fit()
    }

    private fun reportViewport() {
        if (width > 0 && height > 0) host.onViewport(if (scaleMode == ScaleMode.FIT) width to height else null)
    }

    /** 画面恢复为没有放大时的样子（按 [scaleMode]） */
    fun fit() {
        if (videoW == 0 || videoH == 0 || width == 0 || height == 0) return
        if (scaleMode == ScaleMode.AUTO) {
            val frame = tvCrop.frame(videoW, videoH, width, height)
            content.set(frame.left, frame.top, frame.left + frame.width, frame.top + frame.height)
        } else if (scaleMode == ScaleMode.STRETCH) {
            content.set(0f, 0f, width.toFloat(), height.toFloat())
        } else {
            val sx = width.toFloat() / videoW
            val sy = height.toFloat() / videoH
            val s = if (scaleMode == ScaleMode.FILL) max(sx, sy) else fitScale()
            val w = videoW * s
            val h = videoH * s
            content.set((width - w) / 2, (height - h) / 2, (width + w) / 2, (height + h) / 2)
        }
        rel = 1f
        // 两边的黑边可能不等宽，自动裁剪居中的是有效画面，不是整个 Surface。
        if (scaleMode != ScaleMode.AUTO) clamp()
        apply()
    }

    /** 底部被软键盘和快捷键栏占用的高度（像素）：不压缩画面，竖屏上移居中、横屏或放大时平移跟随光标 */
    private var keyboardInset = 0f

    private fun visibleHeight(): Float = (height - keyboardInset).coerceAtLeast(1f)

    fun setKeyboardInset(insetPx: Float) {
        val next = insetPx.coerceAtLeast(0f)
        if (abs(next - keyboardInset) < 1f) return
        val grew = next > keyboardInset
        keyboardInset = next
        if (width == 0 || height == 0 || content.width() <= 0f) return
        if (grew && keyboardInset > 0f && content.height() > visibleHeight()) {
            ensureCursorVisibleAboveKeyboard()
        } else {
            clamp()
            apply()
        }
    }

    /** 键盘盖住画面下半部分时，把当前光标位置平移到键盘正上方可视区（不缩小画面） */
    private fun ensureCursorVisibleAboveKeyboard() {
        val vh = visibleHeight()
        if (content.height() <= vh) {
            clamp()
            apply()
            return
        }
        val cy = content.top + gestures.cursorY * content.height()
        val margin = min(24f * density, vh * 0.25f)
        var dy = 0f
        if (cy > vh - margin) dy = (vh - margin) - cy
        else if (cy < margin) dy = margin - cy
        if (dy != 0f) content.offset(0f, dy)
        clamp()
        apply()
    }

    /** 用户放大的倍数（相对于完整显示） */
    private var rel = 1f

    val zoomed: Boolean get() = rel > 1.01f

    /**
     * 完整显示时的缩放比例。收到的画面是按视图的大小要的（见 [Host.onViewport]），比视图小一点点
     * （放大不到 [VideoFit.SNAP]）时按 1:1 显示：一个画面像素对一个屏幕像素，不做接近 1 倍的缩放（文字发虚）
     */
    private fun fitScale(): Float {
        if (videoW == 0 || videoH == 0 || width == 0) return 0f
        val s = min(width.toFloat() / videoW, height.toFloat() / videoH)
        return if (s >= 1f && s < VideoFit.SNAP) 1f else s
    }

    override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
        super.onLayout(changed, left, top, right, bottom)
        updateGameArea()
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        reportViewport()
        if (!zoomed || scaleMode != ScaleMode.FIT || oldw == 0 || oldh == 0 || content.width() <= 0f) {
            fit()
            return
        }
        // 放大着（例如弹出键盘、旋转）：保持放大倍数，视图中心对着的还是原来那一点
        zoomAround((oldw / 2f - content.left) / content.width(), (oldh / 2f - content.top) / content.height())
    }

    /** 保持放大倍数 [rel]，画面上的 (`cx`, `cy`)（相对位置）对着视图中心 */
    private fun zoomAround(cx: Float, cy: Float) {
        val s = fitScale() * rel
        val cw = videoW * s
        val ch = videoH * s
        content.set(width / 2f - cx * cw, height / 2f - cy * ch, width / 2f - cx * cw + cw, height / 2f - cy * ch + ch)
        clamp()
        apply()
    }

    private fun zoomBy(factor: Float, fx: Float, fy: Float) {
        val base = fitScale()
        if (base <= 0f || scaleMode != ScaleMode.FIT) return
        val cur = content.width() / videoW
        val next = (cur * factor).coerceIn(base, base * MAX_ZOOM)
        rel = next / base
        val f = next / cur
        content.set(
            fx - (fx - content.left) * f,
            fy - (fy - content.top) * f,
            fx - (fx - content.left) * f + content.width() * f,
            fy - (fy - content.top) * f + content.height() * f,
        )
        clamp()
        apply()
    }

    private fun panBy(dx: Float, dy: Float) {
        content.offset(dx, dy)
        clamp()
        apply()
    }

    /** 画面比可视区域小的方向居中，比可视区域大的方向不留黑边（弹键盘时以键盘上方为底边） */
    private fun clamp() {
        val w = width.toFloat()
        val vh = visibleHeight()
        if (content.width() <= w) {
            content.offsetTo((w - content.width()) / 2, content.top)
        } else {
            if (content.left > 0) content.offset(-content.left, 0f)
            if (content.right < w) content.offset(w - content.right, 0f)
        }
        if (content.height() <= vh) {
            content.offsetTo(content.left, (vh - content.height()) / 2)
        } else {
            if (content.top > 0) content.offset(0f, -content.top)
            if (content.bottom < vh) content.offset(0f, vh - content.bottom)
        }
    }

    /** 触控板模式放大时，或弹键盘遮挡画面下半部分时：指针快到可视区边上就挪动画面 */
    private fun followCursor() {
        val vh = visibleHeight()
        if (!zoomed && !(keyboardInset > 0f && content.height() > vh)) return
        val cx = content.left + gestures.cursorX * content.width()
        val cy = content.top + gestures.cursorY * content.height()
        val mx = width * 0.15f
        val my = min(vh * 0.2f, 32f * density)
        var dx = 0f
        var dy = 0f
        if (content.width() > width) {
            if (cx < mx) dx = mx - cx else if (cx > width - mx) dx = width - mx - cx
        }
        if (content.height() > vh) {
            if (cy < my) dy = my - cy else if (cy > vh - my) dy = vh - my - cy
        }
        if (dx != 0f || dy != 0f) panBy(dx, dy)
    }

    private fun apply() {
        if (width == 0 || height == 0) return
        surfaceView.pivotX = 0f
        surfaceView.pivotY = 0f
        surfaceView.scaleX = content.width() / width
        surfaceView.scaleY = content.height() / height
        // 平移对齐到整像素：1:1 显示时落在半个像素上，每个像素都会和旁边的混在一起
        surfaceView.translationX = content.left.roundToInt().toFloat()
        surfaceView.translationY = content.top.roundToInt().toFloat()
        overlay.invalidate()
        host.onZoom(zoomed, content.width(), content.height())
    }

    // ───────────────────────────── 指针 ─────────────────────────────

    /** 本机画不画远端指针：触控板 / 触屏模式画，直通（控制手机）和电视不画 */
    var showCursor = true
        set(v) {
            field = v
            overlay.invalidate()
        }

    /** 对方把光标画进了画面里时（[CursorState.inFrame]）也画本机的：跟手，只是有两个（设置里的 localCursor） */
    var localCursor = true
        set(v) {
            field = v
            overlay.invalidate()
        }

    private var cursor = CursorState()
    private var lastKeyboardInputMs = 0L

    /** 外接触控板调试日志开关（打开后输出 MotionEvent 原始字段到 logcat `AirhandTouchpad`） */
    var debugTouchpadLog = false

    fun setCursor(c: CursorState) {
        cursor = c
        if (c.visible) {
            hiddenMoveStartMs = 0L
            autoCaptureArmed = false
        }
        updateRelative()
        overlay.invalidate()
    }

    /** 记录最近一次键盘输入，避免 Windows “打字时隐藏指针” 误触发抓指针导致触控板轻触失灵 */
    fun noteKeyboardInput() {
        lastKeyboardInputMs = SystemClock.uptimeMillis()
        hiddenMoveStartMs = 0L
        autoCaptureArmed = false
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && hasPointerCapture() && !mouseLock) {
            updateCapture()
        }
    }

    // ───────────────────────────── 相对移动 ─────────────────────────────

    /** 锁定鼠标：不管被控端的光标是否隐藏，一直发相对移动 */
    var mouseLock = false
        set(v) {
            field = v
            updateRelative()
        }

    /** 锁屏 / 一键登录等场景临时禁止抢占 PointerCapture */
    var captureSuppressed = false
        set(v) {
            if (field != v) {
                field = v
                if (v) {
                    hiddenMoveStartMs = 0L
                    autoCaptureArmed = false
                }
                updateCapture()
            }
        }

    private var capturedPadPointerId = MotionEvent.INVALID_POINTER_ID
    private var capturedPadLastX = 0f
    private var capturedPadLastY = 0f
    private var lastHoverX = 0f
    private var lastHoverY = 0f
    private var lastHoverValid = false
    private var hiddenMoveStartMs = 0L
    private var autoCaptureArmed = false

    /** 被控端当前显示器的大小（像素），触摸的相对移动按它换算 */
    private var remoteSize: Pair<Int, Int>? = null

    fun setRemoteSize(w: Int, h: Int) {
        remoteSize = if (w > 0 && h > 0) w to h else null
    }

    /** 切屏时同步把本地光标指针放到屏幕正中（与被控端切屏居中的位置一致） */
    fun centerCursor() {
        gestures.setCursor(0.5f, 0.5f)
        overlay.invalidate()
    }

    /** 还不够一个像素的移动量 */
    private var fracX = 0f
    private var fracY = 0f

    /**
     * 按着键（外接鼠标的键、触摸拖动）期间被控端隐藏过光标：松开之前一直当作隐藏。这是防御性的：万一转视角时
     * 光标隐藏 / 出现来回跳（被控端的检测抖动、个别游戏自己在闪），跟着它改回发位置，视角会乱跳，外接鼠标也来回
     * 抓住、放开。实际游戏里还没见过这样跳（以前魔兽世界里的反复锁定是控制台把按着的键当成了松开，见
     * client/src/lib/input.ts 的 buttonsAfter）。代价：游戏在按着键时真的把光标显示出来，要等松开才改回发位置
     */
    private var hiddenWhilePressed = false

    /** 发相对移动：被控端的光标隐藏了（按着键时见 [hiddenWhilePressed]），或者打开了锁定鼠标。按键变了也要调用 */
    private fun updateRelative() {
        val pressed = mouseButtons != 0 || gestures.pressing || game.holdsMouse
        val held = pressed && (hiddenWhilePressed || !cursor.visible)
        if (held != hiddenWhilePressed) {
            hiddenWhilePressed = held
            overlay.invalidate()
        }
        if (cursor.visible && !hiddenWhilePressed) {
            hiddenMoveStartMs = 0L
            autoCaptureArmed = false
        } else if ((mouseButtons != 0 || hiddenWhilePressed) && !captureSuppressed) {
            autoCaptureArmed = true
        }
        val r = interactive && (mouseLock || !cursor.visible || hiddenWhilePressed)
        if (gestures.relative != r) {
            gestures.relative = r
            fracX = 0f
            fracY = 0f
        }
        updateCapture()
    }

    private fun sendDelta(dx: Float, dy: Float) {
        fracX += dx
        fracY += dy
        val ix = fracX.toInt()
        val iy = fracY.toInt()
        if (ix == 0 && iy == 0) return
        fracX -= ix
        fracY -= iy
        host.onInput(listOf(Input.delta(ix, iy)), false)
    }

    /** 游戏按键转视角：手指移动了多少像素，和触屏拖动一样按画面大小换算，再乘上灵敏度 */
    private fun lookBy(dx: Float, dy: Float) {
        if (content.width() <= 0f || content.height() <= 0f) return
        val (w, h) = remoteSize ?: (videoW to videoH)
        sendDelta(dx / content.width() * w * lookGain, dy / content.height() * h * lookGain)
    }

    /** 用过外接鼠标（才去抓鼠标：只用触摸屏时没必要） */
    private var mouseSeen = false

    /** 相对移动时抓住外接鼠标：系统指针隐藏，鼠标事件都交给 [onCapturedPointerEvent]（原始移动量） */
    private fun updateCapture() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val want = interactive && mouseSeen && hasWindowFocus() && editor == null && !captureSuppressed &&
            (mouseLock || ((!cursor.visible || hiddenWhilePressed) && autoCaptureArmed))
        if (want && !hasPointerCapture()) {
            requestPointerCapture()
        } else if (!want && hasPointerCapture()) {
            capturedPadPointerId = MotionEvent.INVALID_POINTER_ID
            releasePointerCapture()
        }
    }

    /**
     * 外接鼠标在画面上时不显示系统指针：对方的光标本机已经画了（[Overlay]，或者画在画面里），再叠一个系统的就有两个。
     * 直通（控制手机）不画光标，系统指针照常显示；抓住鼠标时系统自己会隐藏
     */
    override fun onResolvePointerIcon(event: MotionEvent, pointerIndex: Int): PointerIcon? {
        if (interactive && showCursor && editor == null && content.contains(event.getX(pointerIndex), event.getY(pointerIndex))) {
            return PointerIcon.getSystemIcon(context, PointerIcon.TYPE_NULL)
        }
        return super.onResolvePointerIcon(event, pointerIndex)
    }

    override fun onCapturedPointerEvent(e: MotionEvent): Boolean {
        if (!interactive) return false
        logTouchpadEvent("captured", e)
        if (e.actionMasked == MotionEvent.ACTION_SCROLL) {
            scroll(e)
            return true
        }
        if (e.isFromSource(InputDevice.SOURCE_MOUSE_RELATIVE)) {
            // 抓住时的坐标就是移动量（一个事件里可能带着几次采样）
            var dx = e.x
            var dy = e.y
            for (i in 0 until e.historySize) {
                dx += e.getHistoricalX(i)
                dy += e.getHistoricalY(i)
            }
            if (dx != 0f || dy != 0f) sendDelta(dx, dy)
        } else if (e.isFromSource(InputDevice.SOURCE_TOUCHPAD)) {
            when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    capturedPadPointerId = e.getPointerId(0)
                    capturedPadLastX = e.x
                    capturedPadLastY = e.y
                }
                MotionEvent.ACTION_MOVE, MotionEvent.ACTION_HOVER_MOVE -> {
                    if (e.pointerCount == 1) {
                        val idx = e.findPointerIndex(capturedPadPointerId).let { if (it >= 0) it else 0 }
                        val pid = e.getPointerId(idx)
                        val x = e.getX(idx)
                        val y = e.getY(idx)
                        if (pid == capturedPadPointerId) {
                            val dx = x - capturedPadLastX
                            val dy = y - capturedPadLastY
                            if (dx != 0f || dy != 0f) sendDelta(dx, dy)
                        }
                        capturedPadPointerId = pid
                        capturedPadLastX = x
                        capturedPadLastY = y
                    } else {
                        capturedPadPointerId = MotionEvent.INVALID_POINTER_ID
                    }
                }
                MotionEvent.ACTION_POINTER_DOWN -> {
                    capturedPadPointerId = MotionEvent.INVALID_POINTER_ID
                }
                MotionEvent.ACTION_POINTER_UP -> {
                    if (e.pointerCount == 2) {
                        val remainIdx = if (e.actionIndex == 0) 1 else 0
                        capturedPadPointerId = e.getPointerId(remainIdx)
                        capturedPadLastX = e.getX(remainIdx)
                        capturedPadLastY = e.getY(remainIdx)
                    } else {
                        capturedPadPointerId = MotionEvent.INVALID_POINTER_ID
                    }
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    capturedPadPointerId = MotionEvent.INVALID_POINTER_ID
                }
            }
        } else if (e.isFromSource(InputDevice.SOURCE_MOUSE)) {
            val dx = e.getAxisValue(MotionEvent.AXIS_RELATIVE_X)
            val dy = e.getAxisValue(MotionEvent.AXIS_RELATIVE_Y)
            if (dx != 0f || dy != 0f) sendDelta(dx, dy)
        }
        when (e.actionMasked) {
            MotionEvent.ACTION_BUTTON_PRESS -> touchpad.onButtonPress(e.actionButton, e.buttonState)
            MotionEvent.ACTION_BUTTON_RELEASE -> touchpad.onButtonRelease(e.actionButton, e.buttonState)
            else -> {
                val upOrCancel = e.actionMasked == MotionEvent.ACTION_UP || e.actionMasked == MotionEvent.ACTION_CANCEL
                touchpad.syncButtons(if (upOrCancel) 0 else e.buttonState)
            }
        }
        return true
    }

    private data class CursorPulse(
        val x: Float,
        val y: Float,
        val startMs: Long,
        val bitmap: Bitmap?,
        val hotX: Int,
        val hotY: Int,
        val baseScale: Float,
    )

    private inner class Overlay(context: Context) : View(context) {
        private val paint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
        private val arrow = Path().apply {
            // 默认箭头（对方还没发光标形状时）
            moveTo(0f, 0f); lineTo(0f, 17f); lineTo(4.2f, 13f); lineTo(7f, 19.5f); lineTo(9.6f, 18.4f)
            lineTo(6.9f, 12.2f); lineTo(12.4f, 12.2f); close()
        }
        private val ripples = ArrayList<Triple<Float, Float, Long>>()
        private val cursorPulses = ArrayList<CursorPulse>()

        fun ripple(x: Float, y: Float) {
            ripples += Triple(x, y, SystemClock.uptimeMillis())
            invalidate()
        }

        fun pulseCursor() {
            if (content.width() <= 0f || content.height() <= 0f) return
            val x = content.left + gestures.cursorX * content.width()
            val y = content.top + gestures.cursorY * content.height()
            val bmp = cursor.bitmap?.takeUnless { it.isRecycled }
            val baseScale = if (bmp != null) {
                (content.width() / max(1, videoW)).coerceIn(22 * density / bmp.height, 44 * density / bmp.height)
            } else {
                density * 1.15f
            }
            cursorPulses += CursorPulse(
                x = x,
                y = y,
                startMs = SystemClock.uptimeMillis(),
                bitmap = bmp,
                hotX = cursor.hotX,
                hotY = cursor.hotY,
                baseScale = baseScale,
            )
            invalidate()
        }

        override fun onDraw(canvas: Canvas) {
            val now = SystemClock.uptimeMillis()
            // 点按反馈：一个淡出的圆
            val it = ripples.iterator()
            while (it.hasNext()) {
                val (x, y, t) = it.next()
                val k = (now - t) / 350f
                if (k >= 1f) {
                    it.remove()
                    continue
                }
                paint.style = Paint.Style.FILL
                paint.color = Color.WHITE
                paint.alpha = ((1f - k) * 90).toInt()
                canvas.drawCircle(x, y, (18 + 22 * k) * density, paint)
            }

            // 长按触发提示：细圆环扩散 + 当前光标图标围绕中心快速放大淡出
            val pulseIt = cursorPulses.iterator()
            while (pulseIt.hasNext()) {
                val p = pulseIt.next()
                val k = (now - p.startMs) / 260f
                if (k >= 1f) {
                    pulseIt.remove()
                    continue
                }
                val e = 1f - (1f - k) * (1f - k)
                val radius = (6f + 20f * e) * density
                paint.style = Paint.Style.STROKE
                paint.color = Color.BLACK
                paint.strokeWidth = 2.6f * density
                paint.alpha = ((1f - k) * 110).toInt()
                canvas.drawCircle(p.x, p.y, radius, paint)
                paint.color = Color.WHITE
                paint.strokeWidth = 1.5f * density
                paint.alpha = ((1f - k) * 210).toInt()
                canvas.drawCircle(p.x, p.y, radius, paint)

                val mult = 1f + 0.85f * e
                val alpha = ((1f - k) * 190).toInt().coerceIn(0, 255)
                val bmp = p.bitmap
                if (bmp != null && !bmp.isRecycled) {
                    val left = p.x - p.hotX * p.baseScale
                    val top = p.y - p.hotY * p.baseScale
                    val cx = left + bmp.width * p.baseScale * 0.5f
                    val cy = top + bmp.height * p.baseScale * 0.5f
                    canvas.save()
                    canvas.scale(mult, mult, cx, cy)
                    canvas.translate(left, top)
                    canvas.scale(p.baseScale, p.baseScale)
                    paint.alpha = alpha
                    canvas.drawBitmap(bmp, 0f, 0f, paint)
                    canvas.restore()
                } else {
                    val cx = p.x + 6.2f * p.baseScale
                    val cy = p.y + 9.75f * p.baseScale
                    canvas.save()
                    canvas.scale(mult, mult, cx, cy)
                    canvas.translate(p.x, p.y)
                    canvas.scale(p.baseScale, p.baseScale)
                    paint.style = Paint.Style.FILL
                    paint.color = Color.WHITE
                    paint.alpha = alpha
                    canvas.drawPath(arrow, paint)
                    paint.style = Paint.Style.STROKE
                    paint.strokeWidth = 1.2f
                    paint.color = Color.BLACK
                    paint.alpha = alpha
                    canvas.drawPath(arrow, paint)
                    canvas.restore()
                }
            }
            if (ripples.isNotEmpty() || cursorPulses.isNotEmpty()) postInvalidateOnAnimation()

            // 光标已经画在画面里了（对方拖动、缩放窗口等）：默认照样画（跟手），设置里关掉了就只看画面里的
            if (!showCursor || !cursor.visible || hiddenWhilePressed || (cursor.inFrame && !localCursor) || content.width() <= 0f) return
            val x = content.left + gestures.cursorX * content.width()
            val y = content.top + gestures.cursorY * content.height()
            val bmp: Bitmap? = cursor.bitmap
            if (bmp != null) {
                // 按画面的缩放比例画，但不小于 22dp、不大于 44dp
                val s = (content.width() / max(1, videoW)).coerceIn(22 * density / bmp.height, 44 * density / bmp.height)
                canvas.save()
                canvas.translate(x - cursor.hotX * s, y - cursor.hotY * s)
                canvas.scale(s, s)
                paint.alpha = 255
                canvas.drawBitmap(bmp, 0f, 0f, paint)
                canvas.restore()
            } else {
                canvas.save()
                canvas.translate(x, y)
                canvas.scale(density * 1.15f, density * 1.15f)
                paint.alpha = 255
                paint.style = Paint.Style.FILL
                paint.color = Color.WHITE
                canvas.drawPath(arrow, paint)
                paint.style = Paint.Style.STROKE
                paint.strokeWidth = 1.2f
                paint.color = Color.BLACK
                canvas.drawPath(arrow, paint)
                canvas.restore()
            }
        }
    }

    // ───────────────────────────── 触摸 / 鼠标 ─────────────────────────────

    private var activeTouchEvent: MotionEvent? = null

    private val touchpad = TouchpadStateMachine(
        touchSlop = touchSlop,
        notchPx = SwipeWheel.NOTCH_DP * density,
        out = object : TouchpadStateMachine.Out {
            override fun move(x: Float, y: Float) {
                val ev = activeTouchEvent
                if (ev != null) moveMouse(ev) else moveAbsolute(x, y)
            }

            override fun buttons(events: List<Pair<String, Boolean>>) {
                if (events.isNotEmpty()) host.onInput(events.map { (name, down) -> Input.button(name, down) }, true)
            }

            override fun wheel(h: Float, v: Float, eventTimeMs: Long) = wheelBy(h, v, eventTimeMs)

            override fun onButtonsChanged(newMask: Int) {
                updateRelative()
            }
        },
    )

    private val mouseButtons: Int get() = touchpad.mouseButtons

    private fun isPointerDevice(e: MotionEvent): Boolean =
        e.isFromSource(InputDevice.SOURCE_MOUSE) ||
            (e.isFromSource(InputDevice.SOURCE_TOUCHPAD) && gestures.mode != Gestures.Mode.PASSTHROUGH)

    /** 被系统改成单指滑动的外接鼠标滚轮（[SwipeWheel]）；编辑方案时和真的滚轮一样不发 */
    private val swipeWheel = SwipeWheel(SwipeWheel.NOTCH_DP * density) { h, v, t ->
        if (editor == null) wheelBy(h.toFloat(), v.toFloat(), t)
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(e: MotionEvent): Boolean {
        if (!interactive) return false
        val fromPointer = isPointerDevice(e)
        if (e.isFromSource(InputDevice.SOURCE_MOUSE)) swipeWheel.pointerAt(e.x, e.y)
        // 先认被系统改成滑动的滚轮：编辑方案时也不能拿它拖按钮
        if (!fromPointer && swipeWheel.touch(e.actionMasked, e.x, e.y, e.eventTime, swipeLike(e))) return true
        editor?.let {
            edit(it, e)
            return true
        }
        if (fromPointer) {
            logTouchpadEvent("touch", e)
            return mouse(e)
        }
        val wasPressing = gestures.pressing
        if (game.active) split(e) else touch(e)
        if (gestures.pressing != wasPressing) updateRelative()
        return true
    }

    private fun touch(e: MotionEvent) {
        val t = e.eventTime
        fun pt(i: Int) = Gestures.P(e.getPointerId(i), e.getX(i), e.getY(i))
        fun pts() = (0 until e.pointerCount).map { pt(it) }
        when (e.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                gestures.down(pt(0), t)
                overlay.invalidate()
            }
            MotionEvent.ACTION_POINTER_DOWN -> gestures.pointerDown(pt(e.actionIndex), pts(), t)
            MotionEvent.ACTION_MOVE -> gestures.move(pts(), t)
            MotionEvent.ACTION_POINTER_UP -> gestures.pointerUp(pt(e.actionIndex), e.pointerCount - 1, t)
            MotionEvent.ACTION_UP -> gestures.up(pt(e.actionIndex), t)
            MotionEvent.ACTION_CANCEL -> gestures.cancel()
        }
    }

    /** 交给 [gestures] 的手指（没有落在游戏按钮上的），按落下的先后 */
    private val freeIds = ArrayList<Int>()

    /**
     * 开着游戏按键时分手指：落在按钮上的从按下到抬起都归 [game]，其余的交给 [gestures]。
     * Gestures 只看得到它自己的手指：第一个是 `down`，之后的是 `pointerDown`，最后一个抬起是 `up`
     */
    private fun split(e: MotionEvent) {
        val t = e.eventTime
        fun pt(i: Int) = Gestures.P(e.getPointerId(i), e.getX(i), e.getY(i))
        fun free() = (0 until e.pointerCount).map(::pt).filter { it.id in freeIds }
        when (e.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                if (e.actionMasked == MotionEvent.ACTION_DOWN) {
                    // 新的一次触摸：上一次漏掉的抬起（不应该发生）不再算
                    game.lift()
                    freeIds.clear()
                }
                val p = pt(e.actionIndex)
                if (game.down(p.id, p.x, p.y)) return
                freeIds += p.id
                val ps = free()
                if (ps.size == 1) {
                    gestures.down(p, t)
                    overlay.invalidate()
                } else {
                    gestures.pointerDown(p, ps, t)
                }
            }
            MotionEvent.ACTION_MOVE -> {
                for (i in 0 until e.pointerCount) {
                    val id = e.getPointerId(i)
                    if (game.owns(id)) game.move(id, e.getX(i), e.getY(i))
                }
                val ps = free()
                if (ps.isNotEmpty()) gestures.move(ps, t)
            }
            MotionEvent.ACTION_POINTER_UP, MotionEvent.ACTION_UP -> {
                val p = pt(e.actionIndex)
                if (game.up(p.id, p.x, p.y)) return
                if (freeIds.remove(p.id)) {
                    if (freeIds.isEmpty()) gestures.up(p, t) else gestures.pointerUp(p, freeIds.size, t)
                }
            }
            MotionEvent.ACTION_CANCEL -> {
                game.lift()
                if (freeIds.isNotEmpty()) gestures.cancel()
                freeIds.clear()
            }
        }
    }

    /** 编辑方案：手指（和外接鼠标）都用来摆放按钮 */
    private fun edit(ed: LayoutEditor, e: MotionEvent) {
        when (e.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN ->
                ed.down(e.getPointerId(e.actionIndex), e.getX(e.actionIndex), e.getY(e.actionIndex))
            MotionEvent.ACTION_MOVE -> for (i in 0 until e.pointerCount) ed.move(e.getPointerId(i), e.getX(i), e.getY(i))
            MotionEvent.ACTION_POINTER_UP, MotionEvent.ACTION_UP -> ed.up(e.getPointerId(e.actionIndex))
            MotionEvent.ACTION_CANCEL -> ed.cancel()
        }
    }

    // ───────────────────────────── 游戏按键 ─────────────────────────────

    /**
     * 显示游戏按键用的方案；null 收起。换了、收起都先把按着的松开；开 / 关之间正在进行的手势作废
     * （手指不会一半算按钮、一半算手势）
     */
    fun setGame(layout: GameLayout?, mouse: VirtualMouse?) {
        if ((layout == null) != (game.layout == null) || (mouse == null) != (game.mouse == null)) {
            gestures.cancel()
            freeIds.clear()
        }
        game.layout = layout
        game.applyMouse(mouse)
        lookGain = layout?.look ?: 1f
        gestures.lookGain = layout?.look
        updateGestureExclusion()
    }

    /** 画面上的手柄不用了（关掉了游戏按键、换了没有手柄的方案）：对方拔掉它。只是收起（打开键盘、编辑）时不拔 */
    fun screenPadGone() = host.onScreenPad(null, false)

    /**
     * 摇杆、贴着屏幕边的按钮不让系统的返回手势抢走（Android 10+ 的手势导航：从左右边缘滑入是返回，
     * 拇指推摇杆时很容易碰到）。系统每条边最多让出 200dp，从下往上算，摇杆一般在下面
     */
    private fun updateGestureExclusion() {
        val rects = ArrayList<Rect>()
        if (gameGeo.ready) game.mouseFrame?.let {
            rects += Rect(it.left.toInt(), it.top.toInt(), it.right.toInt(), it.bottom.toInt())
        }
        if (gameGeo.ready) game.layout?.controls?.forEach { c ->
            val r = gameGeo.radius(c) * (if (c is GameStick) 1.3f else 1.15f)
            val x = gameGeo.cx(c)
            val y = gameGeo.cy(c)
            rects += Rect((x - r).toInt(), (y - r).toInt(), (x + r).toInt(), (y + r).toInt())
        }
        ViewCompat.setSystemGestureExclusionRects(this, rects)
    }

    /** 开始编辑一个方案（设到 [editor] 才生效） */
    fun newEditor(layout: GameLayout): LayoutEditor =
        LayoutEditor(layout, gameGeo, touchSlop, redraw = { gameLayer.invalidate() }, tick = {
            performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
        })

    /** 按钮可以放的地方：去掉刘海（画面铺到了刘海里），再留 6dp 的边 */
    private fun updateGameArea() {
        val cut = ViewCompat.getRootWindowInsets(this)?.getInsets(WindowInsetsCompat.Type.displayCutout())
        val m = 6 * density
        gameGeo.set(
            (cut?.left ?: 0) + m,
            (cut?.top ?: 0) + m,
            width - (cut?.right ?: 0) - m,
            height - (cut?.bottom ?: 0) - m,
        )
        updateGestureExclusion()
        gameLayer.invalidate()
    }

    override fun onGenericMotionEvent(e: MotionEvent): Boolean {
        val fromTouchpad = e.isFromSource(InputDevice.SOURCE_TOUCHPAD) && gestures.mode != Gestures.Mode.PASSTHROUGH
        if (!interactive || (!e.isFromSource(InputDevice.SOURCE_CLASS_POINTER) && !fromTouchpad)) {
            return super.onGenericMotionEvent(e)
        }
        // 鼠标指针停在哪（编辑方案时也记着）：被系统改成滑动的滚轮从这里开始
        if (e.isFromSource(InputDevice.SOURCE_MOUSE)) swipeWheel.pointerAt(e.x, e.y)
        // 编辑方案时不操作对方
        if (editor != null) return true
        logTouchpadEvent("generic", e)
        when (e.actionMasked) {
            MotionEvent.ACTION_HOVER_MOVE -> {
                if (e.isFromSource(InputDevice.SOURCE_CLASS_POINTER)) moveMouse(e)
                return true
            }
            MotionEvent.ACTION_HOVER_EXIT -> {
                lastHoverValid = false
                return true
            }
            MotionEvent.ACTION_SCROLL -> {
                scroll(e)
                return true
            }
            MotionEvent.ACTION_BUTTON_PRESS -> {
                if (e.isFromSource(InputDevice.SOURCE_CLASS_POINTER)) moveMouse(e)
                touchpad.onButtonPress(e.actionButton, e.buttonState)
                return true
            }
            MotionEvent.ACTION_BUTTON_RELEASE -> {
                touchpad.onButtonRelease(e.actionButton, e.buttonState)
                return true
            }
        }
        return super.onGenericMotionEvent(e)
    }

    /** 外接鼠标的滚轮（方向、速度、滚动模式和平滑滚动看设置，[setWheel]） */
    private val wheel = MouseWheel()
    private var smoothWheel = false
    private val smooth = SmoothWheel(timers) { dx, dy ->
        host.onInput(listOf(Input.wheel(dx, dy)), false)
    }

    fun setWheel(reverse: Boolean, percent: Int, mode: WheelMode, smoothEnabled: Boolean) {
        wheel.reverse = reverse
        wheel.percent = percent
        wheel.mode = mode
        smoothWheel = smoothEnabled
        if (!smoothEnabled) smooth.cancel()
    }

    fun setTouchScroll(percent: Int, fling: Boolean) {
        gestures.touchScrollPercent = percent
        gestures.touchScrollFling = fling
    }

    private fun scroll(e: MotionEvent) =
        wheelBy(e.getAxisValue(MotionEvent.AXIS_HSCROLL), e.getAxisValue(MotionEvent.AXIS_VSCROLL), e.eventTime)

    /** 滚轮滚了 [h] / [v] 格（AXIS_HSCROLL / AXIS_VSCROLL，向右 / 向上为正），[t] 是事件的时间 */
    private fun wheelBy(h: Float, v: Float, t: Long) {
        val (dx, dy) = wheel.steps(h, v, t) ?: return
        if (smoothWheel) smooth.add(dx, dy) else host.onInput(listOf(Input.wheel(dx, dy)), true)
    }

    /** 看着像被系统改成滑动的滚轮：触屏来的、工具类型 UNKNOWN、只有一个点、没有按键（见 [SwipeWheel]） */
    private fun swipeLike(e: MotionEvent) = e.pointerCount == 1 && e.buttonState == 0 &&
        e.getToolType(0) == MotionEvent.TOOL_TYPE_UNKNOWN && e.isFromSource(InputDevice.SOURCE_TOUCHSCREEN)

    private fun moveMouse(e: MotionEvent) {
        if (!mouseSeen && e.isFromSource(InputDevice.SOURCE_MOUSE)) {
            mouseSeen = true
            updateCapture()
        }
        val pointerCaptureActive = Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && hasPointerCapture()
        if (mouseLock || pointerCaptureActive || hiddenWhilePressed) {
            // 锁定鼠标 / 抓指针 / 按住键期间光标隐藏：用相对移动量，缺失时回退悬停坐标差值
            val relX = e.getAxisValue(MotionEvent.AXIS_RELATIVE_X)
            val relY = e.getAxisValue(MotionEvent.AXIS_RELATIVE_Y)
            val (dx, dy) = if (relX != 0f || relY != 0f) {
                relX to relY
            } else if (lastHoverValid) {
                (e.x - lastHoverX) to (e.y - lastHoverY)
            } else {
                0f to 0f
            }
            lastHoverX = e.x
            lastHoverY = e.y
            lastHoverValid = true
            if (dx != 0f || dy != 0f) sendDelta(dx, dy)
            return
        }
        lastHoverX = e.x
        lastHoverY = e.y
        lastHoverValid = true
        moveAbsolute(e.x, e.y)
        if (!cursor.visible) {
            val now = SystemClock.uptimeMillis()
            if (!captureSuppressed && (lastKeyboardInputMs == 0L || now - lastKeyboardInputMs >= TYPING_CAPTURE_SUPPRESS_MS)) {
                if (hiddenMoveStartMs == 0L) {
                    hiddenMoveStartMs = now
                } else if (!autoCaptureArmed && now - hiddenMoveStartMs >= AUTO_CAPTURE_MOVE_MS) {
                    autoCaptureArmed = true
                    updateCapture()
                }
            } else {
                hiddenMoveStartMs = 0L
            }
        } else {
            hiddenMoveStartMs = 0L
        }
    }

    private fun moveAbsolute(x: Float, y: Float) {
        if (content.width() <= 0f || content.height() <= 0f) return
        val nx = ((x - content.left) / content.width()).coerceIn(0f, 1f)
        val ny = ((y - content.top) / content.height()).coerceIn(0f, 1f)
        gestures.setCursor(nx, ny)
        overlay.invalidate()
        host.onInput(listOf(Input.move(nx, ny)), false)
    }

    /** 外接鼠标 / 触控板统一入口：按 buttonState 分流物理拖动与无按键轻触 / 双指滚动 */
    private fun mouse(e: MotionEvent): Boolean {
        if (!mouseSeen && e.isFromSource(InputDevice.SOURCE_MOUSE)) {
            mouseSeen = true
            updateCapture()
        }
        val pointerCount = e.pointerCount.coerceAtLeast(1)
        var sumX = 0f
        var sumY = 0f
        for (i in 0 until pointerCount) {
            sumX += e.getX(i)
            sumY += e.getY(i)
        }
        val cx = sumX / pointerCount
        val cy = sumY / pointerCount
        val isTwoFingerSwipe = Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE &&
            e.classification == MotionEvent.CLASSIFICATION_TWO_FINGER_SWIPE
        val gestureScrollX = if (isTwoFingerSwipe) e.getAxisValue(MotionEvent.AXIS_GESTURE_SCROLL_X_DISTANCE) else 0f
        val gestureScrollY = if (isTwoFingerSwipe) e.getAxisValue(MotionEvent.AXIS_GESTURE_SCROLL_Y_DISTANCE) else 0f
        activeTouchEvent = e
        try {
            touchpad.onTouch(
                actionMasked = e.actionMasked,
                x = e.x,
                y = e.y,
                pointerCount = pointerCount,
                cx = cx,
                cy = cy,
                buttonState = e.buttonState,
                isTwoFingerSwipe = isTwoFingerSwipe,
                gestureScrollX = gestureScrollX,
                gestureScrollY = gestureScrollY,
                eventTimeMs = e.eventTime,
                isSourcePointer = e.isFromSource(InputDevice.SOURCE_CLASS_POINTER),
            )
        } finally {
            activeTouchEvent = null
        }
        return true
    }

    private fun logTouchpadEvent(stage: String, e: MotionEvent) {
        if (!debugTouchpadLog) return
        val cls = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) e.classification else -1
        val gx = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            e.getAxisValue(MotionEvent.AXIS_GESTURE_SCROLL_X_DISTANCE)
        } else 0f
        val gy = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            e.getAxisValue(MotionEvent.AXIS_GESTURE_SCROLL_Y_DISTANCE)
        } else 0f
        val tool = if (e.pointerCount > 0) e.getToolType(0) else -1
        Log.d(
            TOUCHPAD_LOG_TAG,
            "$stage src=0x${Integer.toHexString(e.source)} act=${MotionEvent.actionToString(e.actionMasked)} " +
                "btn=0x${Integer.toHexString(e.buttonState)} actBtn=0x${Integer.toHexString(e.actionButton)} " +
                "cls=$cls ptrs=${e.pointerCount} tool=$tool pos=(${e.x},${e.y}) " +
                "scroll=(${e.getAxisValue(MotionEvent.AXIS_HSCROLL)},${e.getAxisValue(MotionEvent.AXIS_VSCROLL)}) " +
                "gesture=($gx,$gy)",
        )
    }

    // ───────────────────────────── 键盘 ─────────────────────────────

    override fun onCheckIsTextEditor(): Boolean = keyboardWanted

    override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection? {
        if (!keyboardWanted) return null
        RemoteInputConnection.configure(outAttrs)
        return RemoteInputConnection(this, host.keyboard)
    }

    private var showPending = false

    /** 弹出软键盘。菜单（另一个窗口）刚关上时窗口还没拿回焦点，等拿到焦点再弹 */
    fun showKeyboard() {
        keyboardWanted = true
        requestFocus()
        if (hasWindowFocus()) doShowKeyboard() else showPending = true
    }

    private fun doShowKeyboard() {
        val imm = context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
        imm.restartInput(this)
        imm.showSoftInput(this, 0)
        (context as? android.app.Activity)?.window?.let {
            WindowCompat.getInsetsController(it, this).show(WindowInsetsCompat.Type.ime())
        }
    }

    override fun onWindowFocusChanged(hasWindowFocus: Boolean) {
        super.onWindowFocusChanged(hasWindowFocus)
        if (hasWindowFocus && showPending && keyboardWanted) {
            showPending = false
            post { doShowKeyboard() }
        }
        // 拿到焦点才能抓住鼠标（失去焦点时系统自己会放开）
        updateCapture()
        shortcutCapture?.focus(hasWindowFocus && topResumed)
        // 菜单、通知栏、切到后台：游戏按键按着的都松开（手指的抬起不一定会送到这里），切换着的也松开，
        // 不然角色会一直走下去；外接键盘按着的键也一样
        if (!hasWindowFocus) {
            capturedPadPointerId = MotionEvent.INVALID_POINTER_ID
            lastHoverValid = false
            hiddenMoveStartMs = 0L
            autoCaptureArmed = false
            smooth.cancel()
            touchpad.releaseButtons()
            touchpad.reset()
            game.releaseAll()
            releaseHardwareKeys()
        }
    }

    override fun onDetachedFromWindow() {
        shortcutCapture?.focus(false)
        capturedPadPointerId = MotionEvent.INVALID_POINTER_ID
        lastHoverValid = false
        hiddenMoveStartMs = 0L
        autoCaptureArmed = false
        smooth.cancel()
        touchpad.releaseButtons()
        touchpad.reset()
        gestures.cancel()
        game.releaseAll()
        super.onDetachedFromWindow()
    }

    fun hideKeyboard() {
        showPending = false
        val wasWanted = keyboardWanted
        keyboardWanted = false
        host.keyboard.composing = ""
        val imm = context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
        imm.hideSoftInputFromWindow(windowToken, 0)
        (context as? android.app.Activity)?.window?.let {
            WindowCompat.getInsetsController(it, this).hide(WindowInsetsCompat.Type.ime())
        }
        if (wasWanted || imm.isActive(this)) imm.restartInput(this)
    }

    /**
     * 外接键盘的按键（[SessionActivity.dispatchKeyEvent] 把窗口收到的都先交给这里）：焦点不在画面上也发给对方。
     * 返回、音量键等留给本机；电视上、编辑游戏按键时不发。返回是否发了
     */
    fun hardwareKey(e: KeyEvent): Boolean {
        if (!interactive || editor != null || overlayOpen || !hasWindowFocus()) return false
        if (e.device?.isVirtual != false) return false
        if (e.keyCode in LOCAL_KEYS && e.keyCode != KeyEvent.KEYCODE_BACK) return false
        noteKeyboardInput()
        return host.keyboard.key(e)
    }

    /** Android 10 以前同一时间只会有一个 Activity 处于 RESUMED。 */
    internal var topResumed = Build.VERSION.SDK_INT < Build.VERSION_CODES.Q
        set(value) {
            field = value
            shortcutCapture?.focus(value && hasWindowFocus())
        }

    /** 只在会话可操作且处于前台时安装。窗口失焦要同步停用，不能等到 Compose 下一帧。 */
    internal var shortcutCapture: ShortcutCapture? = null
        set(value) {
            field?.focus(false)
            field = value
            value?.focus(hasWindowFocus() && topResumed)
        }

    internal fun releaseHardwareKeys(device: Int? = null) {
        host.keyboard.releaseKeys(device)
        if (device == null) imeBypass.clear() else imeBypass.removeDevice(device)
    }

    private val imeBypass = ShortcutKeys()

    /** 无障碍服务和窗口共用同一份按键归属，避免在第二处拦走第一次给了输入法的按键的重复或抬起。 */
    internal fun beforeIme(event: KeyEvent, bypassAll: Boolean = false): Boolean = imeBypass.handle(
        event.deviceId, event.keyCode, event.action, event.repeatCount, event.metaState,
        system = shortcutCapture?.active == true,
        rightAltAsWin = host.keyboard.isRightAltAsWin(),
        bypassAll = bypassAll,
    ) {
        hardwareKey(event)
    }

    override fun onKeyPreIme(keyCode: Int, event: KeyEvent): Boolean =
        beforeIme(event, bypassAll = !keyboardWanted || keyCode == KeyEvent.KEYCODE_ESCAPE || keyCode == KeyEvent.KEYCODE_BACK) ||
            super.onKeyPreIme(keyCode, event)

    /** 外接键盘（连上之前、断线时）和软键盘发来的按键：原样发过去（返回、音量键留给本机） */
    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        if (interactive && passKey(event)) {
            noteKeyboardInput()
            return host.keyboard.key(event)
        }
        return super.onKeyDown(keyCode, event)
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean {
        if (interactive && passKey(event)) {
            noteKeyboardInput()
            return host.keyboard.key(event)
        }
        return super.onKeyUp(keyCode, event)
    }

    private fun passKey(e: KeyEvent): Boolean {
        if (e.keyCode in LOCAL_KEYS) return false
        return e.device?.isVirtual == false || keyboardWanted
    }

    companion object {
        const val MAX_ZOOM = 5f
        private const val TOUCHPAD_LOG_TAG = "AirhandTouchpad"
        private const val TYPING_CAPTURE_SUPPRESS_MS = 1500L
        private const val AUTO_CAPTURE_MOVE_MS = 300L
        private val LOCAL_KEYS = setOf(
            KeyEvent.KEYCODE_BACK, KeyEvent.KEYCODE_VOLUME_UP, KeyEvent.KEYCODE_VOLUME_DOWN, KeyEvent.KEYCODE_VOLUME_MUTE,
            KeyEvent.KEYCODE_POWER, KeyEvent.KEYCODE_HOME, KeyEvent.KEYCODE_APP_SWITCH,
        )
    }
}

/**
 * Android 14+ 把触控板双指滚动报成带 `CLASSIFICATION_TWO_FINGER_SWIPE` 的合成触摸：
 * x / y 是系统合成的手指位置，不是指针位置，整串都要吃掉。真正的 ACTION_SCROLL 仍按滚轮处理。
 */
@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
internal inline fun handleTouchpadScroll(action: Int, classification: Int, onMove: () -> Unit): Boolean {
    if (classification != MotionEvent.CLASSIFICATION_TWO_FINGER_SWIPE || action == MotionEvent.ACTION_SCROLL) return false
    if (action == MotionEvent.ACTION_MOVE || action == MotionEvent.ACTION_HOVER_MOVE) onMove()
    return true
}

/**
 * 外接鼠标的滚轮 → 发给对方的滚轮量（120 = 一格，向右 / 向上为正）。高精度滚轮、触控板一次只滚零点几格，
 * 不够 1 的余量留到下一次，换方向时丢掉（和 macOS 被控端一样）。
 *
 * [mode] 为 [WheelMode.ADAPTIVE] 时按拨动速率自动调节增益：慢滚单格 0.5× 精细定位，
 * 连续快速拨动平滑加速至 2.0×，更贴近 macOS 原生鼠标手感；[WheelMode.LINEAR] 保持固定等距步进。
 * 这里默认固定（换算本身）；会话里用的是设置里的（[RemoteView.setWheel]）。
 */
internal class MouseWheel {
    var reverse = false
    var percent = 100
    var mode = WheelMode.LINEAR
    private var restX = 0f
    private var restY = 0f
    private var lastTimeMs = 0L
    private var lastDirX = 0
    private var lastDirY = 0
    private var vel = 0f

    /** `h` / `v`：AXIS_HSCROLL / AXIS_VSCROLL（一格是 1，向右 / 向上为正）。两个方向都不够 1 时是 null */
    fun steps(h: Float, v: Float, nowMs: Long = 0L): Pair<Int, Int>? {
        val gain = adaptiveGain(h, v, nowMs)
        val k = 120f * (percent / 100f) * gain * (if (reverse) -1 else 1)
        restX = add(restX, h * k)
        restY = add(restY, v * k)
        val dx = restX.toInt()
        val dy = restY.toInt()
        if (dx == 0 && dy == 0) return null
        restX -= dx
        restY -= dy
        return dx to dy
    }

    private fun adaptiveGain(h: Float, v: Float, nowMs: Long): Float {
        if (mode != WheelMode.ADAPTIVE) return 1f
        val mag = max(abs(h), abs(v))
        val reversed = (h != 0f && lastDirX != 0 && h * lastDirX < 0f) ||
            (v != 0f && lastDirY != 0 && v * lastDirY < 0f)
        val dtMs = if (lastTimeMs > 0L && nowMs > lastTimeMs) nowMs - lastTimeMs else ADAPTIVE_RESET_MS + 1L
        if (reversed || dtMs > ADAPTIVE_RESET_MS) {
            vel = 0f
        } else if (mag > 0f) {
            val rate = (mag * 1000f / dtMs.coerceAtLeast(8L)).coerceAtMost(25f)
            vel = if (vel == 0f) rate else vel * 0.6f + rate * 0.4f
        }
        if (nowMs > 0L) lastTimeMs = nowMs
        if (h != 0f) lastDirX = if (h > 0f) 1 else -1
        if (v != 0f) lastDirY = if (v > 0f) 1 else -1
        return (0.5f + vel * 0.125f).coerceIn(0.5f, 2.0f)
    }

    private fun add(rest: Float, d: Float) = if (rest * d < 0f) d else rest + d

    companion object {
        /** 两次滚轮超过这个间隔视为重新慢滚，速度归零 */
        private const val ADAPTIVE_RESET_MS = 300L
    }
}

/**
 * 被系统改成单指滑动的外接鼠标滚轮 → 滚轮格数。
 *
 * 有的平板（华为 MatePad 的一些固件）不把外接鼠标的滚轮报成 ACTION_SCROLL，而是从鼠标指针那里合成一段单指滑动：
 * 来源是触屏，工具类型 UNKNOWN，没有按键，滚动轴都是 0；内容跟着“手指”走，一格滑 [NOTCH_DP] 左右（分两次移动）。
 * 当成触摸的话，对方的指针会跟着上下动，停下时还可能点一下。
 *
 * 按下的事件像这样（触屏来的、工具类型 UNKNOWN、只有一个点、没有按键：`swipeLike`），并且正好按在鼠标指针最后停的
 * 地方（[pointerAt]）才算；真的手指、触控笔是 FINGER / STYLUS，鼠标自己的按键是 MOUSE，都不会被认错。
 * 认出来以后到抬起为止的事件都归这里，不再交给手势。移动量攒够一格发一格（和真的滚轮一样一格一个，自适应加速才算得对），
 * 不够的留到下一次（一格滑得短一些的机器也能滚，只是慢一点），换方向时丢掉。
 */
internal class SwipeWheel(
    /** 一格滑多少像素 */
    private val notchPx: Float,
    /** 滚了 h / v 格（向右 / 向上为正，和 AXIS_HSCROLL / AXIS_VSCROLL 一样），t 是事件的时间 */
    private val emit: (h: Int, v: Int, t: Long) -> Unit,
) {
    private var pointerX = Float.NaN
    private var pointerY = Float.NaN

    /** 这一串（按下到抬起）是滚轮：事件都吃掉 */
    private var active = false

    /** 中途不像滚轮了（又按下一个点等）：照样吃掉，只是不再滚 */
    private var broken = false
    private var lastX = 0f
    private var lastY = 0f
    private var restX = 0f
    private var restY = 0f

    /** 鼠标指针停在 ([x], [y])：悬停、按着键移动、松开都算 */
    fun pointerAt(x: Float, y: Float) {
        pointerX = x
        pointerY = y
    }

    /** 一个触摸事件，[swipeLike] 见类的说明。返回 true：是滚轮，这个事件不用再处理了 */
    fun touch(action: Int, x: Float, y: Float, t: Long, swipeLike: Boolean): Boolean {
        if (action == MotionEvent.ACTION_DOWN) {
            active = swipeLike && abs(x - pointerX) <= POINTER_SLOP_PX && abs(y - pointerY) <= POINTER_SLOP_PX
            broken = false
            lastX = x
            lastY = y
            return active
        }
        if (!active) return false
        if (!swipeLike) broken = true
        if (!broken && (action == MotionEvent.ACTION_MOVE || action == MotionEvent.ACTION_UP)) {
            // 内容跟着手指走：手指往上滑是往下滚，往左滑是往右滚
            restX = add(restX, lastX - x)
            restY = add(restY, y - lastY)
            lastX = x
            lastY = y
            val h = notches(restX)
            val v = notches(restY)
            restX -= h * notchPx
            restY -= v * notchPx
            if (h != 0 || v != 0) emit(h, v, t)
        }
        if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) active = false
        return true
    }

    private fun add(rest: Float, d: Float) = if (rest * d < 0f) d else rest + d

    /** 攒够了几格（差一点点也算一格，免得换算的误差吞掉一格） */
    private fun notches(rest: Float) = ((rest + sign(rest) * notchPx * 0.01f) / notchPx).toInt()

    companion object {
        /** 一格滑多远：MatePad 上实测 144 像素（360 dpi，即 2.25 倍） */
        const val NOTCH_DP = 64f

        /** 合成的滑动从鼠标指针所在的位置开始，留 1 像素的余量 */
        private const val POINTER_SLOP_PX = 1f
    }
}

/**
 * 平滑滚轮插值器：把外接鼠标的离散滚轮量拆成 ~60fps 微步平滑发送（总增量严格守恒，首步立即发出零起手延迟）。
 * 仅在滚轮滚动时运行，静止后立刻停止定时器；换方向时丢弃反方向余量，避免回弹。
 */
internal class SmoothWheel(
    private val timers: Gestures.Timers,
    private val emit: (Int, Int) -> Unit,
) {
    private var remX = 0f
    private var remY = 0f
    private var token: Any? = null

    fun add(dx: Int, dy: Int) {
        remX = if (remX * dx < 0f) dx.toFloat() else remX + dx
        remY = if (remY * dy < 0f) dy.toFloat() else remY + dy
        if (token == null && (abs(remX) >= 1f || abs(remY) >= 1f)) {
            step()
        }
    }

    fun cancel() {
        timers.cancel(token)
        token = null
        remX = 0f
        remY = 0f
    }

    private fun step() {
        val sx = take(remX)
        val sy = take(remY)
        remX -= sx
        remY -= sy
        if (sx != 0 || sy != 0) emit(sx, sy)
        if (abs(remX) >= 1f || abs(remY) >= 1f) {
            token = timers.after(FRAME_MS) {
                token = null
                step()
            }
        } else {
            remX = 0f
            remY = 0f
            token = null
        }
    }

    private fun take(rem: Float): Int {
        val a = abs(rem)
        if (a < 1f) return 0
        val mag = if (a <= SNAP) a.toInt() else ceil(a * FACTOR).toInt().coerceAtMost(a.toInt())
        return if (rem > 0f) mag else -mag
    }

    companion object {
        private const val FRAME_MS = 16L
        private const val FACTOR = 0.35f
        private const val SNAP = 4f
    }
}
