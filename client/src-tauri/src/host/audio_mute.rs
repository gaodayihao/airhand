//! 被控端自动静音与条件恢复音量（Task 4 将实现 WASAPI IAudioEndpointVolume 逻辑）。

/// 远程控制结束时执行条件音量恢复（Task 4 实现完整逻辑）。
pub fn on_remote_control_ended() {}

/// 进程退出收尾时执行条件音量恢复（Task 4 实现完整逻辑）。
pub fn shutdown() {}
