package app.airhand.android.ui.session

import android.view.MotionEvent
import app.airhand.android.controller.Input
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class TouchpadInputTest {
    private val moves = ArrayList<Pair<Float, Float>>()
    private val buttons = ArrayList<Pair<String, Boolean>>()
    private val wheels = ArrayList<Pair<Float, Float>>()
    private var buttonChangeCallbacks = 0

    private val sm = TouchpadStateMachine(
        touchSlop = 16f,
        notchPx = 100f,
        out = object : TouchpadStateMachine.Out {
            override fun move(x: Float, y: Float) {
                moves += x to y
            }

            override fun buttons(events: List<Pair<String, Boolean>>) {
                buttons += events
            }

            override fun wheel(h: Float, v: Float, eventTimeMs: Long) {
                wheels += h to v
            }

            override fun onButtonsChanged(newMask: Int) {
                buttonChangeCallbacks++
            }
        },
    )

    private fun touch(
        action: Int,
        x: Float = 100f,
        y: Float = 100f,
        pointerCount: Int = 1,
        cx: Float = x,
        cy: Float = y,
        buttonState: Int = 0,
        isTwoFingerSwipe: Boolean = false,
        gestureScrollX: Float = 0f,
        gestureScrollY: Float = 0f,
        time: Long = 100L,
        isSourcePointer: Boolean = true,
    ) {
        sm.onTouch(
            actionMasked = action,
            x = x,
            y = y,
            pointerCount = pointerCount,
            cx = cx,
            cy = cy,
            buttonState = buttonState,
            isTwoFingerSwipe = isTwoFingerSwipe,
            gestureScrollX = gestureScrollX,
            gestureScrollY = gestureScrollY,
            eventTimeMs = time,
            isSourcePointer = isSourcePointer,
        )
    }

    @Test
    fun physicalPressAndDragMovesAndClicksWithoutDuplicateTap() {
        touch(MotionEvent.ACTION_DOWN, 100f, 100f, buttonState = MotionEvent.BUTTON_PRIMARY, time = 0L)
        touch(MotionEvent.ACTION_MOVE, 200f, 150f, buttonState = MotionEvent.BUTTON_PRIMARY, time = 20L)
        touch(MotionEvent.ACTION_UP, 200f, 150f, buttonState = 0, time = 40L)

        assertEquals(listOf(100f to 100f, 200f to 150f), moves)
        assertEquals(listOf(Input.LEFT to true, Input.LEFT to false), buttons)
        assertTrue(wheels.isEmpty())
    }

    @Test
    fun actionButtonPressWithDownUpDoesNotDoubleClick() {
        touch(MotionEvent.ACTION_DOWN, 100f, 100f, buttonState = 0, time = 0L)
        sm.onButtonPress(MotionEvent.BUTTON_PRIMARY, 0)
        touch(MotionEvent.ACTION_UP, 100f, 100f, buttonState = 0, time = 40L)
        sm.onButtonRelease(MotionEvent.BUTTON_PRIMARY, 0)

        assertEquals(listOf(Input.LEFT to true, Input.LEFT to false), buttons)
    }

    @Test
    fun standaloneActionButtonPressReleaseTriggersRightClick() {
        sm.onButtonPress(MotionEvent.BUTTON_SECONDARY, 0)
        sm.onButtonRelease(MotionEvent.BUTTON_SECONDARY, 0)

        assertEquals(listOf(Input.RIGHT to true, Input.RIGHT to false), buttons)
    }

    @Test
    fun buttonlessSingleFingerTapSynthesizesLeftClick() {
        touch(MotionEvent.ACTION_DOWN, 100f, 100f, pointerCount = 1, buttonState = 0, time = 0L)
        touch(MotionEvent.ACTION_MOVE, 104f, 104f, pointerCount = 1, buttonState = 0, time = 50L)
        touch(MotionEvent.ACTION_UP, 104f, 104f, pointerCount = 1, buttonState = 0, time = 90L)

        assertEquals(listOf(Input.LEFT to true, Input.LEFT to false), buttons)
        assertTrue(wheels.isEmpty())
    }

    @Test
    fun buttonlessTwoFingerTapSynthesizesRightClick() {
        touch(MotionEvent.ACTION_DOWN, 100f, 100f, pointerCount = 1, buttonState = 0, time = 0L)
        touch(MotionEvent.ACTION_POINTER_DOWN, 100f, 100f, pointerCount = 2, cx = 120f, cy = 100f, buttonState = 0, time = 20L)
        touch(MotionEvent.ACTION_POINTER_UP, 100f, 100f, pointerCount = 2, cx = 120f, cy = 100f, buttonState = 0, time = 80L)
        touch(MotionEvent.ACTION_UP, 100f, 100f, pointerCount = 1, buttonState = 0, time = 100L)

        assertEquals(listOf(Input.RIGHT to true, Input.RIGHT to false), buttons)
        assertTrue(wheels.isEmpty())
    }

    @Test
    fun slowTapDoesNotSynthesizeClick() {
        touch(MotionEvent.ACTION_DOWN, 100f, 100f, buttonState = 0, time = 0L)
        touch(MotionEvent.ACTION_UP, 100f, 100f, buttonState = 0, time = TouchpadStateMachine.TAP_TIMEOUT_MS + 50L)

        assertTrue(buttons.isEmpty())
    }

    @Test
    fun android14TwoFingerSwipeEmitsWheelWithoutMovingOrClicking() {
        touch(MotionEvent.ACTION_DOWN, 100f, 100f, buttonState = 0, time = 0L, isSourcePointer = false)
        touch(
            MotionEvent.ACTION_MOVE,
            100f,
            100f,
            buttonState = 0,
            isTwoFingerSwipe = true,
            gestureScrollX = 50f,
            gestureScrollY = 100f,
            time = 20L,
            isSourcePointer = false,
        )
        touch(MotionEvent.ACTION_UP, 100f, 100f, buttonState = 0, time = 60L, isSourcePointer = false)

        assertTrue(moves.isEmpty())
        assertTrue(buttons.isEmpty())
        assertEquals(listOf(0.5f to -1.0f), wheels)
    }

    @Test
    fun rawTwoFingerTouchpadScrollEmitsHorizontalAndVerticalWheel() {
        touch(MotionEvent.ACTION_DOWN, 100f, 100f, pointerCount = 1, cx = 100f, cy = 100f, buttonState = 0, time = 0L, isSourcePointer = false)
        touch(MotionEvent.ACTION_POINTER_DOWN, 100f, 100f, pointerCount = 2, cx = 120f, cy = 120f, buttonState = 0, time = 10L, isSourcePointer = false)
        // Below touchSlop (16px): should not emit yet
        touch(MotionEvent.ACTION_MOVE, 100f, 100f, pointerCount = 2, cx = 125f, cy = 125f, buttonState = 0, time = 20L, isSourcePointer = false)
        assertTrue(wheels.isEmpty())
        // Crosses touchSlop
        touch(MotionEvent.ACTION_MOVE, 100f, 100f, pointerCount = 2, cx = 120f, cy = 150f, buttonState = 0, time = 30L, isSourcePointer = false)
        // Subsequent move: left by 50px (-50 -> +0.5 h) and up by 100px (-100 -> -1.0 v)
        touch(MotionEvent.ACTION_MOVE, 100f, 100f, pointerCount = 2, cx = 70f, cy = 50f, buttonState = 0, time = 40L, isSourcePointer = false)
        touch(MotionEvent.ACTION_POINTER_UP, 100f, 100f, pointerCount = 2, cx = 70f, cy = 50f, buttonState = 0, time = 50L, isSourcePointer = false)
        touch(MotionEvent.ACTION_UP, 100f, 100f, pointerCount = 1, buttonState = 0, time = 60L, isSourcePointer = false)

        assertTrue(moves.isEmpty())
        assertTrue(buttons.isEmpty())
        assertEquals(listOf(0.5f to -1.0f), wheels)
    }

    @Test
    fun oemButtonlessSinglePointerSwipeEmitsWheelWithoutClick() {
        touch(MotionEvent.ACTION_DOWN, 100f, 100f, pointerCount = 1, buttonState = 0, time = 0L)
        touch(MotionEvent.ACTION_MOVE, 100f, 50f, pointerCount = 1, buttonState = 0, time = 30L)
        touch(MotionEvent.ACTION_MOVE, 60f, 50f, pointerCount = 1, buttonState = 0, time = 50L)
        touch(MotionEvent.ACTION_UP, 60f, 50f, pointerCount = 1, buttonState = 0, time = 70L)

        assertTrue(buttons.isEmpty())
        assertEquals(listOf(-0.0f to -0.5f, 0.4f to 0.0f).map { (a, b) -> (if (a == 0f) 0f else a) to (if (b == 0f) 0f else b) }, wheels.map { (a, b) -> (if (a == 0f) 0f else a) to (if (b == 0f) 0f else b) })
    }

    @Test
    fun releaseButtonsClearsHeldButtonsOnFocusLoss() {
        touch(MotionEvent.ACTION_DOWN, 100f, 100f, buttonState = MotionEvent.BUTTON_PRIMARY, time = 0L)
        assertEquals(MotionEvent.BUTTON_PRIMARY, sm.mouseButtons)

        sm.releaseButtons()
        sm.reset()

        assertEquals(0, sm.mouseButtons)
        assertEquals(listOf(Input.LEFT to true, Input.LEFT to false), buttons)
        assertEquals(2, buttonChangeCallbacks)
    }
}
