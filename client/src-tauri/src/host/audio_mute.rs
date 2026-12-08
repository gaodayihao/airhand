//! 被控端自动静音与条件恢复音量。
//!
//! 控制端要求“被控端静音运行”时，连接后把被控端默认扬声器（`eRender` / `eConsole`）静音；
//! WASAPI 环回采集（`audio/wasapi.rs`）取的是混音之后、硬件输出之前的数据，端点静音不影响采集，
//! 所以控制端照样听得到。
//!
//! 恢复音量必须同时满足 4 个条件（见 [`eligible`]）：
//!
//! 1. 控制端允许（`restore_audio_on_end`）；
//! 2. 静音之前被控端本来没静音；
//! 3. 现在默认扬声器还静音着（本机或远程手动取消过静音的不再覆盖）；
//! 4. 现在的默认扬声器还是静音之前那一个（中途换了耳机 / HDMI 的不动新设备）。
//!
//! 多个会话同时要求静音时按持有者（会话 id）计数：最后一个放开才恢复。断线等重连期间保持静音，
//! 到 `ending` 判定远程控制结束才恢复（[`on_remote_control_ended`]）。

use std::collections::HashMap;

/// 静音之前的端点状态
#[derive(Debug, Clone, PartialEq)]
struct Snapshot {
    device_id: String,
    pre_muted: bool,
    /// `0.0 ..= 1.0`
    pre_volume: f32,
}

/// 默认扬声器现在的状态
#[derive(Debug, Clone, PartialEq)]
struct Current {
    device_id: String,
    muted: bool,
    volume: f32,
}

/// 音频端点操作（Windows 是 WASAPI；单元测试里是假的）
trait Endpoint {
    fn current(&mut self) -> Result<Current, String>;
    fn set_mute(&mut self, mute: bool) -> Result<(), String>;
    fn set_volume(&mut self, volume: f32) -> Result<(), String>;
}

#[derive(Debug, Default)]
struct MuteState {
    /// 要求被控端静音的会话 → 它要不要在结束后恢复
    holders: HashMap<u64, bool>,
    /// 首次静音时拍下的快照；恢复 / 清理后清空
    snapshot: Option<Snapshot>,
    /// 本轮里任何一个会话要求过“结束后恢复”（持有者放开之后也算数，直到本轮结束）
    restore_on_end: bool,
    /// 上一次操作的说明（没有声卡等）
    detail: Option<String>,
}

/// 恢复音量的条件（见模块说明的 2、3、4；1 由调用的一方判断）
fn eligible(snap: &Snapshot, now: &Current) -> bool {
    !snap.pre_muted && now.muted && now.device_id == snap.device_id
}

impl MuteState {
    fn muted(&self) -> bool {
        !self.holders.is_empty() && self.snapshot.is_some()
    }

    /// 取消静音、还原音量（满足条件才动）。快照用掉了
    fn restore(&mut self, ep: &mut impl Endpoint) {
        let Some(snap) = self.snapshot.take() else {
            return;
        };
        let now = match ep.current() {
            Ok(n) => n,
            Err(e) => {
                self.detail = Some(e);
                return;
            }
        };
        if !eligible(&snap, &now) {
            return;
        }
        if let Err(e) = ep.set_mute(false) {
            self.detail = Some(e);
            return;
        }
        if let Err(e) = ep.set_volume(snap.pre_volume.clamp(0.0, 1.0)) {
            self.detail = Some(e);
        }
    }

    fn set_session(
        &mut self,
        ep: &mut impl Endpoint,
        session_id: u64,
        mute: bool,
        restore_on_end: bool,
    ) -> (bool, Option<String>) {
        if mute {
            self.holders.insert(session_id, restore_on_end);
            self.restore_on_end = self.holders.values().any(|r| *r);
            if self.snapshot.is_none() {
                match ep.current() {
                    Ok(cur) => {
                        let snap = Snapshot {
                            device_id: cur.device_id,
                            pre_muted: cur.muted,
                            pre_volume: cur.volume,
                        };
                        if !snap.pre_muted
                            && let Err(e) = ep.set_mute(true)
                        {
                            self.holders.remove(&session_id);
                            self.detail = Some(e);
                            return (false, self.detail.clone());
                        }
                        self.snapshot = Some(snap);
                        self.detail = None;
                    }
                    Err(e) => {
                        // 没有声卡等：不挡会话
                        self.holders.remove(&session_id);
                        self.detail = Some(e);
                        return (false, self.detail.clone());
                    }
                }
            }
        } else if self.holders.remove(&session_id).is_some() && self.holders.is_empty() {
            // 中途关了“被控端静音运行”：马上恢复（不看 restore_on_end）
            self.restore(ep);
            self.restore_on_end = false;
        }
        (self.muted(), self.detail.clone())
    }

    /// 只留下 `live` 里的持有者；都没了就恢复
    fn retain(&mut self, ep: &mut impl Endpoint, live: &[u64]) {
        let before = self.holders.len();
        self.holders.retain(|id, _| live.contains(id));
        if before != self.holders.len() && self.holders.is_empty() {
            self.finish(ep);
        }
    }

    /// 远程控制结束：按 `restore_on_end` 恢复，清空一切
    fn finish(&mut self, ep: &mut impl Endpoint) {
        self.holders.clear();
        if self.restore_on_end {
            self.restore(ep);
        } else {
            self.snapshot = None;
        }
        self.restore_on_end = false;
    }
}

#[cfg(windows)]
mod win {
    use super::{Current, Endpoint};
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    };

    pub(super) struct Wasapi {
        volume: Option<IAudioEndpointVolume>,
    }

    impl Wasapi {
        pub(super) fn new() -> Self {
            Self { volume: None }
        }

        fn open() -> Result<(String, IAudioEndpointVolume), String> {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|e| format!("can't create MMDeviceEnumerator: {e}"))?;
                let dev = en
                    .GetDefaultAudioEndpoint(eRender, eConsole)
                    .map_err(|e| format!("no default audio output: {e}"))?;
                let p = dev.GetId().map_err(|e| e.to_string())?;
                let id = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const _));
                let vol = dev
                    .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
                    .map_err(|e| format!("can't open the endpoint volume: {e}"))?;
                Ok((id, vol))
            }
        }

        fn vol(&mut self) -> Result<&IAudioEndpointVolume, String> {
            if self.volume.is_none() {
                self.volume = Some(Self::open()?.1);
            }
            Ok(self.volume.as_ref().unwrap())
        }
    }

    impl Endpoint for Wasapi {
        fn current(&mut self) -> Result<Current, String> {
            let (device_id, vol) = Self::open()?;
            let (muted, volume) = unsafe {
                (
                    vol.GetMute().map_err(|e| e.to_string())?.as_bool(),
                    vol.GetMasterVolumeLevelScalar().map_err(|e| e.to_string())?,
                )
            };
            self.volume = Some(vol);
            Ok(Current {
                device_id,
                muted,
                volume,
            })
        }

        fn set_mute(&mut self, mute: bool) -> Result<(), String> {
            let v = self.vol()?;
            unsafe { v.SetMute(mute, std::ptr::null()) }.map_err(|e| e.to_string())
        }

        fn set_volume(&mut self, volume: f32) -> Result<(), String> {
            let v = self.vol()?;
            unsafe { v.SetMasterVolumeLevelScalar(volume, std::ptr::null()) }
                .map_err(|e| e.to_string())
        }
    }
}

#[cfg(windows)]
mod global {
    use super::{MuteState, win::Wasapi};
    use std::sync::{LazyLock, Mutex};

    static STATE: LazyLock<Mutex<MuteState>> = LazyLock::new(Mutex::default);

    pub(super) fn with<T>(f: impl FnOnce(&mut MuteState, &mut Wasapi) -> T) -> T {
        let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
        // 端点每次现开：默认设备可能换了
        let mut ep = Wasapi::new();
        f(&mut s, &mut ep)
    }
}

#[cfg(not(windows))]
mod global {
    use super::{Current, Endpoint, MuteState};

    pub(super) struct NoAudio;

    impl Endpoint for NoAudio {
        fn current(&mut self) -> Result<Current, String> {
            Err("host muting is only supported on Windows".into())
        }
        fn set_mute(&mut self, _: bool) -> Result<(), String> {
            Err("unsupported".into())
        }
        fn set_volume(&mut self, _: f32) -> Result<(), String> {
            Err("unsupported".into())
        }
    }

    pub(super) fn with<T>(f: impl FnOnce(&mut MuteState, &mut NoAudio) -> T) -> T {
        f(&mut MuteState::default(), &mut NoAudio)
    }
}

/// 一个会话要求 / 不再要求被控端静音。返回 `(现在是不是静音着, 说明)`；
/// 没有声卡等做不到时返回 `(false, Some(原因))`，不挡会话
pub fn set_session_mute(
    session_id: u64,
    mute: bool,
    restore_on_end: bool,
) -> (bool, Option<String>) {
    global::with(|s, ep| s.set_session(ep, session_id, mute, restore_on_end))
}

/// 只留下还活着的会话：没人要求静音了就恢复（别的会话还在控制时，断开的那个放开了它的静音）
pub fn retain_sessions(live: &[u64]) {
    global::with(|s, ep| s.retain(ep, live));
}

/// 远程控制结束（`ending` 收尾的最后一步）：按条件恢复声音
pub fn on_remote_control_ended() {
    global::with(|s, ep| s.finish(ep));
}

/// 进程退出收尾
pub fn shutdown() {
    on_remote_control_ended();
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        cur: Current,
        fail: bool,
        calls: Vec<String>,
    }

    impl Fake {
        fn new(muted: bool, volume: f32) -> Self {
            Self {
                cur: Current {
                    device_id: "spk".into(),
                    muted,
                    volume,
                },
                fail: false,
                calls: vec![],
            }
        }
    }

    impl Endpoint for Fake {
        fn current(&mut self) -> Result<Current, String> {
            if self.fail {
                return Err("no device".into());
            }
            Ok(self.cur.clone())
        }
        fn set_mute(&mut self, m: bool) -> Result<(), String> {
            self.calls.push(format!("mute={m}"));
            self.cur.muted = m;
            Ok(())
        }
        fn set_volume(&mut self, v: f32) -> Result<(), String> {
            self.calls.push(format!("vol={v}"));
            self.cur.volume = v;
            Ok(())
        }
    }

    #[test]
    fn mutes_and_restores_exactly() {
        let (mut s, mut ep) = (MuteState::default(), Fake::new(false, 0.65));
        assert_eq!(s.set_session(&mut ep, 1, true, true), (true, None));
        assert!(ep.cur.muted);
        // 中途音量被别的东西动过也要还原成连接前的
        ep.cur.volume = 0.1;
        s.finish(&mut ep);
        assert!(!ep.cur.muted);
        assert_eq!(ep.cur.volume, 0.65);
        assert!(!s.muted());
    }

    #[test]
    fn was_muted_before_stays_muted() {
        let (mut s, mut ep) = (MuteState::default(), Fake::new(true, 0.4));
        s.set_session(&mut ep, 1, true, true);
        assert!(ep.calls.is_empty());
        s.finish(&mut ep);
        assert!(ep.cur.muted);
        assert!(ep.calls.is_empty());
    }

    #[test]
    fn changed_device_is_left_alone() {
        let (mut s, mut ep) = (MuteState::default(), Fake::new(false, 0.5));
        s.set_session(&mut ep, 1, true, true);
        ep.cur.device_id = "headset".into();
        ep.cur.muted = true;
        ep.calls.clear();
        s.finish(&mut ep);
        assert!(ep.calls.is_empty());
    }

    #[test]
    fn manually_unmuted_is_not_overwritten() {
        let (mut s, mut ep) = (MuteState::default(), Fake::new(false, 0.5));
        s.set_session(&mut ep, 1, true, true);
        ep.cur.muted = false;
        ep.cur.volume = 0.9;
        ep.calls.clear();
        s.finish(&mut ep);
        assert!(ep.calls.is_empty());
        assert_eq!(ep.cur.volume, 0.9);
    }

    #[test]
    fn restore_flag_off_keeps_it_muted() {
        let (mut s, mut ep) = (MuteState::default(), Fake::new(false, 0.5));
        s.set_session(&mut ep, 1, true, false);
        s.finish(&mut ep);
        assert!(ep.cur.muted);
        assert!(s.snapshot.is_none());
    }

    #[test]
    fn turning_mute_off_mid_session_restores_at_once() {
        let (mut s, mut ep) = (MuteState::default(), Fake::new(false, 0.7));
        s.set_session(&mut ep, 1, true, false);
        assert_eq!(s.set_session(&mut ep, 1, false, false), (false, None));
        assert!(!ep.cur.muted);
        assert_eq!(ep.cur.volume, 0.7);
    }

    #[test]
    fn holders_are_counted() {
        let (mut s, mut ep) = (MuteState::default(), Fake::new(false, 0.7));
        s.set_session(&mut ep, 1, true, true);
        s.set_session(&mut ep, 2, true, true);
        s.set_session(&mut ep, 1, false, true);
        assert!(ep.cur.muted, "session 2 still wants it muted");
        s.retain(&mut ep, &[3]);
        assert!(!ep.cur.muted, "the orphan holder is dropped");
        assert_eq!(ep.cur.volume, 0.7);
    }

    #[test]
    fn retain_keeps_live_holders() {
        let (mut s, mut ep) = (MuteState::default(), Fake::new(false, 0.7));
        s.set_session(&mut ep, 1, true, true);
        s.set_session(&mut ep, 2, true, true);
        s.retain(&mut ep, &[2]);
        assert!(ep.cur.muted);
        assert!(s.muted());
    }

    #[test]
    fn no_device_does_not_block() {
        let (mut s, mut ep) = (MuteState::default(), Fake::new(false, 0.7));
        ep.fail = true;
        let (muted, detail) = s.set_session(&mut ep, 1, true, true);
        assert!(!muted);
        assert!(detail.is_some());
        s.finish(&mut ep);
    }

    #[test]
    fn volume_is_clamped() {
        let (mut s, mut ep) = (MuteState::default(), Fake::new(false, 0.5));
        s.set_session(&mut ep, 1, true, true);
        s.snapshot.as_mut().unwrap().pre_volume = 7.0;
        s.finish(&mut ep);
        assert_eq!(ep.cur.volume, 1.0);
    }
}
