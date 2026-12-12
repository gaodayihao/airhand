//! 批量聚合版 BBR 拥塞控制器（修复 `quinn-proto 0.11` 单包 ACK 估算限速缺陷）。
//!
//! `quinn-proto` 的 `Connection` 在处理一个 ACK 帧时，会以相同的 `now` 时间戳逐包调用
//! `Controller::on_ack`（并在同一次发送突发里以相同的 `now` 逐包调用 `on_sent`）。
//! 原生 `Bbr` 内部的 `BandwidthEstimation` 每次只计算“单包字节数 / (now - prev_acked_time)”：
//! 第 1 个包只能按 ~1200 B 除以完整 ACK 间隔估算（在常见 1 ms 间隔下被锁死在 ~1.2 MB/s），
//! 同一批的其余包 `dt == 0` 全部记为 0，导致退出 Startup 后 `cwnd` 与 `pacing_rate` 被严重低估。
//!
//! [`BatchedBbrConfig`] 将同一时间戳批次内的 `on_sent` 与 `on_ack` 合并后再转发给原生 `Bbr`，
//! 既保留 BBR 对随机丢包的强抗性（保障视频流畅），又能正确跑满高带宽文件传输。

use std::any::Any;
use std::sync::Arc;
use std::time::Instant;

use quinn::congestion::{BbrConfig, Controller, ControllerFactory, ControllerMetrics};
use quinn_proto::RttEstimator;

/// 基于 [`BbrConfig`] 的批量聚合版 BBR 拥塞控制器工厂
#[derive(Debug, Default, Clone)]
pub struct BatchedBbrConfig(pub BbrConfig);

impl ControllerFactory for BatchedBbrConfig {
    fn build(self: Arc<Self>, now: Instant, current_mtu: u16) -> Box<dyn Controller> {
        let inner = Arc::new(self.0.clone()).build(now, current_mtu);
        Box::new(BatchedBbr {
            inner,
            pending_sent: None,
            pending_ack: None,
        })
    }
}

#[derive(Clone, Copy)]
struct PendingSent {
    now: Instant,
    bytes: u64,
    last_packet_number: u64,
}

#[derive(Clone)]
struct PendingAck {
    now: Instant,
    sent: Instant,
    bytes: u64,
    app_limited: bool,
    rtt: RttEstimator,
}

struct BatchedBbr {
    inner: Box<dyn Controller>,
    pending_sent: Option<PendingSent>,
    pending_ack: Option<PendingAck>,
}

impl BatchedBbr {
    fn flush_sent(&mut self) {
        if let Some(p) = self.pending_sent.take() {
            self.inner.on_sent(p.now, p.bytes, p.last_packet_number);
        }
    }

    fn flush_ack(&mut self) {
        if let Some(p) = self.pending_ack.take() {
            self.inner
                .on_ack(p.now, p.sent, p.bytes, p.app_limited, &p.rtt);
        }
    }
}

impl Controller for BatchedBbr {
    fn on_sent(&mut self, now: Instant, bytes: u64, last_packet_number: u64) {
        match &mut self.pending_sent {
            Some(p) if p.now == now => {
                p.bytes = p.bytes.saturating_add(bytes);
                p.last_packet_number = last_packet_number;
            }
            _ => {
                self.flush_sent();
                self.pending_sent = Some(PendingSent {
                    now,
                    bytes,
                    last_packet_number,
                });
            }
        }
    }

    fn on_ack(
        &mut self,
        now: Instant,
        sent: Instant,
        bytes: u64,
        app_limited: bool,
        rtt: &RttEstimator,
    ) {
        self.flush_sent();
        match &mut self.pending_ack {
            Some(p) if p.now == now => {
                p.bytes = p.bytes.saturating_add(bytes);
                p.sent = sent;
                p.app_limited &= app_limited;
                p.rtt = *rtt;
            }
            _ => {
                self.flush_ack();
                self.pending_ack = Some(PendingAck {
                    now,
                    sent,
                    bytes,
                    app_limited,
                    rtt: *rtt,
                });
            }
        }
    }

    fn on_end_acks(
        &mut self,
        now: Instant,
        in_flight: u64,
        app_limited: bool,
        largest_packet_num_acked: Option<u64>,
    ) {
        self.flush_sent();
        self.flush_ack();
        self.inner
            .on_end_acks(now, in_flight, app_limited, largest_packet_num_acked);
    }

    fn on_congestion_event(
        &mut self,
        now: Instant,
        sent: Instant,
        is_persistent_congestion: bool,
        lost_bytes: u64,
    ) {
        self.flush_sent();
        self.flush_ack();
        self.inner
            .on_congestion_event(now, sent, is_persistent_congestion, lost_bytes);
    }

    fn on_mtu_update(&mut self, new_mtu: u16) {
        self.inner.on_mtu_update(new_mtu);
    }

    fn window(&self) -> u64 {
        self.inner.window()
    }

    fn metrics(&self) -> ControllerMetrics {
        self.inner.metrics()
    }

    fn clone_box(&self) -> Box<dyn Controller> {
        Box::new(Self {
            inner: self.inner.clone_box(),
            pending_sent: self.pending_sent,
            pending_ack: self.pending_ack.clone(),
        })
    }

    fn initial_window(&self) -> u64 {
        self.inner.initial_window()
    }

    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}

#[cfg(all(test, feature = "client"))]
mod tests {
    use std::time::{Duration, Instant};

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
            "expected batched BBR throughput > 50 Mbps over 20ms RTT, got {:.2} Mbps in {elapsed:?} (cwnd={cwnd})",
            bps / 1_000_000.0
        );
    }
}
