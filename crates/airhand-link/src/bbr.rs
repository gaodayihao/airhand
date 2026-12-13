//! 基于完整 RTT 滑动窗口交付速率的 BBRv1 拥塞控制器。
//!
//! `quinn-proto 0.11` 内置的 `Bbr` 将每个 ACK 帧（公网常见每 2 包 ≈ 2.4 KB 触发一次）的瞬时样本
//! 直接当作带宽估计（`bytes / ack_gap`），导致公网中继或高延迟链路下的大流量发送速率被锁死在 ~1 MB/s。
//!
//! [`BatchedBbrConfig`] 实现了完整的 RTT 窗口交付速率采样与 BBRv1 状态机：
//! - [`DeliverySampler`] 按至少一个 `min_rtt` 的时间跨度统计累计已确认字节的真实交付速率，
//!   在高频小 ACK 帧下仍能准确测出链路真实带宽；
//! - 10 轮 `MinMax` 滤波器保留近期峰值带宽并在 10 轮后过期；
//! - `Startup / Drain / ProbeBw / ProbeRtt` 状态机在保持 BBR 对随机丢包强抗性（保障视频流畅）的同时，
//!   驱动 `cwnd` 与发送节奏跑满真实带宽。

use std::any::Any;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use quinn::congestion::{BbrConfig, Controller, ControllerFactory, ControllerMetrics};
use quinn_proto::RttEstimator;

const BASE_MTU: u64 = 1200;
const INITIAL_CWND_PACKETS: u64 = 64;
const MIN_CWND_PACKETS: u64 = 16;
const MAX_CWND: u64 = 64 * 1024 * 1024;
const PACING_GAIN: [f32; 8] = [1.25, 0.75, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0];
const STARTUP_GROWTH_TARGET: f64 = 1.25;
const STARTUP_ROUNDS_NO_GROWTH: u8 = 3;
const MIN_RTT_EXPIRY: Duration = Duration::from_secs(10);
const PROBE_RTT_HOLD: Duration = Duration::from_millis(200);
const PROBE_RTT_MAX_HOLD: Duration = Duration::from_millis(500);
const MIN_SAMPLE_WINDOW: Duration = Duration::from_millis(2);
const IDLE_RESET: Duration = Duration::from_millis(200);
const INFLIGHT_HI_EXPIRY: Duration = Duration::from_secs(2);

/// 基于 RTT 窗口交付速率的 BBRv1 拥塞控制器工厂（保持原名称兼容配置入口）
#[derive(Debug, Default, Clone)]
pub struct BatchedBbrConfig(pub BbrConfig);

impl ControllerFactory for BatchedBbrConfig {
    fn build(self: Arc<Self>, now: Instant, current_mtu: u16) -> Box<dyn Controller> {
        let mtu = u64::from(current_mtu).max(512);
        let init_cwnd = INITIAL_CWND_PACKETS * mtu;
        Box::new(BbrController {
            current_mtu: mtu,
            init_cwnd,
            min_cwnd: MIN_CWND_PACKETS * mtu,
            cwnd: init_cwnd,
            mode: Mode::Startup,
            max_bw: RoundMaxFilter::default(),
            sampler: DeliverySampler::default(),
            min_rtt: Duration::ZERO,
            srtt: Duration::ZERO,
            min_rtt_stamp: now,
            probe_rtt_last: now,
            probe_rtt_entered_at: None,
            probe_rtt_done_at: None,
            drain_entered_at: None,
            cycle_idx: 0,
            last_cycle_start: None,
            pacing_gain: 2.885,
            max_sent_pkt: 0,
            max_acked_pkt: 0,
            round_end_pkt: 0,
            round_count: 0,
            is_at_full_bw: false,
            bw_at_last_round: 0,
            rounds_without_growth: 0,
            last_startup_check: None,
            bytes_acked_this_batch: 0,
            batch_app_limited: true,
            bytes_acked_in_round: 0,
            bytes_lost_in_round: 0,
            loss_events_in_round: 0,
            inflight_hi: None,
            inflight_hi_stamp: None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Startup,
    Drain,
    ProbeBw,
    ProbeRtt,
}

#[derive(Debug, Clone, Copy, Default)]
struct SamplePoint {
    round: u64,
    value: u64,
}

/// Kathleen Nichols 10 轮滑动窗口最大值滤波器
#[derive(Debug, Clone)]
struct RoundMaxFilter {
    window: u64,
    samples: [SamplePoint; 3],
}

impl Default for RoundMaxFilter {
    fn default() -> Self {
        Self {
            window: 10,
            samples: [SamplePoint::default(); 3],
        }
    }
}

impl RoundMaxFilter {
    fn get(&self) -> u64 {
        self.samples[0].value
    }

    fn reset(&mut self) {
        self.samples = [SamplePoint::default(); 3];
    }

    fn update_max(&mut self, round: u64, value: u64) {
        let s = SamplePoint { round, value };
        if self.samples[0].value == 0
            || s.value >= self.samples[0].value
            || s.round.saturating_sub(self.samples[2].round) > self.window
        {
            self.samples = [s; 3];
            return;
        }
        if s.value >= self.samples[1].value {
            self.samples[2] = s;
            self.samples[1] = s;
        } else if s.value >= self.samples[2].value {
            self.samples[2] = s;
        }
        let dt = s.round.saturating_sub(self.samples[0].round);
        if dt > self.window {
            self.samples[0] = self.samples[1];
            self.samples[1] = self.samples[2];
            self.samples[2] = s;
            if s.round.saturating_sub(self.samples[0].round) > self.window {
                self.samples[0] = self.samples[1];
                self.samples[1] = self.samples[2];
                self.samples[2] = s;
            }
        } else if self.samples[1].round == self.samples[0].round && dt > self.window / 4 {
            self.samples[2] = s;
            self.samples[1] = s;
        } else if self.samples[2].round == self.samples[1].round && dt > self.window / 2 {
            self.samples[2] = s;
        }
    }
}

/// 基于完整 RTT 时间窗口的交付速率采样器
#[derive(Debug, Clone, Default)]
struct DeliverySampler {
    total_acked: u64,
    samples: VecDeque<(Instant, u64)>,
}

impl DeliverySampler {
    fn record(&mut self, now: Instant, bytes: u64) {
        let prev_acked = self.total_acked;
        self.total_acked = self.total_acked.saturating_add(bytes);
        if self
            .samples
            .back()
            .is_some_and(|(t, _)| now.saturating_duration_since(*t) > IDLE_RESET)
        {
            self.samples.clear();
            self.samples.push_back((now, prev_acked));
        }
        if let Some((last_t, last_bytes)) = self.samples.back_mut()
            && *last_t == now
        {
            *last_bytes = self.total_acked;
        } else {
            self.samples.push_back((now, self.total_acked));
        }
    }

    fn sample(
        &mut self,
        now: Instant,
        min_rtt: Duration,
        round: u64,
        app_limited: bool,
        max_bw: &mut RoundMaxFilter,
    ) -> Option<u64> {
        let window = min_rtt.max(MIN_SAMPLE_WINDOW);
        while self.samples.len() >= 2
            && now.saturating_duration_since(self.samples[1].0) >= window
        {
            self.samples.pop_front();
        }
        let &(old_t, old_acked) = self.samples.front()?;
        let elapsed = now.saturating_duration_since(old_t);
        if elapsed < window / 2 {
            return None;
        }
        let dt = elapsed.as_secs_f64();
        if dt <= 0.0 {
            return None;
        }
        let delta = self.total_acked.saturating_sub(old_acked);
        if delta == 0 {
            return None;
        }
        let rate_bps = (delta as f64 / dt) as u64;
        if !app_limited || rate_bps > max_bw.get() {
            max_bw.update_max(round, rate_bps);
        }
        Some(rate_bps)
    }
}

#[derive(Clone)]
struct BbrController {
    current_mtu: u64,
    init_cwnd: u64,
    min_cwnd: u64,
    cwnd: u64,
    mode: Mode,
    max_bw: RoundMaxFilter,
    sampler: DeliverySampler,
    min_rtt: Duration,
    srtt: Duration,
    min_rtt_stamp: Instant,
    probe_rtt_last: Instant,
    probe_rtt_entered_at: Option<Instant>,
    probe_rtt_done_at: Option<Instant>,
    drain_entered_at: Option<Instant>,
    cycle_idx: usize,
    last_cycle_start: Option<Instant>,
    pacing_gain: f32,
    max_sent_pkt: u64,
    max_acked_pkt: u64,
    round_end_pkt: u64,
    round_count: u64,
    is_at_full_bw: bool,
    bw_at_last_round: u64,
    rounds_without_growth: u8,
    last_startup_check: Option<Instant>,
    bytes_acked_this_batch: u64,
    batch_app_limited: bool,
    bytes_acked_in_round: u64,
    bytes_lost_in_round: u64,
    loss_events_in_round: u32,
    inflight_hi: Option<u64>,
    inflight_hi_stamp: Option<Instant>,
}

impl BbrController {
    fn effective_rtt(&self, gain: f32) -> Duration {
        if self.min_rtt.is_zero() {
            return self.srtt;
        }
        if gain < 1.0 {
            self.min_rtt.max(self.srtt / 2)
        } else {
            self.min_rtt.max(self.srtt.min(self.min_rtt * 3))
        }
    }

    fn target_cwnd(&self, gain: f32) -> u64 {
        let bw = self.max_bw.get();
        let rtt = self.effective_rtt(gain);
        if bw == 0 || rtt.is_zero() {
            return self.init_cwnd;
        }
        let bdp = (bw as f64) * rtt.as_secs_f64();
        let target = (f64::from(gain) * bdp) as u64 + 8 * self.current_mtu;
        target.clamp(self.min_cwnd, MAX_CWND)
    }

    fn cwnd_gain(&self) -> f32 {
        match self.mode {
            Mode::Startup => 2.5,
            Mode::Drain => 1.5,
            Mode::ProbeBw => {
                if self.pacing_gain > 1.0 {
                    2.5
                } else if self.pacing_gain < 1.0 {
                    1.5
                } else {
                    2.0
                }
            }
            Mode::ProbeRtt => 0.75,
        }
    }

    fn enter_probe_bw(&mut self, now: Instant) {
        self.mode = Mode::ProbeBw;
        self.cycle_idx = 0;
        self.pacing_gain = PACING_GAIN[0];
        self.last_cycle_start = Some(now);
    }

    fn update_probe_bw_cycle(&mut self, now: Instant, in_flight: u64) {
        let min_rtt = self.min_rtt.max(MIN_SAMPLE_WINDOW);
        let mut advance = self
            .last_cycle_start
            .is_some_and(|t| now.saturating_duration_since(t) >= min_rtt);

        if self.pacing_gain > 1.0 && in_flight < self.target_cwnd(self.pacing_gain) {
            // 尚未把探测增益打入链路时不提前结束探测相位
            advance = self
                .last_cycle_start
                .is_some_and(|t| now.saturating_duration_since(t) >= min_rtt * 2);
        }
        if self.pacing_gain < 1.0 && in_flight <= self.target_cwnd(1.0) {
            advance = true;
        }
        if advance {
            self.cycle_idx = (self.cycle_idx + 1) % PACING_GAIN.len();
            self.pacing_gain = PACING_GAIN[self.cycle_idx];
            self.last_cycle_start = Some(now);
        }
    }

    fn check_full_bw(&mut self, now: Instant, app_limited: bool) {
        if app_limited || self.is_at_full_bw {
            return;
        }
        let bw = self.max_bw.get();
        if bw == 0 {
            return;
        }
        if self
            .last_startup_check
            .is_some_and(|t| now.saturating_duration_since(t) < self.min_rtt.max(Duration::from_millis(10)))
        {
            return;
        }
        self.last_startup_check = Some(now);
        let target = (self.bw_at_last_round as f64 * STARTUP_GROWTH_TARGET) as u64;
        if bw >= target {
            self.bw_at_last_round = bw;
            self.rounds_without_growth = 0;
            return;
        }
        self.rounds_without_growth = self.rounds_without_growth.saturating_add(1);
        if self.rounds_without_growth >= STARTUP_ROUNDS_NO_GROWTH {
            self.is_at_full_bw = true;
        }
    }

    fn maybe_enter_or_exit_probe_rtt(
        &mut self,
        now: Instant,
        is_round_start: bool,
        in_flight: u64,
        app_limited: bool,
    ) {
        let min_rtt_expired =
            !app_limited && now.saturating_duration_since(self.min_rtt_stamp) > MIN_RTT_EXPIRY;
        if min_rtt_expired
            && self.mode != Mode::ProbeRtt
            && now.saturating_duration_since(self.probe_rtt_last) > MIN_RTT_EXPIRY
        {
            self.mode = Mode::ProbeRtt;
            self.pacing_gain = 1.0;
            self.probe_rtt_entered_at = Some(now);
            self.probe_rtt_done_at = None;
            self.probe_rtt_last = now;
        }

        if self.mode == Mode::ProbeRtt {
            let probe_cwnd = self.target_cwnd(0.75).max(self.min_cwnd);
            match self.probe_rtt_done_at {
                None => {
                    let timed_out = self
                        .probe_rtt_entered_at
                        .is_some_and(|t| now.saturating_duration_since(t) >= PROBE_RTT_MAX_HOLD);
                    if in_flight < probe_cwnd + self.current_mtu || timed_out {
                        self.probe_rtt_done_at = Some(now + PROBE_RTT_HOLD);
                    }
                }
                Some(done_at) if (is_round_start && now >= done_at) || now >= done_at + PROBE_RTT_HOLD => {
                    self.probe_rtt_entered_at = None;
                    self.probe_rtt_done_at = None;
                    if self.is_at_full_bw {
                        self.enter_probe_bw(now);
                    } else {
                        self.mode = Mode::Startup;
                        self.pacing_gain = 2.885;
                    }
                }
                Some(_) => {}
            }
        }
    }
    fn record_ack(
        &mut self,
        now: Instant,
        bytes: u64,
        app_limited: bool,
        srtt: Duration,
        rtt_min: Duration,
    ) {
        self.sampler.record(now, bytes);
        self.bytes_acked_this_batch = self.bytes_acked_this_batch.saturating_add(bytes);
        self.batch_app_limited &= app_limited;

        self.srtt = srtt;
        if !rtt_min.is_zero() && (self.min_rtt.is_zero() || rtt_min < self.min_rtt) {
            self.min_rtt = rtt_min;
            self.min_rtt_stamp = now;
            self.probe_rtt_last = now;
        }
    }
}

impl Controller for BbrController {
    fn on_sent(&mut self, _now: Instant, _bytes: u64, last_packet_number: u64) {
        self.max_sent_pkt = last_packet_number;
    }

    fn on_ack(
        &mut self,
        now: Instant,
        _sent: Instant,
        bytes: u64,
        app_limited: bool,
        rtt: &RttEstimator,
    ) {
        self.record_ack(now, bytes, app_limited, rtt.get(), rtt.min());
    }

    fn on_end_acks(
        &mut self,
        now: Instant,
        in_flight: u64,
        app_limited: bool,
        largest_packet_num_acked: Option<u64>,
    ) {
        let bytes_acked = std::mem::take(&mut self.bytes_acked_this_batch);
        let batch_app_limited = std::mem::replace(&mut self.batch_app_limited, true) && app_limited;
        self.bytes_acked_in_round = self.bytes_acked_in_round.saturating_add(bytes_acked);

        if let Some(pkt) = largest_packet_num_acked {
            self.max_acked_pkt = self.max_acked_pkt.max(pkt);
        }

        let is_round_start = if bytes_acked > 0 && self.max_acked_pkt > self.round_end_pkt {
            self.round_end_pkt = self.max_sent_pkt;
            self.round_count = self.round_count.saturating_add(1);
            true
        } else {
            false
        };

        self.sampler.sample(
            now,
            self.min_rtt,
            self.round_count,
            batch_app_limited,
            &mut self.max_bw,
        );

        if is_round_start {
            self.check_full_bw(now, batch_app_limited);
            let total = self.bytes_acked_in_round.saturating_add(self.bytes_lost_in_round);
            let heavy_loss = self.loss_events_in_round >= 4
                && self.bytes_lost_in_round >= 6 * self.current_mtu
                && total > 0
                && self.bytes_lost_in_round.saturating_mul(12) > total;
            if heavy_loss {
                if self.mode == Mode::Startup {
                    self.is_at_full_bw = true;
                    self.mode = Mode::Drain;
                    self.pacing_gain = 1.0 / 2.885;
                    self.drain_entered_at = Some(now);
                    let hi = self.cwnd.min(self.target_cwnd(1.5)).max(self.init_cwnd);
                    self.inflight_hi = Some(hi);
                    self.inflight_hi_stamp = Some(now);
                    self.cwnd = hi;
                } else if self.mode == Mode::ProbeBw {
                    let floor = self.target_cwnd(1.25).max(self.init_cwnd);
                    let reduced = (((self.cwnd as f64) * 0.75) as u64).max(floor);
                    self.inflight_hi =
                        Some(self.inflight_hi.map_or(reduced, |h| h.min(reduced).max(floor)));
                    self.inflight_hi_stamp = Some(now);
                    self.cwnd = reduced;
                    if self.pacing_gain > 1.0 {
                        self.cycle_idx = 1;
                        self.pacing_gain = PACING_GAIN[1];
                        self.last_cycle_start = Some(now);
                    }
                }
            } else if self.bytes_lost_in_round == 0 {
                if self
                    .inflight_hi_stamp
                    .is_some_and(|t| now.saturating_duration_since(t) >= INFLIGHT_HI_EXPIRY)
                {
                    self.inflight_hi = None;
                    self.inflight_hi_stamp = None;
                } else if self.mode == Mode::ProbeBw
                    && self.pacing_gain > 1.0
                    && let Some(hi) = &mut self.inflight_hi
                {
                    *hi = hi
                        .saturating_add((*hi / 8).max(self.current_mtu))
                        .min(MAX_CWND);
                }
            }
        }

        if self.mode == Mode::ProbeBw && !batch_app_limited {
            let bw = self.max_bw.get();
            if self.bw_at_last_round > 0
                && bw >= (self.bw_at_last_round as f64 * 1.5) as u64
                && self.bytes_lost_in_round == 0
            {
                self.mode = Mode::Startup;
                self.pacing_gain = 2.885;
                self.is_at_full_bw = false;
                self.rounds_without_growth = 0;
                self.bw_at_last_round = bw;
                self.last_startup_check = Some(now);
            } else if (is_round_start || self.bw_at_last_round == 0) && bw > 0 {
                self.bw_at_last_round = bw;
            }
        }

        if self.mode == Mode::Startup && self.is_at_full_bw {
            self.mode = Mode::Drain;
            self.pacing_gain = 1.0 / 2.885;
            self.drain_entered_at = Some(now);
        }
        if self.mode == Mode::Drain {
            let drain_elapsed = self
                .drain_entered_at
                .is_some_and(|t| now.saturating_duration_since(t) >= self.min_rtt.max(MIN_SAMPLE_WINDOW));
            if in_flight <= self.target_cwnd(1.0) || drain_elapsed {
                self.drain_entered_at = None;
                self.enter_probe_bw(now);
            }
        }
        if self.mode == Mode::ProbeBw {
            self.update_probe_bw_cycle(now, in_flight);
        }

        self.maybe_enter_or_exit_probe_rtt(now, is_round_start, in_flight, batch_app_limited);

        match self.mode {
            Mode::Startup => {
                if batch_app_limited {
                    let cap = self.target_cwnd(self.cwnd_gain()).max(self.init_cwnd);
                    self.cwnd = self.cwnd.min(cap);
                } else {
                    self.cwnd = self.cwnd.saturating_add(bytes_acked).min(MAX_CWND);
                }
            }
            Mode::Drain | Mode::ProbeBw => {
                let mut target = self.target_cwnd(self.cwnd_gain());
                if let Some(hi) = self.inflight_hi {
                    target = target.min(hi.max(self.min_cwnd));
                }
                if self.cwnd < target {
                    self.cwnd = self.cwnd.saturating_add(bytes_acked).min(target);
                } else {
                    self.cwnd = target;
                }
            }
            Mode::ProbeRtt => {}
        }
        self.cwnd = self.cwnd.max(self.min_cwnd);
        if is_round_start {
            self.bytes_acked_in_round = 0;
            self.bytes_lost_in_round = 0;
            self.loss_events_in_round = 0;
        }
    }

    fn on_congestion_event(
        &mut self,
        _now: Instant,
        _sent: Instant,
        is_persistent_congestion: bool,
        lost_bytes: u64,
    ) {
        // BBR 不因偶发随机丢包削减 cwnd；仅在持续拥塞或整轮丢包率过高时退出 Startup / 温和收敛
        if is_persistent_congestion {
            self.cwnd = self.min_cwnd;
            self.mode = Mode::Startup;
            self.pacing_gain = 2.885;
            self.is_at_full_bw = false;
            self.bw_at_last_round = 0;
            self.rounds_without_growth = 0;
            self.last_startup_check = None;
            self.max_bw.reset();
            self.bytes_acked_in_round = 0;
            self.bytes_lost_in_round = 0;
            self.loss_events_in_round = 0;
            self.inflight_hi = None;
            self.inflight_hi_stamp = None;
            return;
        }

        self.bytes_lost_in_round = self.bytes_lost_in_round.saturating_add(lost_bytes);
        self.loss_events_in_round = self.loss_events_in_round.saturating_add(1);
    }

    fn on_mtu_update(&mut self, new_mtu: u16) {
        self.current_mtu = u64::from(new_mtu).max(512);
        self.min_cwnd = MIN_CWND_PACKETS * self.current_mtu;
        self.init_cwnd = INITIAL_CWND_PACKETS * self.current_mtu;
        self.cwnd = self.cwnd.max(self.min_cwnd);
    }

    fn window(&self) -> u64 {
        if self.mode == Mode::ProbeRtt {
            return self.target_cwnd(0.75).max(self.min_cwnd);
        }
        self.cwnd
    }

    fn metrics(&self) -> ControllerMetrics {
        let pacing_bps = (self.max_bw.get() as f64 * f64::from(self.pacing_gain) * 8.0) as u64;
        let mut m = ControllerMetrics::default();
        m.congestion_window = self.window();
        m.pacing_rate = (pacing_bps > 0).then_some(pacing_bps);
        m
    }

    fn clone_box(&self) -> Box<dyn Controller> {
        Box::new(self.clone())
    }

    fn initial_window(&self) -> u64 {
        INITIAL_CWND_PACKETS * BASE_MTU
    }

    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}

#[cfg(all(test, feature = "client"))]
mod tests {
    use super::*;

    #[test]
    fn delivery_sampler_measures_full_bandwidth_on_two_packet_acks() {
        let mut sampler = DeliverySampler::default();
        let mut filter = RoundMaxFilter::default();
        let t0 = Instant::now();
        let min_rtt = Duration::from_millis(30);

        // 模拟公网 QUIC 每 2 包（2,400 B）发一次独立时间戳的 ACK，每 0.25 ms 到达一次（9.6 MB/s = 76.8 Mbps）
        let mut now = t0;
        for step in 0..400u64 {
            now += Duration::from_micros(250);
            sampler.record(now, 2_400);
            let round = step / 120;
            sampler.sample(now, min_rtt, round, false, &mut filter);
        }

        let est_bits_per_sec = filter.get() * 8;
        assert!(
            est_bits_per_sec >= 60_000_000,
            "expected RTT-window sampler >= 60 Mbps on 2-pkt ACKs, got {} Mbps",
            est_bits_per_sec as f64 / 1_000_000.0
        );
    }

    #[tokio::test]
    async fn batched_bbr_sustains_high_throughput_over_20ms_rtt() {
        let (client, server, _relay) =
            crate::tests::lossy_quic_pair(0.0, Duration::from_millis(10)).await;
        const SIZE: usize = 12 * 1024 * 1024;
        let recv_task = tokio::spawn(async move {
            let mut recv = server.accept_uni().await.unwrap();
            let data = recv.read_to_end(SIZE + 1024).await.unwrap();
            data.len()
        });

        let started = Instant::now();
        let mut send = client.open_uni().await.unwrap();
        let chunk = vec![0xABu8; 64 * 1024];
        for _ in 0..(SIZE / chunk.len()) {
            send.write_all(&chunk).await.unwrap();
        }
        send.finish().unwrap();
        let got = recv_task.await.unwrap();
        let elapsed = started.elapsed();

        assert_eq!(got, SIZE);
        let bps = (SIZE as f64 * 8.0) / elapsed.as_secs_f64();
        let cwnd = client.stats().path.cwnd;
        assert!(
            bps > 50_000_000.0,
            "expected BBR throughput > 50 Mbps over 20ms RTT, got {:.2} Mbps in {elapsed:?} (cwnd={cwnd})",
            bps / 1_000_000.0
        );
    }

    #[tokio::test]
    async fn bbr_sustains_high_throughput_over_40ms_rtt_with_1pct_loss() {
        let (client, server, _relay) =
            crate::tests::lossy_quic_pair(0.01, Duration::from_millis(20)).await;
        const SIZE: usize = 8 * 1024 * 1024;
        let recv_task = tokio::spawn(async move {
            let mut recv = server.accept_uni().await.unwrap();
            let data = recv.read_to_end(SIZE + 1024).await.unwrap();
            data.len()
        });

        let started = Instant::now();
        let mut send = client.open_uni().await.unwrap();
        let chunk = vec![0xCDu8; 64 * 1024];
        for _ in 0..(SIZE / chunk.len()) {
            send.write_all(&chunk).await.unwrap();
        }
        send.finish().unwrap();
        let got = recv_task.await.unwrap();
        let elapsed = started.elapsed();

        assert_eq!(got, SIZE);
        let bps = (SIZE as f64 * 8.0) / elapsed.as_secs_f64();
        let cwnd = client.stats().path.cwnd;
        assert!(
            bps > 20_000_000.0,
            "expected BBR throughput > 20 Mbps over 40ms RTT with 1% loss, got {:.2} Mbps in {elapsed:?} (cwnd={cwnd})",
            bps / 1_000_000.0
        );
    }

    #[test]
    fn bbr_does_not_spiral_down_on_wifi_jitter() {
        let t0 = Instant::now();
        let mut ctrl = BbrController {
            current_mtu: 1200,
            init_cwnd: 200 * 1200,
            min_cwnd: MIN_CWND_PACKETS * 1200,
            cwnd: 200 * 1200,
            mode: Mode::ProbeBw,
            max_bw: RoundMaxFilter::default(),
            sampler: DeliverySampler::default(),
            min_rtt: Duration::from_millis(2),
            srtt: Duration::from_millis(15),
            min_rtt_stamp: t0,
            probe_rtt_last: t0,
            probe_rtt_entered_at: None,
            probe_rtt_done_at: None,
            drain_entered_at: None,
            cycle_idx: 2,
            last_cycle_start: Some(t0),
            pacing_gain: 1.0,
            max_sent_pkt: 1000,
            max_acked_pkt: 1000,
            round_end_pkt: 1000,
            round_count: 5,
            is_at_full_bw: true,
            bw_at_last_round: 20_000_000,
            rounds_without_growth: 0,
            last_startup_check: None,
            bytes_acked_this_batch: 0,
            batch_app_limited: true,
            bytes_acked_in_round: 0,
            bytes_lost_in_round: 0,
            loss_events_in_round: 0,
            inflight_hi: None,
            inflight_hi_stamp: None,
        };
        ctrl.max_bw.update_max(5, 20_000_000);
        let target = ctrl.target_cwnd(2.0);
        assert!(
            target >= 100 * 1024,
            "expected target_cwnd >= 100 KB under Wi-Fi jitter (min_rtt=2ms, srtt=15ms), got {target}"
        );
        ctrl.on_end_acks(t0 + Duration::from_millis(5), target, false, Some(1001));
        assert!(
            ctrl.window() >= 100 * 1024,
            "expected window >= 100 KB after ProbeBw tick, got {}",
            ctrl.window()
        );
    }

    #[tokio::test]
    async fn bbr_recovers_full_speed_after_idle_browsing() {
        let (client, server, _relay) =
            crate::tests::lossy_quic_pair(0.0, Duration::from_millis(10)).await;

        let recv_task = tokio::spawn(async move {
            // 先收几条间隔 100ms 的小消息（模拟目录浏览空闲期）
            for _ in 0..3 {
                let mut r = server.accept_uni().await.unwrap();
                let _ = r.read_to_end(1024).await.unwrap();
            }
            let mut bulk = server.accept_uni().await.unwrap();
            bulk.read_to_end(10 * 1024 * 1024 + 1024).await.unwrap().len()
        });

        for _ in 0..3 {
            let mut s = client.open_uni().await.unwrap();
            s.write_all(b"list-dir").await.unwrap();
            s.finish().unwrap();
            tokio::time::sleep(Duration::from_millis(110)).await;
        }

        const SIZE: usize = 10 * 1024 * 1024;
        let started = Instant::now();
        let mut send = client.open_uni().await.unwrap();
        let chunk = vec![0xEFu8; 64 * 1024];
        for _ in 0..(SIZE / chunk.len()) {
            send.write_all(&chunk).await.unwrap();
        }
        send.finish().unwrap();
        let got = recv_task.await.unwrap();
        let elapsed = started.elapsed();

        assert_eq!(got, SIZE);
        let bps = (SIZE as f64 * 8.0) / elapsed.as_secs_f64();
        assert!(
            bps > 50_000_000.0,
            "expected > 50 Mbps after idle browsing, got {:.2} Mbps in {elapsed:?}",
            bps / 1_000_000.0
        );
    }

    #[test]
    fn bbr_caps_cwnd_in_startup_when_app_limited() {
        let t0 = Instant::now();
        let mut ctrl = *Arc::new(BatchedBbrConfig::default())
            .build(t0, 1452)
            .into_any()
            .downcast::<BbrController>()
            .ok()
            .unwrap();
        let rtt = Duration::from_millis(22);

        for step in 1..=10_000u64 {
            let now = t0 + Duration::from_millis(step);
            ctrl.on_sent(now, 1500, step);
            ctrl.record_ack(now, 1500, true, rtt, rtt);
            ctrl.on_end_acks(now, 32_768, true, Some(step));
        }

        assert!(
            ctrl.window() < 1024 * 1024,
            "expected Startup cwnd bounded < 1 MiB under app-limited 1.5 MB/s ACKs, got {}",
            ctrl.window()
        );
    }

    #[test]
    fn bbr_exits_startup_and_reduces_cwnd_on_heavy_loss() {
        let t0 = Instant::now();
        let mut ctrl = *Arc::new(BatchedBbrConfig::default())
            .build(t0, 1452)
            .into_any()
            .downcast::<BbrController>()
            .ok()
            .unwrap();
        let rtt = Duration::from_millis(22);

        // 先喂 30 ms 非 app_limited 确认建立 max_bw 与本轮已确认字节
        for step in 1..=30u64 {
            let now = t0 + Duration::from_millis(step);
            ctrl.on_sent(now, 1452, step);
            ctrl.record_ack(now, 1452, false, rtt, rtt);
            ctrl.on_end_acks(now, 40_000, false, Some(step));
        }
        assert_eq!(ctrl.mode, Mode::Startup);

        // 在同一轮内连续发生 4 次丢包事件，整轮结束时丢包率 > 8% 且 >= 6 包
        let loss_at = t0 + Duration::from_millis(31);
        for _ in 0..4 {
            ctrl.on_congestion_event(loss_at, t0, false, 1452 * 3);
        }
        ctrl.on_sent(loss_at, 1452, 100);
        ctrl.record_ack(loss_at, 1452, false, rtt, rtt);
        ctrl.on_end_acks(loss_at, 120_000, false, Some(100));
        assert_eq!(ctrl.mode, Mode::Drain);
        assert!(ctrl.is_at_full_bw);
        assert!(ctrl.inflight_hi.is_some());

        // ProbeBw 下遭遇 >8% 整轮丢包也应温和削减 cwnd 并退出 >1.0 的探测增益相位
        let mut t = t0 + Duration::from_millis(100);
        ctrl.enter_probe_bw(t);
        ctrl.cwnd = 600_000;
        ctrl.bytes_acked_in_round = 30_000;
        ctrl.bytes_lost_in_round = 0;
        ctrl.loss_events_in_round = 0;
        let before = ctrl.cwnd;
        t += Duration::from_millis(5);
        for _ in 0..4 {
            ctrl.on_congestion_event(t, t0, false, 1452 * 2);
        }
        ctrl.on_sent(t, 1452, 200);
        ctrl.record_ack(t, 1452, false, rtt, rtt);
        ctrl.on_end_acks(t, 600_000, false, Some(200));
        assert!(ctrl.cwnd < before, "expected cwnd reduction in ProbeBw");
        assert!(ctrl.pacing_gain < 1.0);
        let hi = ctrl.inflight_hi.expect("inflight_hi set on ProbeBw loss");
        ctrl.on_end_acks(t + Duration::from_millis(5), 600_000, false, Some(201));
        assert!(
            ctrl.window() <= hi,
            "expected window ({}) to stay bounded by inflight_hi ({hi})",
            ctrl.window()
        );
    }
}
