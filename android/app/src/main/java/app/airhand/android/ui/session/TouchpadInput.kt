package app.airhand.android.ui.session

import android.view.MotionEvent
import app.airhand.android.controller.Input
import kotlin.math.hypot
import kotlin.math.max

/**
 * 外接鼠标 / 键盘触控板统一状态机：
 *
 * - **分支 A（`buttonState != 0`）**：物理按下微动开关（或系统 tap-and-drag），100% 走指针移动 + 按键同步，
 *   保证“按下触控板拖动窗口 / 划选文本”零回归；
 * - **分支 B（`buttonState == 0`）**：无物理按键态：
 *   1. Android 14+ `CLASSIFICATION_TWO_FINGER_SWIPE` -> 读取手势滚动轴；
 *   2. 原始双指触控板位移（`pointerCount == 2`）-> 计算双指中心点位移转滚动；
 *   3. 厂商合成的无按键单指滑动（`pointerCount == 1`）-> 超出 touchSlop 转滚动；
 *   4. 短时轻触（`< TAP_TIMEOUT_MS` 且未触发过 `ACTION_BUTTON_PRESS` / 滚动）-> 单指补发左键、双指补发右键。
 */
internal class TouchpadStateMachine(
    private val touchSlop: Float,
    private val notchPx: Float,
    private val out: Out,
) {
    interface Out {
        fun move(x: Float, y: Float)
        fun buttons(events: List<Pair<String, Boolean>>)
        fun wheel(h: Float, v: Float, eventTimeMs: Long)
        fun onButtonsChanged(newMask: Int)
    }

    var mouseButtons: Int = 0
        private set

    private var active = false
    private var downTimeMs = 0L
    private var downX = 0f
    private var downY = 0f
    private var lastX = 0f
    private var lastY = 0f
    private var maxPointers = 0
    private var movedBeyondSlop = false
    private var scrolled = false
    private var buttonTriggeredInGesture = false

    private var twoFingerTracking = false
    private var scrollAnchorX = 0f
    private var scrollAnchorY = 0f
    private var lastScrollX = 0f
    private var lastScrollY = 0f

    fun syncButtons(targetMask: Int) {
        val changed = targetMask xor mouseButtons
        if (changed == 0) return
        val events = ArrayList<Pair<String, Boolean>>(BUTTON_MAP.size)
        for ((bit, name) in BUTTON_MAP) {
            if (changed and bit != 0) events += name to ((targetMask and bit) != 0)
        }
        mouseButtons = targetMask
        if (events.isNotEmpty()) out.buttons(events)
        out.onButtonsChanged(targetMask)
    }

    fun onButtonPress(actionButton: Int, buttonState: Int) {
        buttonTriggeredInGesture = true
        val target = mouseButtons or buttonState or actionButton
        syncButtons(target)
    }

    fun onButtonRelease(actionButton: Int, buttonState: Int) {
        val target = if (actionButton != 0) {
            mouseButtons and actionButton.inv()
        } else {
            buttonState
        }
        syncButtons(target)
    }

    fun onTouch(
        actionMasked: Int,
        x: Float,
        y: Float,
        pointerCount: Int,
        cx: Float,
        cy: Float,
        buttonState: Int,
        isTwoFingerSwipe: Boolean,
        gestureScrollX: Float,
        gestureScrollY: Float,
        eventTimeMs: Long,
        isSourcePointer: Boolean,
    ) {
        val upOrCancel = actionMasked == MotionEvent.ACTION_UP || actionMasked == MotionEvent.ACTION_CANCEL

        // 分支 A：存在物理按键（或系统 tap-and-drag 置入的 buttonState）
        if (buttonState != 0) {
            scrolled = false
            twoFingerTracking = false
            buttonTriggeredInGesture = true
            if (upOrCancel) active = false
            if (isSourcePointer) out.move(x, y)
            syncButtons(if (upOrCancel) 0 else buttonState)
            if (upOrCancel) resetGesture()
            return
        }

        // 分支 B：buttonState == 0（无物理按键态）
        when (actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                active = true
                downTimeMs = eventTimeMs
                downX = x
                downY = y
                lastX = x
                lastY = y
                maxPointers = pointerCount.coerceAtLeast(1)
                movedBeyondSlop = false
                scrolled = false
                twoFingerTracking = false
                buttonTriggeredInGesture = mouseButtons != 0
                if (isSourcePointer) out.move(x, y)
            }

            MotionEvent.ACTION_POINTER_DOWN -> {
                if (!active) return
                maxPointers = max(maxPointers, pointerCount)
                if (pointerCount == 2) {
                    twoFingerTracking = true
                    scrollAnchorX = cx
                    scrollAnchorY = cy
                    lastScrollX = cx
                    lastScrollY = cy
                }
            }

            MotionEvent.ACTION_MOVE -> {
                if (!active) return
                maxPointers = max(maxPointers, pointerCount)
                val safeNotch = notchPx.coerceAtLeast(1f)

                // 形态 ①：Android 14+ 标准双指触控板手势
                if (isTwoFingerSwipe) {
                    scrolled = true
                    movedBeyondSlop = true
                    if (gestureScrollX != 0f || gestureScrollY != 0f) {
                        out.wheel(gestureScrollX / safeNotch, -gestureScrollY / safeNotch, eventTimeMs)
                    }
                    return
                }

                // 形态 ②：原始双指触控板位移（pointerCount == 2）
                if (pointerCount == 2) {
                    if (!twoFingerTracking) {
                        twoFingerTracking = true
                        scrollAnchorX = cx
                        scrollAnchorY = cy
                        lastScrollX = cx
                        lastScrollY = cy
                    }
                    if (!scrolled && hypot(cx - scrollAnchorX, cy - scrollAnchorY) > touchSlop) {
                        scrolled = true
                        movedBeyondSlop = true
                        lastScrollX = cx
                        lastScrollY = cy
                    }
                    if (scrolled) {
                        val dx = cx - lastScrollX
                        val dy = cy - lastScrollY
                        lastScrollX = cx
                        lastScrollY = cy
                        if (dx != 0f || dy != 0f) {
                            out.wheel(-dx / safeNotch, dy / safeNotch, eventTimeMs)
                        }
                    }
                    return
                }

                // 若本轮已通过 ACTION_BUTTON_PRESS 触发过按住拖动，后续 MOVE 继续移动指针
                if (buttonTriggeredInGesture) {
                    if (isSourcePointer) out.move(x, y)
                    return
                }

                // 形态 ③：厂商合成无按键单指滑动
                if (pointerCount == 1) {
                    if (!scrolled && hypot(x - downX, y - downY) > touchSlop) {
                        scrolled = true
                        movedBeyondSlop = true
                        val dx = x - downX
                        val dy = y - downY
                        lastX = x
                        lastY = y
                        if (dx != 0f || dy != 0f) {
                            out.wheel(-dx / safeNotch, dy / safeNotch, eventTimeMs)
                        }
                    } else if (scrolled) {
                        val dx = x - lastX
                        val dy = y - lastY
                        lastX = x
                        lastY = y
                        if (dx != 0f || dy != 0f) {
                            out.wheel(-dx / safeNotch, dy / safeNotch, eventTimeMs)
                        }
                    }
                }
            }

            MotionEvent.ACTION_POINTER_UP -> {
                if (pointerCount - 1 < 2) twoFingerTracking = false
            }

            MotionEvent.ACTION_UP -> {
                if (mouseButtons != 0) {
                    syncButtons(0)
                } else if (
                    active &&
                    !buttonTriggeredInGesture &&
                    !scrolled &&
                    !movedBeyondSlop &&
                    (eventTimeMs - downTimeMs) <= TAP_TIMEOUT_MS
                ) {
                    val btn = if (maxPointers >= 2) Input.RIGHT else Input.LEFT
                    out.buttons(listOf(btn to true, btn to false))
                }
                resetGesture()
            }

            MotionEvent.ACTION_CANCEL -> {
                if (mouseButtons != 0) syncButtons(0)
                resetGesture()
            }
        }
    }

    fun releaseButtons() {
        syncButtons(0)
    }

    fun reset() {
        resetGesture()
    }

    private fun resetGesture() {
        active = false
        downTimeMs = 0L
        downX = 0f
        downY = 0f
        lastX = 0f
        lastY = 0f
        maxPointers = 0
        movedBeyondSlop = false
        scrolled = false
        buttonTriggeredInGesture = false
        twoFingerTracking = false
        scrollAnchorX = 0f
        scrollAnchorY = 0f
        lastScrollX = 0f
        lastScrollY = 0f
    }

    companion object {
        const val TAP_TIMEOUT_MS = 250L

        private val BUTTON_MAP = listOf(
            MotionEvent.BUTTON_PRIMARY to Input.LEFT,
            MotionEvent.BUTTON_SECONDARY to Input.RIGHT,
            MotionEvent.BUTTON_TERTIARY to Input.MIDDLE,
            MotionEvent.BUTTON_BACK to Input.BACK,
            MotionEvent.BUTTON_FORWARD to Input.FORWARD,
        )
    }
}
