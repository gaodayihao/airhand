//! 文件背景流动态让路限速器（LEDBAT 简化稳健版，见三期实施计划 Task 2）。
//!
//! 复用被控端 `Flows` 实时观测的排队延迟与视频活跃状态：
//! - 无画面活动（纯文件会话或画面静止超过 500 ms）或用户选 `Unlimited` 时零延迟直通；
//! - 画面活跃且排队延迟超过 15 ms（早于视频 30 ms 降码率阈值）时乘性降速让路，保底 256 KiB/s 防超时；
//! - 排队回落到 8 ms 以下时加性恢复，直至恢复全速；
//! - 固定档位（`2M / 5M / 10M`）使用令牌桶平滑整形。

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use airhand_proto::fs::FileRateLimit;

/// 让路阈值（毫秒）：低于视频 `QUEUE_HIGH_MS = 30.0`
const TARGET_QUEUE_MS: f64 = 15.0;
/// 恢复探测阈值（毫秒）
const LOW_QUEUE_MS: f64 = 8.0;
/// 自动让路保底速率（256 KiB/s），确保 64 KiB 分块最多 ~250 ms 发出一帧，不触发流超时
const MIN_AUTO_RATE_BPS: f64 = 256.0 * 1024.0;
/// 首次触发让路时的初始上限（4 MiB/s）
const INITIAL_BACKOFF_RATE_BPS: f64 = 4.0 * 1024.0 * 1024.0;
/// 链路空闲时的加性恢复步长（+512 KiB/s / 100ms）
const ADDITIVE_INCREASE_BPS: f64 = 512.0 * 1024.0;
/// 恢复超过此速率即解除自动限速上限，切回零延迟全速直通
const MAX_AUTO_CAP_BPS: f64 = 100.0 * 1024.0 * 1024.0;
/// 采样间隔
const PROBE_INTERVAL: Duration = Duration::from_millis(100);
/// 令牌桶最大突发容量（128 KiB = 2 个 64 KiB 分块）
const BURST_CAP: f64 = 128.0 * 1024.0;

/// 会话视频流排队观测快照
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlowSnapshot {
    pub video_active: bool,
    pub max_queue_ms: f64,
}

impl FlowSnapshot {
    pub const fn inactive() -> Self {
        Self {
            video_active: false,
            max_queue_ms: 0.0,
        }
    }
}

/// 零额外报文的排队观测回调
pub type FlowProbe = Arc<dyn Fn() -> FlowSnapshot + Send + Sync>;

struct PacerState {
    limit: FileRateLimit,
    auto_rate_bps: Option<f64>,
    tokens: f64,
    last_refill: Instant,
    last_probe: Option<Instant>,
    probe: Option<FlowProbe>,
}

/// 背景文件发送流限速器（线程安全，供 `Files` 内部所有发送任务共享）
pub struct FilePacer {
    state: Mutex<PacerState>,
}

impl Default for FilePacer {
    fn default() -> Self {
        Self::new(FileRateLimit::Auto)
    }
}

impl FilePacer {
    pub fn new(limit: FileRateLimit) -> Self {
        let now = Instant::now();
        Self {
            state: Mutex::new(PacerState {
                limit,
                auto_rate_bps: None,
                tokens: BURST_CAP,
                last_refill: now,
                last_probe: None,
                probe: None,
            }),
        }
    }

    pub fn set_probe(&self, probe: FlowProbe) {
        let mut st = self.state.lock().unwrap();
        st.probe = Some(probe);
        st.last_probe = None;
    }

    pub fn set_limit(&self, limit: FileRateLimit) {
        let mut st = self.state.lock().unwrap();
        st.limit = limit;
        if limit != FileRateLimit::Auto {
            st.auto_rate_bps = None;
        }
        st.tokens = st.tokens.min(BURST_CAP);
        st.last_refill = Instant::now();
        st.last_probe = None;
    }

    pub fn limit(&self) -> FileRateLimit {
        self.state.lock().unwrap().limit
    }

    /// 在发送 `bytes` 字节前获取发送许可；返回需要等待时异步让出时间片
    pub async fn acquire(&self, bytes: usize) {
        let wait = self.step(Instant::now(), bytes);
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }

    fn step(&self, now: Instant, bytes: usize) -> Duration {
        let mut st = self.state.lock().unwrap();
        let target_bps = match st.limit {
            FileRateLimit::Unlimited => {
                st.auto_rate_bps = None;
                return Duration::ZERO;
            }
            FileRateLimit::Limit2M => Some(2.0 * 1024.0 * 1024.0),
            FileRateLimit::Limit5M => Some(5.0 * 1024.0 * 1024.0),
            FileRateLimit::Limit10M => Some(10.0 * 1024.0 * 1024.0),
            FileRateLimit::Auto | FileRateLimit::Unknown(_) => {
                let due = st
                    .last_probe
                    .is_none_or(|t| now.saturating_duration_since(t) >= PROBE_INTERVAL);
                if due {
                    st.last_probe = Some(now);
                    if let Some(probe) = st.probe.clone() {
                        let snap = probe();
                        if !snap.video_active {
                            st.auto_rate_bps = None;
                        } else if snap.max_queue_ms > TARGET_QUEUE_MS {
                            let cur = st.auto_rate_bps.unwrap_or(INITIAL_BACKOFF_RATE_BPS);
                            let next = (cur * 0.7).max(MIN_AUTO_RATE_BPS);
                            st.auto_rate_bps = Some(next);
                        } else if snap.max_queue_ms < LOW_QUEUE_MS
                            && let Some(cur) = st.auto_rate_bps
                        {
                            let next = cur + ADDITIVE_INCREASE_BPS;
                            st.auto_rate_bps = if next >= MAX_AUTO_CAP_BPS {
                                None
                            } else {
                                Some(next)
                            };
                        }
                    } else {
                        st.auto_rate_bps = None;
                    }
                }
                st.auto_rate_bps
            }
        };

        let Some(rate_bps) = target_bps else {
            st.last_refill = now;
            st.tokens = BURST_CAP;
            return Duration::ZERO;
        };

        let elapsed = now.saturating_duration_since(st.last_refill).as_secs_f64();
        st.last_refill = now;
        st.tokens = (st.tokens + elapsed * rate_bps).min(BURST_CAP);
        st.tokens -= bytes as f64;
        if st.tokens < 0.0 {
            Duration::from_secs_f64((-st.tokens) / rate_bps)
        } else {
            Duration::ZERO
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn auto_backs_off_under_high_queue_and_recovers_when_idle() {
        let pacer = FilePacer::new(FileRateLimit::Auto);
        let active = Arc::new(AtomicBool::new(true));
        let queue_ms = Arc::new(Mutex::new(25.0_f64));
        {
            let active = active.clone();
            let queue_ms = queue_ms.clone();
            pacer.set_probe(Arc::new(move || FlowSnapshot {
                video_active: active.load(Ordering::Relaxed),
                max_queue_ms: *queue_ms.lock().unwrap(),
            }));
        }

        let t0 = Instant::now();
        // 首次触发高排队：从 4 MiB/s 乘以 0.7 降速
        let _ = pacer.step(t0, 64 * 1024);
        let r1 = pacer.state.lock().unwrap().auto_rate_bps.unwrap();
        assert!((r1 - INITIAL_BACKOFF_RATE_BPS * 0.7).abs() < 1.0);

        // 持续高排队：一直降到保底 256 KiB/s，不再低于下限
        let mut t = t0;
        for _ in 0..20 {
            t += Duration::from_millis(120);
            let _ = pacer.step(t, 64 * 1024);
        }
        let r_floor = pacer.state.lock().unwrap().auto_rate_bps.unwrap();
        assert!((r_floor - MIN_AUTO_RATE_BPS).abs() < 1.0);
        // 保底速率下发送 64 KiB + 64 KiB 后继续发送应产生等待（<= ~250ms 级别）
        let w = pacer.step(t, 64 * 1024);
        assert!(w > Duration::ZERO);

        // 排队回落到 < 8 ms：加性恢复
        *queue_ms.lock().unwrap() = 3.0;
        t += Duration::from_millis(120);
        let _ = pacer.step(t, 64 * 1024);
        let r_up = pacer.state.lock().unwrap().auto_rate_bps.unwrap();
        assert!((r_up - (MIN_AUTO_RATE_BPS + ADDITIVE_INCREASE_BPS)).abs() < 1.0);

        // 画面静止（video_active = false）：立即解除上限，零睡眠全速
        active.store(false, Ordering::Relaxed);
        t += Duration::from_millis(120);
        let w = pacer.step(t, 64 * 1024);
        assert_eq!(w, Duration::ZERO);
        assert!(pacer.state.lock().unwrap().auto_rate_bps.is_none());
    }

    #[test]
    fn fixed_limits_and_unlimited_behave_as_expected() {
        let pacer = FilePacer::new(FileRateLimit::Limit2M);
        let t0 = Instant::now();
        // 突发额度 128 KiB，前两次 64 KiB 放行，第三次需要等待约 31.25ms
        assert_eq!(pacer.step(t0, 64 * 1024), Duration::ZERO);
        assert_eq!(pacer.step(t0, 64 * 1024), Duration::ZERO);
        let wait = pacer.step(t0, 64 * 1024);
        assert!(wait >= Duration::from_millis(30) && wait <= Duration::from_millis(35));

        pacer.set_limit(FileRateLimit::Limit5M);
        assert_eq!(pacer.limit(), FileRateLimit::Limit5M);
        let t1 = t0 + Duration::from_secs(1);
        assert_eq!(pacer.step(t1, 64 * 1024), Duration::ZERO);
        assert_eq!(pacer.step(t1, 64 * 1024), Duration::ZERO);
        let wait5 = pacer.step(t1, 64 * 1024);
        assert!(wait5 >= Duration::from_millis(11) && wait5 <= Duration::from_millis(15));

        pacer.set_limit(FileRateLimit::Unlimited);
        assert_eq!(pacer.step(t1, 1024 * 1024), Duration::ZERO);
    }

    #[tokio::test]
    async fn acquire_completes_under_limit() {
        let pacer = FilePacer::new(FileRateLimit::Limit10M);
        pacer.acquire(64 * 1024).await;
        pacer.acquire(64 * 1024).await;
    }
}
