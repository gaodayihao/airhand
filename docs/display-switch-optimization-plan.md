# 切屏延迟与首帧模糊修复 — 实施文档

## 1. 背景与目标

### 现象
1. **切屏后首帧极糊，低帧率（4~6 fps）下长时间无法恢复**：网络良好（直连 UDP、RTT 16~45 ms、卡顿帧 0%）、分辨率正常（1920×1080），但切屏后文字模糊；如果当前屏帧率低，要数秒甚至更久才变清晰；滚动画面拉高帧率后会迅速恢复。
2. **切屏耗时 1~2 秒**：从安卓端点击切换显示器到新画面渲染出来等待过久。

### 量化验收目标
- **首帧清晰度**：切屏后第 1 帧不再出现双 IDR 导致的 VBV 爆表高 QP 糊屏；即便目标屏只有 0~6 fps，画面在 **≤ 350 ms** 内收敛至清晰文字。
- **切屏耗时**：
  - 首次切到未访问过的显示器：**≤ 400 ms**；
  - 来回切换已访问过的显示器（保活窗口内）：**≤ 150~250 ms**；
  - 双屏分辨率/方向不同时，**不触发二次编码器重建**。
- **回归要求**：不破坏现有单元测试（尤其是 `flow.rs` 的 `no_raise_without_evidence`、`pipeline.rs`、`mf.rs` 及 Android 单测），不影响非 Windows 平台编译。

---

## 2. 根因定位（已核实）

| 问题 | 根因 | 代码位置 |
|---|---|---|
| 首帧糊 + 切屏慢 | 每次切屏新建 `MfEncoder` 都会同步执行 **1 帧 IDR 冒烟 + 2 帧 LTR 探测**并丢弃，几毫秒后管线立刻强制编第 2 个 1080p IDR，导致低延迟码控 VBV 瞬间爆表、QP 飙升；同时 3 帧试编 + `MFTEnum2` 拖慢切屏 200~600 ms | `client/src-tauri/src/host/encoder/mf.rs:533-791` |
| 低帧率久不恢复 | 补画质定时器 `REFINE_AFTER = 200ms`，每次收到 `fresh` 帧都会重置 `refine_due = started + 200ms`；4~6 fps（间隔 167~250 ms）会持续饿死补画质，而硬件码控 VBV/QP 恢复按帧数推进，低帧率下需数秒 | `client/src-tauri/src/host/pipeline.rs:34-39`、`client/src-tauri/src/host/pipeline.rs:434-440` |
| 切屏串行卡顿 | `apply_view` 同步 `p.stop().await` 等待旧编码线程退出；`stop()` 未唤醒 `slot.wait_change(..., 40ms)`；退出时同步 `Drop` `MfEncoder`（`IMFShutdown::Shutdown` 常耗时 100~500 ms） | `client/src-tauri/src/host/session.rs:915-924`、`client/src-tauri/src/host/pipeline.rs:128-134`、`client/src-tauri/src/host/pipeline.rs:291`、`client/src-tauri/src/host/encoder/mf.rs:1094-1109` |
| 来回切屏重复冷启动 | `Subscription::drop` 在订阅数归零时立刻杀掉 DXGI 采集线程，切回旧屏需重做 `outputs()` + `D3D11CreateDevice` + `DuplicateOutput` | `client/src-tauri/src/host/capture/mod.rs:529-540`、`client/src-tauri/src/host/capture/dxgi.rs:573-644` |
| 异构双屏二次重建 | 安卓端 `selectDisplay` 只发切屏指令，等 host 用旧屏 `max_short` 建好编码器并回发 `Displays` 后，安卓才 `refreshSettings()` 下发新 `max_short`，触发编码器二次销毁重建 | `android/app/src/main/java/app/airhand/android/controller/RemoteSession.kt:634-640`、`android/app/src/main/java/app/airhand/android/controller/RemoteSession.kt:985-988` |

---

## 3. 架构约束与不可破坏的不变量（Guardrails）

接手实施的工程师/Agent **必须遵守**以下边界，不得随意越界改动：

1. **帧序号严禁交错**：`Pipeline::stop()` 返回时，旧编码线程必须已保证**不再向 `video: mpsc::Sender<Bytes>` 发送任何帧**（也不再调用 `ctrl.flow.sent_frame`），才能启动新 `Pipeline`。异步释放只能针对 `Encoder` / `last_frame` 的析构，不能让旧编码循环继续跑。
2. **不跨采集设备共享 `ID3D11Device`**：每个 `DxgiCapturer` 保持独立 `D3dSource`，避免单屏驱动重置/TDR 牵连其他屏，也不引入复杂的跨线程 `ID3D11DeviceContext` 锁竞争。
3. **保留 `flow.rs` 现有不变量**：不得破坏 `crates/airhand-link/src/flow.rs` 中 `no_raise_without_evidence` 单元测试（静止低流量下不能无依据盲目拉高码率）；低帧率清晰度恢复通过**关键帧后短周期补画质**解决，不魔改拥塞控制基础假设。
4. **保留硬件失败回退链路**：`MfEncoder` 缓存命中后如果 `open` 或编码失败，必须自动失效该缓存项，确保 `pipeline.rs` 原有的 `gpu_failures` / `hw_failures` 降级到内存编码或 OpenH264 机制仍然完整生效。
5. **跨平台隔离**：Windows MFT 改动严格位于 `#[cfg(windows)]`（`mf.rs`），`pipeline.rs` / `capture/mod.rs` 改动需保证 Windows / macOS / Linux 编译无告警。

---

## 4. 分模块详细改造方案

### 模块 1：缓存 MFT 探测结果，消除切屏双 IDR 与重复试编（核心，同时修糊 + 慢）

**目标文件**：`client/src-tauri/src/host/encoder/mf.rs`

#### 1.1 进程级探测缓存设计
在 `mf.rs` 中新增进程级只读/可失效缓存：
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ProbeKey {
    luid: Option<u64>,
    codec: Codec,
    gpu: bool,
}

#[derive(Debug, Clone)]
struct ProbeResult {
    /// 首次探测成功的硬件编码器友好名（用于同卡多 MFT 时优先选中）
    name: String,
    /// 实测通过的长期参考帧槽位数
    ltr_slots: u8,
}

static PROBE_CACHE: LazyLock<Mutex<HashMap<ProbeKey, ProbeResult>>> =
    LazyLock::new(Default::default);
```

#### 1.2 `open_any` / `open_first` / `open` 改造
1. 构造 `key = ProbeKey { luid: gpu.map(|g| g.d3d().luid()), codec, gpu: gpu.is_some() }`。
2. 查询 `PROBE_CACHE`：
   - **命中缓存 (`Some(cached)`)**：
     - 在 `encoders` 列表中，将 `friendly_name(&a) == cached.name` 的项排到最前（仍保留其余项作兜底）；
     - 打开匹配的 MFT 时传 `skip_probe = true`、`cached_ltr = Some(cached.ltr_slots)`：
       - `CODECAPI_AVEncVideoLTRBufferControl` 仅当 `cached.ltr_slots > 0` 时设置；
       - **完全跳过** `client/src-tauri/src/host/encoder/mf.rs:739-791` 的 1 帧 IDR 冒烟测试和 2 帧 LTR 探测；
       - 这样**发给控制端的第 1 帧就是编码器编出的第 1 帧**，VBV 完全干净，且省去 3 次同步硬编。
     - 若缓存命中的该 MFT 在 `open` 阶段失败，**移除该 `ProbeKey` 缓存**并回退到正常带探测的遍历流程。
   - **未命中缓存 (`None`)**：
     - 按原有逻辑执行冒烟测试 + LTR 探测；
     - 成功后写入 `PROBE_CACHE.insert(key, ProbeResult { name, ltr_slots: enc.ltr_slots })`；
     - **冷启动首帧 VBV 清理**：探测完成后（仅进程内该 `(luid, codec, gpu)` 首次发生），对 `enc.transform` 执行 flush 重置：
       ```rust
       let _ = transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
       let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
       let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
       let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
       enc.need_input = 0;
       enc.have_output = 0;
       enc.epoch = Instant::now();
       ```
       *(注意：若异步 MFT flush 后需要重新等 `METransformNeedInput`，`submit()` 已有 `while self.need_input == 0 { self.pump(deadline)?; }`，天然兼容；但需实机/单测验证 `MFTEnum` 硬件 MFT 在 flush 后是否正常输出。如果某驱动 flush 后异常，更稳妥的冷启动方案是在探测成功后仅对**未探测过的冷启动**做一次 `drop` 再用刚写入的缓存 `open(..., skip_probe = true)` —— 因为冷启动只发生一次，多花一次极快的 `open` 换取 100% 干净的 VBV，且不依赖各家驱动对 `FLUSH` 重置 RC 的实现差异。**推荐直接采用「冷启动探测完毕写入缓存，不做额外 flush 冒险，或在 `submit` 首帧失败时失效缓存」——具体建议：冷启动后用缓存重开一次或仅在切屏命中缓存时零污染，按单元测试结果二选一，推荐在 `mf.rs` 加单测验证后定型**。)*
3. **运行期缓存失效**：
   - 在 `MfEncoder` 上记录 `probe_key: ProbeKey` 和 `encoded_ok: bool`。
   - 若 `encode` / `encode_gpu` 在 `encoded_ok == false`（首帧）时返回 `Err`，从 `PROBE_CACHE` 中移除 `self.probe_key`，防止坏缓存导致后续一直跳过探测。

#### 1.3 注意事项
- `probe_adapter`（`client/src-tauri/src/host/encoder/mf.rs:131`）用于虚拟显示器选卡，**必须始终执行真实冒烟测试**（不走缓存跳过），避免误判驱动支持情况。

---

### 模块 2：修复低帧率（4~6 fps）下补画质被饿死的问题

**目标文件**：`client/src-tauri/src/host/pipeline.rs`

#### 2.1 状态设计
保留原有静止补画质常量（`REFINE_FRAMES = 8`、`REFINE_AFTER = 200ms`、`REFINE_DONE_BYTES = 512`），新增**关键帧后快速收敛阶段（Post-Keyframe Refine）**：
```rust
/// 关键帧后快速补画质的最大帧数（让低延迟码控在低帧率下也能迅速排空 VBV、补齐文字残差）
const KEY_REFINE_FRAMES: u8 = 6;
/// 关键帧后补画质的间隔：比 200ms 短得多，但大于 30fps 的帧间隔（33ms），
/// 从而在 0~15 fps 时主动补帧，在 30~60 fps 滚动/动画时不与新画面抢编码器
const KEY_REFINE_INTERVAL: Duration = Duration::from_millis(45);
```

在 `run()` 中新增状态：
- `let mut key_refine_left: u8 = 0;`

#### 2.2 状态转移规则
1. **触发与递减**（替换原 `client/src-tauri/src/host/pipeline.rs:434-440`）：
   - 当本帧是关键帧（`force` 或编码返回的 `ef.key`）：
     - `key_refine_left = KEY_REFINE_FRAMES;`
     - `refine_left = REFINE_FRAMES;`
     - `refine_due = started + KEY_REFINE_INTERVAL;`
   - 当本帧是普通新画面（`fresh && !force`）：
     - 如果 `key_refine_left > 0`：
       - 说明正处于关键帧后快速收敛窗口，新画面本身也在推进码控与残差收敛：
       - `key_refine_left -= 1;`
       - `refine_left = REFINE_FRAMES;`
       - `refine_due = started + if key_refine_left > 0 { KEY_REFINE_INTERVAL } else { REFINE_AFTER };`
     - 否则（常规非关键帧阶段）：
       - 保持原逻辑：`refine_left = REFINE_FRAMES; refine_due = started + REFINE_AFTER;`
   - 当本帧是补画质帧（`!fresh && !force`）：
     - `key_refine_left = key_refine_left.saturating_sub(1);`
     - `refine_left = refine_left.saturating_sub(1);`
     - 若 `key_refine_left > 0`，`refine_due = started + KEY_REFINE_INTERVAL;`（避免一次连发挤爆单帧间隔，仍受 `pacer` 与 `flow` 在途窗口节流）。
2. **提前收敛终止**（`client/src-tauri/src/host/pipeline.rs:467-469`）：
   - 当 `!fresh && !force && len < REFINE_DONE_BYTES` 时，同时清零 `refine_left = 0` 和 `key_refine_left = 0`。
3. **等待超时计算**（`client/src-tauri/src/host/pipeline.rs:283-289`）：
   - 保持 `refine_left > 0` 时按 `refine_due.saturating_duration_since(Instant::now()).clamp(1ms, 40ms)` 等待（已覆盖 `45ms` 调度精度）。

#### 2.3 效果推演
- **0~6 fps（静态/低帧率切屏）**：t=0 ms 发 IDR，随后每 45 ms 补一帧，**约 250~300 ms 内完成 6 帧收敛**，且不会因为 6 fps 的光标闪烁被无限推迟。
- **30~60 fps（滚动/视频播放）**：每 16~33 ms 就有 `fresh` 帧到达，始终早于 45 ms，6 帧后 `key_refine_left` 自然归零，**0 额外开销**。

---

### 模块 3：旧编码管线瞬时停止 + 硬件编码器异步释放

**目标文件**：
- `client/src-tauri/src/host/capture/mod.rs`
- `client/src-tauri/src/host/pipeline.rs`

#### 3.1 `Pipeline::stop()` 立即唤醒 `FrameSlot`
1. 在 `capture/mod.rs` 的 `FrameSlot` 上增加：
   ```rust
   /// 外部需要打断 wait_change（如编码管线停止）时唤醒所有等待者
   pub fn wake(&self) {
       let _guard = self.state.lock().unwrap();
       self.cv.notify_all();
   }
   ```
   *(加锁再 `notify_all` 避免经典的 lost-wakeup 竞态)*
2. 在 `FrameSlot::wait_change` 中增加 `stop: &AtomicBool` 参数（或提供一个 `wait_change_until_stop`）：
   - `wait_timeout_while` 谓词改为：
     `!stop.load(Ordering::Acquire) && s.seq_of(drawn) <= frame_after && s.cursor.seq <= cursor_after`
3. 在 `pipeline.rs` 的 `Ctrl` 中保存当前订阅的 `slot` 引用（如 `active_slot: Mutex<Option<Arc<FrameSlot>>>` 或 `Subscription::slot_arc()`），`Pipeline::stop()` 和 `Drop` 中：
   - 设置 `self.ctrl.stop.store(true, Ordering::Release);`
   - 调用 `self.ctrl.flow.wake();`
   - 调用 `if let Some(slot) = self.ctrl.active_slot.lock().unwrap().as_ref() { slot.wake(); }`
   - 消除旧线程在静止画面下白等最多 `40 ms` 的延迟。

#### 3.2 后台异步析构硬件编码器
1. 在 `pipeline.rs` 的 `drop_encoder(enc: &mut Option<Encoder>)` 或 `run()` 退出清理处：
   - 新增 `drop_encoder_async(enc: &mut Option<Encoder>, keep_alive: Option<Arc<Frame>>)`：
     ```rust
     fn drop_encoder_async(enc: &mut Option<Encoder>, last_frame: &mut Option<Arc<Frame>>) {
         let Some(e) = enc.take() else { return };
         // 若编码器引用了 GPU 设备，随最后帧一并移交后台线程释放，确保析构顺序安全
         let frame = last_frame.take();
         let _ = std::thread::Builder::new()
             .name("airhand-encoder-drop".into())
             .spawn(move || {
                 let started = Instant::now();
                 drop(e);
                 drop(frame);
                 let took = started.elapsed();
                 if took > Duration::from_millis(500) {
                     warn!(took_ms = took.as_millis() as u64, "closing the encoder took long");
                 }
             });
     }
     ```
   - 在 `run()` 的 `while` 循环退出之后（线程 `join` 返回前），调用 `drop_encoder_async(&mut enc, &mut last_frame)`。
   - **安全性**：此时编码线程已完全退出循环，不再往 `video` 发送任何数据，满足帧序号不交错的不变量；而耗时的 `IMFShutdown::Shutdown`（100~500 ms）不再阻塞 `apply_view` 启动新屏！
   - *(注意：`Encoder` 需确认满足 `Send`；若 `MfEncoder` 内部的 COM 指针目前未标 `Send`，需在 `mf.rs` 确认 `unsafe impl Send for MfEncoder {}` 并确保 `Drop` 线程内先调 `CoInitializeEx(None, COINIT_MULTITHREADED)`，因为 MFT 创建于 MTA 线程，销毁线程也应处于 MTA。)*

---

### 模块 4：DXGI 采集退订空闲保活（消除来回切屏冷启动）

**目标文件**：`client/src-tauri/src/host/capture/mod.rs`

#### 4.1 保活机制设计
```rust
/// 最后一个订阅者退订后，采集器空闲保活时间（用于多屏高频切换复用）
const CAPTURE_IDLE_GRACE: Duration = Duration::from_secs(10);
```

1. 在 `CaptureShared` 中新增：
   - `idle_cv: Condvar`（与 `subs: Mutex<SubsState>` 配合，其中 `SubsState { map: HashMap<u64, Want>, empty_since: Option<Instant> }`）。
2. **`Subscription::drop`**：
   - 仅从 `subs.map` 移除 `self.id`；
   - 若 `subs.map.is_empty()`：记录 `subs.empty_since = Some(Instant::now())`，并 `idle_cv.notify_all()`；**不再**立即设置 `stop = true` 或从 `HUB` 移除！
   - **例外**：`Source::Window` 或 `Source::Wayland`（门户授权）可选择保持立即停止，仅对 `Source::Display`（尤其是 Windows DXGI）启用保活，避免窗口关闭或 Wayland 共享图标残留。
3. **`Source::subscribe`**：
   - 命中 `HUB` 且 `!shared.stop.load(Ordering::Acquire)` 时：
     - 插入新订阅者 `id`，将 `subs.empty_since = None`，并 `idle_cv.notify_all()` 立即唤醒空闲中的采集线程。
4. **`capture_loop` 空闲与唤醒处理**：
   - 每轮循环开头检查 `subs`：
     - 若 `subs.map.is_empty()`：
       - **不调用 `c.next()`**（零 CPU / 零 GPU 拷贝）；
       - 用 `idle_cv.wait_timeout` 等待剩余保活时间；
       - 若超过 `CAPTURE_IDLE_GRACE` 仍为空：按固定锁顺序（**先 `HUB` 再 `subs`，与 `subscribe` 完全一致，严禁死锁！**）二次确认 `subs.map.is_empty()`，然后 `shared.stop.store(true, Ordering::Release)` 并 `hub.remove(&shared.key)`，退出线程。
     - 若刚从空闲被新订阅者唤醒：
       - 重置 `pacer = Pacer::new(fps)`；
       - 立刻执行一次 `c.next(Duration::from_millis(16), ...)` 获取保活期间累积的最新画面并发布到 `slot`，保证切回来不先闪现旧帧，同时若画面确实没变，`slot` 中已有的最近帧也能立即可用。

---

### 模块 5：安卓端切屏前预同步目标屏 `max_short`（消除异构双屏二次重建）

**目标文件**：`android/app/src/main/java/app/airhand/android/controller/RemoteSession.kt`

#### 5.1 改动点
1. 将 `decodableMaxShort(q: Quality)`（`RemoteSession.kt:815-830`）和 `currentSettings()` 重构为可指定目标屏幕索引：
   ```kotlin
   private fun currentSettings(displayIndex: Int = currentDisplay.value, ignoreFrameLimit: Boolean = false): Quality {
       val q = quality.value.let { it.copy(maxShort = decodableMaxShort(it, displayIndex, ignoreFrameLimit)) }
       return if (background) q.copy(fps = minOf(q.fps, BACKGROUND_FPS)) else q
   }
   ```
2. 在 `selectDisplay(index: Int)`（`RemoteSession.kt:985-988`）中：
   ```kotlin
   fun selectDisplay(index: Int) {
       if (extension != null) return
       frameLimit = null
       val next = currentSettings(displayIndex = index, ignoreFrameLimit = true)
       if (next != sentSettings) {
           sentSettings = next
           command { Commands.settings(it, next) }
       }
       command { Commands.display(it, index) }
   }
   ```
3. **效果**：控制通道有序传输，被控端先处理 `Request::Settings` 更新 `self.settings`，紧接着处理 `Request::View` 启动新屏管线时直接就是正确的 `max_short`；随后安卓收到 `"displays"` 触发 `refreshSettings()` 时 `currentSettings() == sentSettings`，不再重复下发，彻底消除二次编码器重建。

---

## 5. 推荐实施顺序

1. **Step 1（模块 1 — `mf.rs`）**：实现 `PROBE_CACHE` 与缓存失效逻辑，补全单元测试。
2. **Step 2（模块 2 — `pipeline.rs`）**：实现 `KEY_REFINE_FRAMES` / `KEY_REFINE_INTERVAL` 低帧率收敛策略，补全单元测试。
3. **Step 3（模块 3 — `capture/mod.rs` + `pipeline.rs`）**：实现 `FrameSlot::wake` + `stop` 打断等待 + `drop_encoder_async` 后台释放，验证 MTA `Send` 安全性。
4. **Step 4（模块 4 — `capture/mod.rs`）**：实现 `Source::Display` 10s 空闲保活与严格锁顺序（`HUB` → `subs`），补全保活复用与超时退出单元测试。
5. **Step 5（模块 5 — `RemoteSession.kt`）**：切屏前预同步 `max_short`，补全/运行 Android 单元测试。

---

## 6. 验证与测试清单

### 自动化测试
```powershell
# 1. 核心链路 & 码控回归（确保 no_raise_without_evidence 等全部通过）
cargo test -p airhand-link

# 2. Windows 桌面端 Host（编码器、管线、采集模块测试）
cargo test --manifest-path client/src-tauri/Cargo.toml --lib host::

# 3. Android 单元测试
cd android && .\gradlew testDebugUnitTest
```

### 新增单元测试要求（实施方必补）
1. `mf.rs`：验证同 `(luid, codec, gpu)` 第二次 `MfEncoder::new` 命中缓存且跳过试编、失败时缓存自动失效。
2. `pipeline.rs`：
   - 验证 `Pipeline::stop()` 在 `FrameSlot` 无新帧时能在 `< 10 ms` 内唤醒退出（而非等满 `40 ms`）；
   - 验证关键帧后在 5 fps 模拟输入下仍能按 `KEY_REFINE_INTERVAL` 触发补画质帧。
3. `capture/mod.rs`：
   - 验证 `Subscription` drop 后在保活期内重新 `subscribe` 复用了同一个 `CaptureShared`；
   - 验证超过保活期后采集线程自动清理并从 `HUB` 移除（无线程泄漏）。

### 实机手测验收（Android 控制 Windows 双屏）
1. **首帧清晰度测试**：在副屏打开高密度文字页面（如浏览器文档/IDE），保持副屏帧率 4~6 fps，从主屏切到副屏，**不滚动页面**，观察文字应在 **0.3 秒内** 清晰可读。
2. **切屏速度测试**：
   - 查看被控端日志中 `"showing displays"` 到新管线 `"encoder created"` 及首帧发出的耗时：
     - 首次切屏总耗时较改造前明显缩短（无 3 帧试编、不阻塞等旧 MFT 销毁）；
     - 10 秒内主副屏来回切换，日志不应重复出现 `"capture started"`，体感接近瞬切。
3. **异构双屏测试**（如主屏 4K / 副屏 1080p 或横竖屏）：切屏时日志中 `"encoder created"` 只出现 **1 次**，不再连续创建 2 次。
4. **回退与异常测试**：高负载/连续快速切屏 20 次无崩溃、无画面花屏、无帧序号错乱、无后台线程堆积。

---

## 7. 风险点与 Re-plan 触发条件

执行过程中如果遇到以下情况，应暂停并重新评估方案：
1. **COM 线程模型问题**：如果某品牌显卡驱动（Intel/AMD/NVIDIA）在独立后台线程 `Drop` `MfEncoder` 触发死锁或访问违例（即使后台线程已 `CoInitializeEx(COINIT_MULTITHREADED)`），需改为专用常驻 MTA 清理线程，或仅异步释放 `IMFActivate` 并记录驱动日志。
2. **冷启动 VBV 残留**：如果进程首次连接（缓存未命中）时仅靠 `KEY_REFINE_FRAMES` 仍觉首帧偏糊，则在冷启动探测写入缓存后增加「丢弃探测实例、用缓存重开干净实例」。
3. **DXGI 桌面切换（UAC/锁屏）与保活冲突**：保活期间如果发生 UAC/锁屏，`capture_loop` 唤醒后第一次 `AcquireNextFrame` 会返回 `DXGI_ERROR_ACCESS_LOST`，现有 `Err` 分支（`client/src-tauri/src/host/capture/mod.rs:696-710`）会自动重建 `cap = None`，无需特殊处理，但需手测确认唤醒后不会卡死。
