package app.airhand.android.data

import app.airhand.android.core.Codec
import app.airhand.android.core.Preset
import app.airhand.android.core.PrivacyMode
import app.airhand.android.core.PrivacyPresets
import app.airhand.android.core.Quality
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SettingsTest {
    @Test fun languageFollowsSystemUnlessExplicitlyChosen() {
        assertEquals(AppLanguage.SYSTEM, Settings.parse(JSONObject()).language)
        assertEquals(AppLanguage.SYSTEM, Settings.parse(JSONObject().put("language", "unknown")).language)
        assertEquals(AppLanguage.ENGLISH, AppLanguage.of("en-US"))
        assertEquals(AppLanguage.CHINESE, AppLanguage.of("zh"))
        assertEquals(AppLanguage.CHINESE, AppLanguage.of("zh-CN"))
        for (language in AppLanguage.entries) {
            val saved = Settings(language = language).toJson()
            assertEquals(language, Settings.parse(saved).language)
            assertEquals(language != AppLanguage.SYSTEM, saved.has("language"))
        }
    }

    @Test fun customQualityPreservesPreferencesAndMigratesOldPresets() {
        val old = Settings.parse(JSONObject().put("preset", "native").put("codec", "AV1"))
        assertEquals(Preset.NATIVE.quality(Codec.AV1), old.quality())
        val custom = old.withQuality(Quality(47, 10751, 938, false, Codec.H264))
        assertEquals(old.codec, custom.codec)
        assertEquals(custom, Settings.parse(custom.toJson()))
        assertEquals(null, Preset.match(old.quality().copy(adaptive = false)))
        val bad = JSONObject().put("fps", 121).put("maxShort", -10).put("bitrateKbps", 100001)
        assertEquals(Settings().quality(), Settings.parse(bad).quality())
    }

    @Test fun unsupportedCodecPreferenceFallsBackToAuto() {
        val settings = Settings.parse(JSONObject().put("codec", "av1High"))
        assertEquals("", settings.codec)
        assertEquals(Settings().quality(), settings.quality())
        assertEquals("riv", Settings.parse(JSONObject().put("codec", "riv")).codec)
    }
    @Test fun bitrateRoundTripsAtKbpsPrecision() {
        for (kbps in listOf(100, 501, 1001, 37250, 99999, 100000)) {
            assertEquals(kbps, Quality.parseMbps(Quality.mbps(kbps)))
        }
        assertEquals(1500, Quality.parseMbps("1,5"))
        for (bad in listOf("", "-1", "0.099", "1.0012", "1e9", "100.001", "NaN")) {
            assertEquals(null, Quality.parseMbps(bad))
        }
    }

    @Test
    fun viewOnlyIsOptInAndRemembered() {
        assertFalse(Settings.parse(JSONObject()).preferViewOnly)
        val viewer = Settings(preferViewOnly = true)
        assertEquals(viewer, Settings.parse(viewer.toJson()))
        assertFalse(viewer.hostViewOnly)
        val host = Settings(hostViewOnly = true)
        assertEquals(host, Settings.parse(host.toJson()))
        assertFalse(host.preferViewOnly)
    }

    @Test
    fun tvDefaultsToAutoCropAndKeepsSavedModes() {
        assertEquals(ScaleMode.AUTO, Settings().tvScale)
        assertEquals(ScaleMode.AUTO, Settings.parse(JSONObject()).tvScale)
        assertEquals(ScaleMode.AUTO, Settings.parse(JSONObject().put("tvScale", "unknown")).tvScale)
        assertEquals(ScaleMode.FIT, Settings.parse(JSONObject().put("tvScale", "fit")).tvScale)
        for (mode in ScaleMode.entries) {
            assertEquals(mode, Settings.parse(Settings(tvScale = mode).toJson()).tvScale)
        }
    }

    /** 拖动窗口时显示本地光标：默认关闭（保存的设置里没有这一项也是关闭），打开之后记得住 */
    @Test
    fun localCursorIsOffByDefaultAndRemembered() {
        assertFalse(Settings().localCursor)
        assertFalse(Settings.parse(JSONObject().put("navKeys", false)).localCursor)
        val on = Settings(localCursor = true)
        assertTrue(Settings.parse(on.toJson()).localCursor)
        assertEquals(on, Settings.parse(on.toJson()))
    }

    /** 外接鼠标滚轮与双指滑动偏好：默认值、范围校验与持久化 */
    @Test
    fun wheelPreferences() {
        val old = Settings.parse(JSONObject())
        assertFalse(old.reverseWheel)
        assertEquals(100, old.wheelSpeed)
        assertEquals(WheelMode.ADAPTIVE, old.wheelMode)
        assertFalse(old.smoothWheel)
        assertEquals(100, old.touchScrollSpeed)
        assertFalse(old.touchScrollFling)
        val custom = Settings(
            reverseWheel = true,
            wheelSpeed = 5,
            wheelMode = WheelMode.LINEAR,
            smoothWheel = true,
            touchScrollSpeed = 10,
            touchScrollFling = true,
        )
        assertEquals(custom, Settings.parse(custom.toJson()))
        assertEquals(100, Settings.parse(JSONObject().put("wheelSpeed", 0)).wheelSpeed)
        assertEquals(100, Settings.parse(JSONObject().put("touchScrollSpeed", 1)).touchScrollSpeed)
        // 双指滚动能设到按 dp 换算之前的速度（密度 3 的手机是 600%）
        assertEquals(600, Settings.parse(JSONObject().put("touchScrollSpeed", 600)).touchScrollSpeed)
    }

    /** 顶部状态浮窗、自动旋转与双击浮标开关键盘：默认值与持久化 */
    @Test
    fun displayAndInteractionPreferences() {
        val def = Settings()
        assertFalse(def.showStats)
        assertTrue(def.autoRotate)
        assertFalse(def.doubleTapKeyboard)
        assertFalse(def.rightAltAsWin)
        val parsedEmpty = Settings.parse(JSONObject())
        assertFalse(parsedEmpty.showStats)
        assertTrue(parsedEmpty.autoRotate)
        assertFalse(parsedEmpty.doubleTapKeyboard)
        assertFalse(parsedEmpty.rightAltAsWin)
        val custom = Settings(showStats = true, autoRotate = false, doubleTapKeyboard = true, rightAltAsWin = true)
        assertEquals(custom, Settings.parse(custom.toJson()))
    }

    /** 二期安全与防窥偏好：默认值、JSON 往返与非法值回退 */
    @Test
    fun securityPreferencesDefaultsAndSanitization() {
        val def = Settings()
        assertEquals(PrivacyMode.OVERLAY, def.privacyMode)
        assertEquals("black", def.privacyPreset)
        assertTrue(def.autoPrivacy)
        assertTrue(def.hostMute)
        assertTrue(def.restoreAudioOnEnd)
        assertTrue(def.lockOnEnd)

        val parsedEmpty = Settings.parse(JSONObject())
        assertEquals(def, parsedEmpty)

        val custom = Settings(
            privacyMode = PrivacyMode.DISPLAY_OFF,
            privacyPreset = "coffee_coder",
            autoPrivacy = false,
            hostMute = false,
            restoreAudioOnEnd = false,
            lockOnEnd = false,
        )
        assertEquals(custom, Settings.parse(custom.toJson()))

        // 非法或 off 偏好模式回退默认
        val bad = Settings.parse(
            JSONObject()
                .put("privacyMode", "off")
                .put("privacyPreset", "unknown_theme"),
        )
        assertEquals(PrivacyMode.OVERLAY, bad.privacyMode)
        assertEquals(PrivacyPresets.DEFAULT, bad.privacyPreset)
    }

    /** 会话悬浮圆钮位置：默认右上角 (1f, 0f)、自定义位置保存与越界回退 */
    @Test
    fun menuHandlePositionDefaultsAndPersistence() {
        val def = Settings()
        assertEquals(1f, def.menuHandleX, 0.0001f)
        assertEquals(0f, def.menuHandleY, 0.0001f)

        val parsedEmpty = Settings.parse(JSONObject())
        assertEquals(1f, parsedEmpty.menuHandleX, 0.0001f)
        assertEquals(0f, parsedEmpty.menuHandleY, 0.0001f)

        val custom = Settings(menuHandleX = 0.25f, menuHandleY = 0.75f)
        val roundTrip = Settings.parse(custom.toJson())
        assertEquals(0.25f, roundTrip.menuHandleX, 0.0001f)
        assertEquals(0.75f, roundTrip.menuHandleY, 0.0001f)

        val bad = Settings.parse(
            JSONObject()
                .put("menuHandleX", -0.5)
                .put("menuHandleY", 1.5),
        )
        assertEquals(1f, bad.menuHandleX, 0.0001f)
        assertEquals(0f, bad.menuHandleY, 0.0001f)
    }
}
