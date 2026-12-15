package app.airhand.android.ui.session

import android.view.KeyEvent
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test

/** 软键盘的文字、粘滞修饰键、外接键盘的按键变成什么输入事件 */
class KeyboardControllerTest {
    private val sent = ArrayList<String>()
    private var swap = false
    private var keyLocks = false
    private var rightAltAsWin = false
    private val kb = KeyboardController({ swap }, { keyLocks }, { rightAltAsWin }) { events -> events.forEach { sent += describe(it) } }

    private fun describe(e: Any): String {
        if (e !is JSONObject) return e.toString()
        return when (e.optString("type")) {
            "key" -> "${e.getString("code")}${if (e.getBoolean("down")) "↓" else "↑"}"
            "text" -> "text:${e.getString("text")}"
            "keyLocks" -> buildString {
                append("locks(")
                val parts = ArrayList<String>()
                if (e.has("caps")) parts += "caps=${e.getBoolean("caps")}"
                if (e.has("num")) parts += "num=${e.getBoolean("num")}"
                append(parts.joinToString(","))
                append(")")
            }
            else -> e.toString()
        }
    }

    @Test
    fun plainTextIsSentAsText() {
        kb.text("你好 world")
        assertEquals(listOf("text:你好 world"), sent)
    }

    @Test
    fun newlinesBecomeEnter() {
        kb.text("ls\n")
        assertEquals(listOf("text:ls", "Enter↓", "Enter↑"), sent)
    }

    @Test
    fun stickyCtrlAppliesToTheNextCharacterOnly() {
        kb.toggle(KeyboardController.Mod.CTRL)
        kb.text("c")
        kb.text("c")
        assertEquals(listOf("ControlLeft↓", "KeyC↓", "KeyC↑", "ControlLeft↑", "text:c"), sent)
        assertEquals(KeyboardController.Sticky.OFF, kb.state(KeyboardController.Mod.CTRL))
    }

    @Test
    fun lockedModifierStays() {
        kb.toggle(KeyboardController.Mod.ALT)
        kb.toggle(KeyboardController.Mod.ALT)
        assertEquals(KeyboardController.Sticky.LOCK, kb.state(KeyboardController.Mod.ALT))
        kb.press("Tab")
        kb.press("Tab")
        assertEquals(listOf("AltLeft↓", "Tab↓", "Tab↑", "AltLeft↑", "AltLeft↓", "Tab↓", "Tab↑", "AltLeft↑"), sent)
        kb.toggle(KeyboardController.Mod.ALT)
        assertEquals(KeyboardController.Sticky.OFF, kb.state(KeyboardController.Mod.ALT))
    }

    @Test
    fun shiftedSymbolsUseShift() {
        kb.toggle(KeyboardController.Mod.CTRL)
        kb.text("?")
        assertEquals(listOf("ControlLeft↓", "ShiftLeft↓", "Slash↓", "Slash↑", "ShiftLeft↑", "ControlLeft↑"), sent)
    }

    // ───────────── 外接键盘 ─────────────

    @Test
    fun physicalKeysAreSentAsPressed() {
        kb.keyDown("ShiftLeft", KeyEvent.META_SHIFT_ON)
        kb.keyDown("KeyA", KeyEvent.META_SHIFT_ON)
        kb.keyDown("KeyA", KeyEvent.META_SHIFT_ON)
        kb.keyUp("KeyA")
        kb.keyUp("ShiftLeft")
        assertEquals(listOf("ShiftLeft↓", "KeyA↓", "KeyA↓", "KeyA↑", "ShiftLeft↑"), sent)
    }

    /** Ctrl 的按下被输入法或者系统拿走了，只能从 C 的 metaState 看出来：和 C 一起按一下，C 的抬起不再发 */
    @Test
    fun modifierMissedByTheAppIsAddedFromMetaState() {
        kb.keyDown("KeyC", KeyEvent.META_CTRL_ON)
        kb.keyUp("KeyC")
        assertEquals(listOf("ControlLeft↓", "KeyC↓", "KeyC↑", "ControlLeft↑"), sent)
    }

    @Test
    fun rightModifierCountsAsHeld() {
        kb.keyDown("ControlRight", KeyEvent.META_CTRL_ON)
        kb.keyDown("KeyC", KeyEvent.META_CTRL_ON)
        assertEquals(listOf("ControlRight↓", "KeyC↓"), sent)
    }

    @Test
    fun swapTurnsCtrlIntoCommandAndBack() {
        swap = true
        kb.keyDown("ControlLeft", KeyEvent.META_CTRL_ON)
        kb.keyDown("KeyC", KeyEvent.META_CTRL_ON)
        kb.keyUp("KeyC")
        kb.keyUp("ControlLeft")
        kb.keyDown("MetaRight", KeyEvent.META_META_ON)
        kb.keyUp("MetaRight")
        assertEquals(listOf("MetaLeft↓", "KeyC↓", "KeyC↑", "MetaLeft↑", "ControlRight↓", "ControlRight↑"), sent)
    }

    @Test
    fun swapAppliesToModifierMissedByTheApp() {
        swap = true
        kb.keyDown("KeyC", KeyEvent.META_CTRL_ON)
        kb.keyUp("KeyC")
        assertEquals(listOf("MetaLeft↓", "KeyC↓", "KeyC↑", "MetaLeft↑"), sent)
    }

    /** 按着时改了开关：松开的还是按下时发的那个，对方那边不会卡着 ⌘ */
    @Test
    fun releaseMatchesWhatWasPressed() {
        swap = true
        kb.keyDown("ControlLeft", KeyEvent.META_CTRL_ON)
        swap = false
        kb.keyUp("ControlLeft")
        assertEquals(listOf("MetaLeft↓", "MetaLeft↑"), sent)
    }

    /** 快捷键栏上的修饰键写的是什么就发什么，不跟着互换 */
    @Test
    fun stickyKeysAreNotSwapped() {
        swap = true
        kb.toggle(KeyboardController.Mod.META)
        kb.keyDown("KeyC")
        kb.keyUp("KeyC")
        kb.toggle(KeyboardController.Mod.CTRL)
        kb.text("c")
        assertEquals(
            listOf("MetaLeft↓", "KeyC↓", "KeyC↑", "MetaLeft↑", "ControlLeft↓", "KeyC↓", "KeyC↑", "ControlLeft↑"),
            sent,
        )
    }

    @Test
    fun stickyModifierAlreadyHeldIsNotPressedTwice() {
        kb.keyDown("ControlLeft", KeyEvent.META_CTRL_ON)
        kb.toggle(KeyboardController.Mod.CTRL)
        kb.keyDown("KeyC", KeyEvent.META_CTRL_ON)
        kb.keyUp("KeyC")
        assertEquals(listOf("ControlLeft↓", "KeyC↓", "KeyC↑"), sent)
        assertEquals(KeyboardController.Sticky.OFF, kb.state(KeyboardController.Mod.CTRL))
    }

    /** 窗口失去焦点：按着的都松开（后按的先松），之后才到的抬起不再发 */
    @Test
    fun releaseKeysLetsGoOfEverything() {
        swap = true
        kb.keyDown("ControlLeft", KeyEvent.META_CTRL_ON)
        kb.keyDown("KeyW", KeyEvent.META_CTRL_ON)
        kb.releaseKeys()
        kb.keyUp("KeyW")
        kb.keyUp("ControlLeft")
        assertEquals(listOf("MetaLeft↓", "KeyW↓", "KeyW↑", "MetaLeft↑"), sent)
    }

    @Test
    fun hardwareCapsAndNumLockSyncAndResetOnRelease() {
        keyLocks = true
        // 普通字母键会先惰性对齐 CapsLock；紧凑键盘不会因 META_NUM_LOCK_ON == 0 而关掉被控端 NumLock
        kb.keyDown("KeyA", KeyEvent.META_CAPS_LOCK_ON, hardware = true)
        kb.keyUp("KeyA", KeyEvent.META_CAPS_LOCK_ON, hardware = true)
        assertEquals(listOf("locks(caps=true)", "KeyA↓", "KeyA↑"), sent)
        sent.clear()

        // 按下 CapsLock：若系统在抬起时才更新 metaState，抬起仍会同步最新状态
        kb.keyDown("CapsLock", KeyEvent.META_CAPS_LOCK_ON, hardware = true)
        kb.keyUp("CapsLock", 0, hardware = true)
        assertEquals(listOf("locks(caps=false)"), sent)
        sent.clear()

        // 小键盘按键或 NumLock 键会同步 NumLock 状态
        kb.keyDown("Numpad1", 0, hardware = true)
        kb.keyUp("Numpad1", 0, hardware = true)
        kb.keyDown("NumLock", KeyEvent.META_NUM_LOCK_ON, hardware = true)
        kb.keyUp("NumLock", KeyEvent.META_NUM_LOCK_ON, hardware = true)
        assertEquals(listOf("locks(num=false)", "Numpad1↓", "Numpad1↑", "locks(num=true)", "locks(num=true)"), sent)
        sent.clear()

        // 失焦 releaseKeys 重置缓存，回来按下一个键时重新对齐
        kb.releaseKeys()
        kb.keyDown("KeyB", 0, hardware = true)
        kb.keyUp("KeyB", 0, hardware = true)
        assertEquals(listOf("locks(caps=false)", "KeyB↓", "KeyB↑"), sent)
    }

    @Test
    fun virtualKeyboardAndLegacyHostDoNotEmitKeyLocks() {
        keyLocks = true
        kb.keyDown("KeyA", 0, hardware = false)
        kb.keyUp("KeyA", 0, hardware = false)
        assertEquals(listOf("KeyA↓", "KeyA↑"), sent)
        sent.clear()

        keyLocks = false
        kb.keyDown("CapsLock", KeyEvent.META_CAPS_LOCK_ON, hardware = true)
        kb.keyUp("CapsLock", KeyEvent.META_CAPS_LOCK_ON, hardware = true)
        assertEquals(listOf("CapsLock↓", "CapsLock↑"), sent)
    }

    @Test
    fun rightAltAsWinMapsAltRightToMetaLeftWhenEnabled() {
        // 默认关闭：右 Alt 保持原样
        kb.keyDown("AltRight", KeyEvent.META_ALT_ON or KeyEvent.META_ALT_RIGHT_ON, hardware = true)
        kb.keyUp("AltRight", 0, hardware = true)
        assertEquals(listOf("AltRight↓", "AltRight↑"), sent)
        sent.clear()

        // 开启后：单按右 Alt、右 Alt 组合键均发 MetaLeft，左 Alt 不受影响
        rightAltAsWin = true
        kb.keyDown("AltRight", KeyEvent.META_ALT_ON or KeyEvent.META_ALT_RIGHT_ON, hardware = true)
        kb.keyUp("AltRight", 0, hardware = true)
        assertEquals(listOf("MetaLeft↓", "MetaLeft↑"), sent)
        sent.clear()

        kb.keyDown("AltRight", KeyEvent.META_ALT_ON or KeyEvent.META_ALT_RIGHT_ON, hardware = true)
        kb.keyDown("KeyE", KeyEvent.META_ALT_ON or KeyEvent.META_ALT_RIGHT_ON, hardware = true)
        kb.keyUp("KeyE", KeyEvent.META_ALT_ON or KeyEvent.META_ALT_RIGHT_ON, hardware = true)
        kb.keyUp("AltRight", 0, hardware = true)
        assertEquals(listOf("MetaLeft↓", "KeyE↓", "KeyE↑", "MetaLeft↑"), sent)
        sent.clear()

        kb.keyDown("AltLeft", KeyEvent.META_ALT_ON or KeyEvent.META_ALT_LEFT_ON, hardware = true)
        kb.keyUp("AltLeft", 0, hardware = true)
        assertEquals(listOf("AltLeft↓", "AltLeft↑"), sent)
        sent.clear()

        // 按下右 Alt 被系统吃掉时，从 metaState 补全 MetaLeft
        kb.keyDown("KeyE", KeyEvent.META_ALT_ON or KeyEvent.META_ALT_RIGHT_ON, hardware = true)
        kb.keyUp("KeyE", 0, hardware = true)
        assertEquals(listOf("MetaLeft↓", "KeyE↓", "KeyE↑", "MetaLeft↑"), sent)
        sent.clear()

        // 按住期间关闭开关，抬起仍与按下配对松开 MetaLeft
        kb.keyDown("AltRight", KeyEvent.META_ALT_ON or KeyEvent.META_ALT_RIGHT_ON, hardware = true)
        rightAltAsWin = false
        kb.keyUp("AltRight", 0, hardware = true)
        assertEquals(listOf("MetaLeft↓", "MetaLeft↑"), sent)
    }
}
