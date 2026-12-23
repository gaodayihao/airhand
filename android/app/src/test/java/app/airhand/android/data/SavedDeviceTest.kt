package app.airhand.android.data

import app.airhand.android.core.ExtensionResolution
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test

class SavedDeviceTest {
    /** 互换 Ctrl 和 ⌘：默认关闭（以前保存的设备没有这一项也是关闭），打开之后记得住 */
    @Test
    fun ctrlCommandSwapIsOffByDefaultAndRemembered() {
        val old = SavedDevice.parse(JSONObject().put("code", "482913").put("hostOs", "macOS"))
        assertFalse(old.swapCtrlCommand)
        assertFalse(old.autoPrivacy)
        assertFalse(old.autoHostMute)
        assertNull(old.remoteUploadDir)
        assertNull(old.extensionResolution)
        val on = old.copy(
            swapCtrlCommand = true,
            autoPrivacy = true,
            autoHostMute = true,
            remoteUploadDir = "D:\\Recv",
            extensionResolution = ExtensionResolution(1600, 1068),
        )
        assertEquals(on, SavedDevice.parse(on.toJson()))
    }

    @Test
    fun invalidExtensionResolutionParsesAsNull() {
        val json = JSONObject()
            .put("code", "482913")
            .put("extensionResolution", JSONObject().put("width", 100).put("height", 100))
        val parsed = SavedDevice.parse(json)
        assertNull(parsed.extensionResolution)
    }
}
