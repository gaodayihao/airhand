//! 当前 v10 格式的固定字节样例，覆盖握手、流头、CBOR 消息和媒体包头。
use airhand_proto::handshake::{
    Confirm, ControllerIntro, DeviceAction, ExtensionPosition, ExtensionResolution, HandshakeInit,
    HostVerdict, Pattern, Refusal, SessionMode,
};
use airhand_proto::media::VideoHeader;
use airhand_proto::minicbor::{Decode, Encode};
use airhand_proto::session::*;
use airhand_proto::signal::{ClientHello, ClientMsg, ServerHello};
use airhand_proto::terminal::{TermEvent, TermRequest};
use airhand_proto::{Role, SESSION_VERSION, SessionHeader, SessionLane, framing};

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn golden<T: Encode<()> + for<'b> Decode<'b, ()>>(value: T, expected: &str) {
    let wire = framing::to_vec(&value);
    assert_eq!(hex(&wire), expected);
    let decoded: T = framing::decode_known(&wire).unwrap();
    assert_eq!(framing::to_vec(&decoded), wire);
}

#[test]
fn signal_and_handshake_layout() {
    golden(
        ClientHello::new(Role::Host, "PC".into(), "W".into()),
        "840a006250436157",
    );
    golden(ServerHello::new(None), "810a");
    golden(ServerHello::new(Some(0)), "820a00");
    golden(
        ClientHello::new(Role::Observe, String::new(), String::new()),
        "840a026060",
    );
    golden(
        HostMsg::PathReport(PathReport {
            round: 1,
            state: PathState::RelayFaster,
            relay_us: Some(8_000),
            direct_us: Some(45_000),
        }),
        "82181881840105191f4019afc8",
    );
    golden(
        ClientMsg::Register {
            reclaim: None,
            keep: true,
            rekey: false,
        },
        "820183f6f5f4",
    );
    golden(
        ClientMsg::Connect {
            req_id: 7,
            code: 123456,
            resume: None,
            init: vec![1, 2],
        },
        "820284071a0001e240f6420102",
    );
    golden(
        ClientMsg::Rekey { secret: [7; 16] },
        "8204815007070707070707070707070707070707",
    );
    golden(
        HandshakeInit {
            pattern: Pattern::Known,
            pake: None,
            noise: vec![1, 2, 3],
        },
        "a200000243010203",
    );
    golden(
        ControllerIntro {
            version: SESSION_VERSION,
            name: "PC".into(),
            os: "W".into(),
            settings: QualitySettings::default(),
            audio: true,
            view: vec![],
            mode: SessionMode::Desktop,
            privacy_mode: PrivacyMode::Off,
            privacy_preset: String::new(),
            host_mute: false,
            restore_audio_on_end: false,
            lock_on_end: false,
            file_transfer: false,
            path_mode: PathMode::Auto,
            extension_position: None,
        },
        "8a01625043615785181e190fa0190438f500f580f6f40060",
    );
    // 终端会话：index 7 为 true，8..=9 为默认防窥字段
    golden(
        ControllerIntro {
            version: SESSION_VERSION,
            name: "PC".into(),
            os: "W".into(),
            settings: QualitySettings::default(),
            audio: false,
            view: vec![],
            mode: SessionMode::Terminal,
            privacy_mode: PrivacyMode::Off,
            privacy_preset: String::new(),
            host_mute: false,
            restore_audio_on_end: false,
            lock_on_end: false,
            file_transfer: false,
            path_mode: PathMode::Auto,
            extension_position: None,
        },
        "8a01625043615785181e190fa0190438f500f480f6f50060",
    );
    golden(
        ControllerIntro {
            version: SESSION_VERSION,
            name: "PC".into(),
            os: "W".into(),
            settings: QualitySettings::default(),
            audio: false,
            view: vec![],
            mode: SessionMode::Application,
            privacy_mode: PrivacyMode::Off,
            privacy_preset: String::new(),
            host_mute: false,
            restore_audio_on_end: false,
            lock_on_end: false,
            file_transfer: false,
            path_mode: PathMode::Auto,
            extension_position: None,
        },
        "8a01625043615785181e190fa0190438f500f480f6020060",
    );
    golden(
        ControllerIntro {
            version: SESSION_VERSION,
            name: "PC".into(),
            os: "W".into(),
            settings: QualitySettings::default(),
            audio: true,
            view: vec![],
            mode: SessionMode::ViewOnly,
            privacy_mode: PrivacyMode::Off,
            privacy_preset: String::new(),
            host_mute: false,
            restore_audio_on_end: false,
            lock_on_end: false,
            file_transfer: false,
            path_mode: PathMode::Auto,
            extension_position: None,
        },
        "8a01625043615785181e190fa0190438f500f580f6030060",
    );
    let mode = SessionMode::Extension(ExtensionResolution {
        width: 1080,
        height: 1920,
    });
    golden(mode, "8304190438190780");
    golden(
        ControllerIntro {
            version: SESSION_VERSION,
            name: "PC".into(),
            os: "W".into(),
            settings: QualitySettings::default(),
            audio: true,
            view: vec![],
            mode,
            privacy_mode: PrivacyMode::Off,
            privacy_preset: String::new(),
            host_mute: false,
            restore_audio_on_end: false,
            lock_on_end: false,
            file_transfer: false,
            path_mode: PathMode::Auto,
            extension_position: Some(ExtensionPosition::Left),
        },
        "9001625043615785181e190fa0190438f500f580f683041904381907800060f4f4f4f40001",
    );
    golden(
        SessionMode::DeviceAction(DeviceAction::LockScreen),
        "820500",
    );
    golden(SessionMode::DeviceAction(DeviceAction::Restart), "820501");
    golden(SessionMode::DeviceAction(DeviceAction::Shutdown), "820502");
    golden(SessionMode::DeviceAction(DeviceAction::PowerMenu), "820503");
    assert!(framing::decode_known::<SessionMode>(&[0x82, 5, 4]).is_err());
    assert!(framing::decode_known::<SessionMode>(&[0x83, 5, 0, 1]).is_err());
    // 防窥模式 + 安全配置：写满到 index 12
    golden(
        ControllerIntro {
            version: SESSION_VERSION,
            name: "PC".into(),
            os: "W".into(),
            settings: QualitySettings::default(),
            audio: true,
            view: vec![],
            mode: SessionMode::Desktop,
            privacy_mode: PrivacyMode::Overlay,
            privacy_preset: "black".into(),
            host_mute: true,
            restore_audio_on_end: true,
            lock_on_end: true,
            file_transfer: false,
            path_mode: PathMode::Auto,
            extension_position: None,
        },
        "8d01625043615785181e190fa0190438f500f580f6f40165626c61636bf5f5f5",
    );
    // 无画面文件传输会话：写满到 index 13
    golden(
        ControllerIntro {
            version: SESSION_VERSION,
            name: "PC".into(),
            os: "W".into(),
            settings: QualitySettings::default(),
            audio: false,
            view: vec![],
            mode: SessionMode::Desktop,
            privacy_mode: PrivacyMode::Off,
            privacy_preset: String::new(),
            host_mute: false,
            restore_audio_on_end: false,
            lock_on_end: false,
            file_transfer: true,
            path_mode: PathMode::Auto,
            extension_position: None,
        },
        "8e01625043615785181e190fa0190438f500f480f6f40060f4f4f4f5",
    );
    golden(
        HostVerdict {
            version: SESSION_VERSION,
            refused: None,
            host: None,
        },
        "8101",
    );
    golden(
        HostVerdict {
            version: SESSION_VERSION,
            refused: Some(Refusal::PairingRequired),
            host: None,
        },
        "820101",
    );
    golden(
        HostVerdict {
            version: SESSION_VERSION,
            refused: Some(Refusal::TerminalUnavailable),
            host: None,
        },
        "820102",
    );
    golden(
        HostVerdict {
            version: SESSION_VERSION,
            refused: Some(Refusal::ApplicationUnavailable),
            host: None,
        },
        "820103",
    );
    golden(
        HostVerdict {
            version: SESSION_VERSION,
            refused: Some(Refusal::FileTransferUnavailable),
            host: None,
        },
        "82011864",
    );
    golden(Confirm::default(), "a0");
}

#[test]
fn virtual_display_is_independent_of_stream_settings() {
    let settings = VirtualDisplaySettings {
        width: 1600,
        height: 2560,
        scale: 150,
        follow: true,
    };
    golden(
        ControllerMsg::VirtualDisplay(settings),
        "82138184190640190a001896f5",
    );
    golden(
        HostMsg::VirtualDisplay(Some(VirtualDisplayStatus {
            settings,
            state: VirtualDisplayState::Ready,
            width: 1600,
            height: 2560,
            scale: 150,
        })),
        "8217818584190640190a001896f502190640190a001896",
    );
    golden(HostMsg::VirtualDisplay(None), "821780");
    assert!(settings.valid());
    assert!(VirtualDisplaySettings::default().valid());
    assert!(
        !VirtualDisplaySettings {
            follow: true,
            ..Default::default()
        }
        .valid()
    );
    for (width, height, scale) in [
        (0, 400, 150),
        (8192, 4321, 150),
        (800, 400, 110),
        (u32::MAX, 640, 1),
    ] {
        assert!(
            !VirtualDisplaySettings {
                width,
                height,
                scale,
                ..settings
            }
            .valid()
        );
    }
}

#[test]
fn virtual_layout_is_bounded_and_separate_from_single_display_settings() {
    let monitor = |width, height| VirtualMonitor {
        settings: VirtualDisplaySettings {
            width,
            height,
            scale: 125,
            follow: false,
        },
        position: ExtensionPosition::Right,
    };
    let displays = vec![monitor(2560, 1440), monitor(1080, 1920)];
    assert!(valid_virtual_layout(&displays));
    golden(
        ControllerMsg::VirtualLayout(displays),
        "82181881828284190a001905a0187df4008284190438190780187df400",
    );
    golden(ControllerMsg::VirtualLayout(vec![]), "8218188180");
    golden(HostMsg::VirtualLayout(None), "82181c80");
    golden(
        HostMsg::VirtualLayout(Some(VirtualLayoutStatus {
            monitors: vec![],
            state: VirtualDisplayState::Prepared,
            actual: vec![],
        })),
        "82181c8183800080",
    );
    assert!(valid_virtual_layout(&[]));
    assert!(valid_virtual_layout(&[monitor(3840, 2160); 4]));
    assert!(!valid_virtual_layout(&[monitor(1920, 1080); 5]));
    assert!(!valid_virtual_layout(&[
        monitor(8192, 4320),
        monitor(320, 320)
    ]));
    assert!(!valid_virtual_layout(&[monitor(0, 0)]));
    assert!(!valid_virtual_layout(&[monitor(u32::MAX, u32::MAX)]));
    let mut local = monitor(1080, 1920);
    local.settings.follow = true;
    assert!(!valid_virtual_layout(&[local]));
}

#[test]
fn screen_annotations() {
    golden(HostMsg::Annotation { generation: 7 }, "82181b8107");
    let annotate = |action| ControllerMsg::Annotate {
        generation: 7,
        action,
    };
    golden(annotate(Annotation::Undo), "82168207820180");
    golden(annotate(Annotation::Clear), "82168207820280");
    golden(
        annotate(Annotation::Stroke {
            display: 1,
            color: 0xff3040,
            width: 4,
            points: vec![(0, 0), (65535, 32768)],
        }),
        "82168207820084011a00ff304004828200008219ffff198000",
    );
    let stroke = |width, n| Annotation::Stroke {
        display: 0,
        color: 0xffffff,
        width,
        points: vec![(65535, 65535); n],
    };
    assert!(!stroke(0, 2).valid());
    assert!(!stroke(33, 2).valid());
    assert!(!stroke(1, 1).valid());
    assert!(!stroke(1, 2049).valid());
    assert!(stroke(32, 2048).valid());
    assert!(
        framing::to_vec(&annotate(stroke(32, 2048))).len() < airhand_proto::MAX_CONTROL_MSG - 128
    );
}

#[test]
fn session_messages_layout() {
    golden(HostDatagram::Pong { t: 99 }, "8200811863");
    golden(HostDatagram::Probe { t: 7 }, "82018107");
    golden(ControllerDatagram::Ping { t: 5 }, "82008105");
    golden(ControllerDatagram::Echo { t: 7 }, "82028107");
    golden(
        ControllerDatagram::Ack {
            seq: 99,
            arrived: 1000,
            stream: 0,
        },
        "82018218631903e8",
    );
    golden(HostMsg::Bye(ByeReason::Kicked), "82098100");
    golden(HostMsg::Bye(ByeReason::LocalEmergency), "82098105");
    golden(
        HostMsg::DeviceAction(DeviceActionStatus::Accepted),
        "82158100",
    );
    golden(HostMsg::MediaPath { direct: true }, "821481f5");
    golden(
        HostMsg::Terminal(Some(TermEvent::Output {
            id: 1,
            data: b"ok".to_vec(),
        })),
        "82118182018201426f6b",
    );
    golden(
        ControllerMsg::Terminal(Some(TermRequest::Ack { id: 1, offset: 2 })),
        "820e818203820102",
    );
    golden(HostMsg::Clipboard { text: "hi".into() }, "820881626869");
    golden(
        HostMsg::Cursor {
            visibility: CursorVisibility::Hidden,
            shape: None,
        },
        "82078100",
    );
    let reference = CursorRef {
        slot: 2,
        generation: 7,
    };
    golden(
        HostMsg::Cursor {
            visibility: CursorVisibility::Shown,
            shape: Some(reference),
        },
        "82078201820207",
    );
    golden(
        HostMsg::Cursor {
            visibility: CursorVisibility::InFrame,
            shape: None,
        },
        "82078102",
    );
    golden(
        HostMsg::CursorImage {
            reference,
            image: CursorShape {
                width: 1,
                height: 1,
                hot_x: 0,
                hot_y: 0,
                rgba: vec![1, 2, 3, 4],
            },
        },
        "820a8282020785010100004401020304",
    );
    golden(
        ControllerMsg::Input {
            t: 5,
            events: vec![InputEvent::ReleaseAll],
        },
        "8201820581820680",
    );
    golden(
        ControllerMsg::RequestKeyframe {
            after: 5,
            stream: 0,
        },
        "82048105",
    );
    golden(
        HostMsg::Mic {
            state: MicState::Ready,
            detail: None,
        },
        "820c8102",
    );
    golden(
        HostMsg::Mic {
            state: MicState::Failed,
            detail: Some("x".into()),
        },
        "820c82046178",
    );
    for (state, bytes) in [
        (MicState::SteamMissing, "820c8105"),
        (MicState::Preparing, "820c8106"),
        (MicState::SetupFailed, "820c8107"),
        (MicState::NoDriver, "820c8108"),
    ] {
        golden(
            HostMsg::Mic {
                state,
                detail: None,
            },
            bytes,
        );
    }
    golden(ControllerMsg::Mic { enabled: true }, "820a81f5");
    golden(ControllerMsg::Camera { generation: 7 }, "82158107");
    golden(
        HostMsg::Camera {
            generation: 7,
            state: CameraState::Streaming,
        },
        "82181a820703",
    );
    golden(ControllerMsg::ViewOnly { on: false }, "821481f4");
    golden(
        HostMsg::ViewOnly {
            on: true,
            locked: true,
        },
        "82181982f5f5",
    );
    golden(
        HostMsg::Privacy {
            state: PrivacyState::On,
            detail: None,
            mode: PrivacyMode::Overlay,
            preset: "black".into(),
            overlay_supported: true,
            display_off_supported: false,
        },
        "820e8604f60165626c61636bf5f4",
    );
    golden(
        HostMsg::Privacy {
            state: PrivacyState::Failed,
            detail: Some("x".into()),
            mode: PrivacyMode::Off,
            preset: String::new(),
            overlay_supported: false,
            display_off_supported: true,
        },
        "820e860561780060f4f5",
    );
    golden(
        ControllerMsg::Privacy {
            mode: PrivacyMode::Overlay,
            preset: "black".into(),
        },
        "820d820165626c61636b",
    );
    golden(
        HostMsg::SecurityState {
            host_muted: true,
            detail: None,
        },
        "82186581f5",
    );
    golden(
        ControllerMsg::SecurityConfig {
            host_mute: true,
            restore_audio_on_end: true,
            lock_on_end: false,
        },
        "82186583f5f5f4",
    );
    golden(ControllerMsg::Extend { on: true }, "820f81f5");
    golden(ControllerMsg::Extend { on: false }, "820f81f4");
    golden(
        ControllerMsg::OrientExtension { landscape: true },
        "821281f5",
    );
    golden(
        ControllerMsg::PositionExtension(ExtensionPosition::Above),
        "82178102",
    );
    golden(
        HostMsg::Extension {
            state: ExtensionState::On,
            landscape: None,
            shared: false,
            position: None,
        },
        "82128103",
    );
    golden(
        HostMsg::Extension {
            state: ExtensionState::On,
            landscape: Some(false),
            shared: true,
            position: None,
        },
        "82128303f4f5",
    );
    golden(
        HostMsg::Extension {
            state: ExtensionState::On,
            landscape: None,
            shared: false,
            position: Some(ExtensionPosition::Below),
        },
        "82128403f6f403",
    );
    golden(
        HostMsg::Gamepad {
            state: GamepadSupport::Ready,
            detail: None,
        },
        "820f8103",
    );
    golden(
        HostMsg::Gamepad {
            state: GamepadSupport::Failed,
            detail: Some("x".into()),
        },
        "820f82046178",
    );
    golden(
        HostMsg::Rumble {
            pad: 1,
            large: 200,
            small: 0,
        },
        "8210830118c800",
    );
    golden(
        ControllerMsg::Input {
            t: 5,
            events: vec![
                InputEvent::Gamepad {
                    pad: 0,
                    buttons: gamepad_buttons::A,
                    left_trigger: 255,
                    right_trigger: 0,
                    left_x: -1,
                    left_y: 1,
                    right_x: 0,
                    right_y: 0,
                },
                InputEvent::GamepadRemoved { pad: 2 },
            ],
        },
        "82018205828209880019100018ff0020010000820a8102",
    );
}

#[test]
fn lane_headers_keep_their_wire_encoding() {
    let id = 0x0102_0304_0506_0708;
    assert_eq!(
        hex(&SessionHeader::new(id, SessionLane::Control).encode()),
        "080706050403020100"
    );
    assert_eq!(
        hex(&SessionHeader::new(id, SessionLane::Bulk).encode()),
        "080706050403020101"
    );
    assert_eq!(
        hex(&SessionHeader::new(id, SessionLane::Video(0)).encode()),
        "080706050403020102"
    );
}

#[test]
fn the_reference_extension_keeps_its_wire_encoding() {
    let h = VideoHeader {
        seq: 0x10,
        stream: 0,
        key: false,
        codec: Codec::H264,
        width: 8,
        height: 4,
        capture_us: 1,
        reference: Some(0x0f),
    };
    assert_eq!(
        hex(&h.encode()),
        "0100001e100000000800040000000000010000000000000001040f000000"
    );
}

#[test]
fn frames_messages_keep_their_wire_encoding() {
    assert_eq!(
        hex(&framing::to_vec(&ControllerDatagram::Lost {
            decoded: 99,
            stream: 0
        })),
        "8203811863"
    );
}

#[test]
fn multi_display_formats_keep_their_wire_encoding() {
    assert_eq!(airhand_proto::MAX_STREAMS, 4);
    // 画面的第 1 路是 3 号通道
    let h = SessionHeader::new(0x0102_0304_0506_0708, SessionLane::Video(1));
    assert_eq!(hex(&h.encode()), "080706050403020103");
    // 画面包头的第 12 个字节
    let v = VideoHeader {
        seq: 1,
        stream: 2,
        key: true,
        codec: Codec::H264,
        width: 8,
        height: 4,
        capture_us: 1,
        reference: None,
    };
    assert_eq!(
        hex(&v.encode()),
        "010100180100000008000400020000000100000000000000"
    );
    let ack = ControllerDatagram::Ack {
        seq: 5,
        arrived: 6,
        stream: 1,
    };
    assert_eq!(
        hex(&framing::to_vec(&ack)),
        "8201830506 01".replace(' ', "")
    );
    let lost = ControllerDatagram::Lost {
        decoded: 7,
        stream: 3,
    };
    assert_eq!(hex(&framing::to_vec(&lost)), "8203820703");
    let keyframe = ControllerMsg::RequestKeyframe {
        after: 5,
        stream: 2,
    };
    assert_eq!(hex(&framing::to_vec(&keyframe)), "8204820502");
    let view = ControllerMsg::View {
        streams: vec![
            StreamView::display(1),
            StreamView {
                display: 0,
                max_short: 720,
            },
        ],
    };
    assert_eq!(
        hex(&framing::to_vec(&view)),
        "820b81828201008200 1902d0".replace(' ', "")
    );
    let mv = ControllerMsg::Input {
        t: 0,
        events: vec![InputEvent::MouseMove {
            x: 0.5,
            y: 0.25,
            stream: 1,
        }],
    };
    assert_eq!(
        hex(&framing::to_vec(&mv)),
        "8201820081820083fa3f000000fa3e80000001"
    );
}

#[test]
fn application_session_messages() {
    golden(
        ControllerMsg::Application {
            id: None,
            size: None,
        },
        "821080",
    );
    golden(
        ControllerMsg::Application {
            id: Some(7),
            size: None,
        },
        "82108107",
    );
    golden(
        ControllerMsg::Application {
            id: Some(7),
            size: Some([800, 600]),
        },
        "8210820782190320190258",
    );
    golden(
        HostMsg::Applications {
            state: ApplicationState::Active,
            windows: vec![AppWindow {
                id: 7,
                title: "Test".into(),
                width: 800,
                height: 600,
                frame: None,
            }],
            first_seq: 12,
        },
        "8213830381840764546573741903201902580c",
    );
    golden(
        AppWindow {
            id: 7,
            title: "Test".into(),
            width: 800,
            height: 600,
            frame: Some(AppFrame {
                resizable: true,
                maximized: false,
                caption_height: 30,
                drag: vec![[100, 600]],
            }),
        },
        "8507645465737419032019025884f5f4181e81821864190258",
    );
}

#[test]
fn file_formats_keep_their_wire_encoding() {
    use airhand_proto::files::{FileEntry, FileError, FileKind, FileMsg, reset};
    // 文件通道编号为 6。
    let h = SessionHeader::new(0x0102_0304_0506_0708, SessionLane::File);
    assert_eq!(hex(&h.encode()), "080706050403020106");
    assert_eq!((reset::CANCELLED, reset::RELAY_LIMIT), (0x10, 0x20));
    let offer = HostMsg::Files(Some(FileMsg::Offer {
        clip: 1,
        png: false,
        job_id: None,
        items: vec![FileEntry {
            path: vec!["a".into()],
            kind: FileKind::File,
            size: 3,
            mtime: None,
            target: None,
        }],
    }));
    assert_eq!(
        hex(&framing::to_vec(&offer)),
        "820d818200820181838161610003"
    );
    let fetch = ControllerMsg::Files(Some(FileMsg::Fetch {
        fetch: 2,
        clip: 1,
        path: vec!["a".into()],
        offset: 0,
        size: 3,
        mtime: Some(4),
        until: 5,
    }));
    assert_eq!(
        hex(&framing::to_vec(&fetch)),
        "820c818204870201816161000304 05".replace(' ', "")
    );
    let failed = HostMsg::Files(Some(FileMsg::Failed {
        fetch: 2,
        error: FileError::TooLarge,
    }));
    assert_eq!(hex(&framing::to_vec(&failed)), "820d818207820204");
}

#[test]
fn stream_reports_and_quality_keep_their_wire_encoding() {
    let report = VideoReport {
        frames: 60,
        stalled: 2,
    };
    let first = ControllerDatagram::Report { report, stream: 0 };
    assert_eq!(hex(&framing::to_vec(&first)), "82048182183c02");
    let second = ControllerDatagram::Report { report, stream: 2 };
    assert_eq!(hex(&framing::to_vec(&second)), "82048282183c0202");
    let quality = QualitySettings::default();
    assert_eq!(
        hex(&framing::to_vec(&ControllerMsg::Settings(quality))),
        "82038185181e190fa0190438f500"
    );
    let cursor = QualitySettings {
        draw_cursor: true,
        ..quality
    };
    assert_eq!(
        hex(&framing::to_vec(&ControllerMsg::Settings(cursor))),
        "82038186181e190fa0190438f500f5"
    );
}

#[test]
fn riv_video_capabilities_are_opaque_and_local_to_riv() {
    let mut q = QualitySettings {
        codec: Codec::Riv,
        ..Default::default()
    };
    assert_eq!(q.riv_video_mask, 0);
    for bits in 0..=u8::MAX {
        q.riv_video_mask = bits;
        let wire = framing::to_vec(&(q, true));
        let (new, audio): (QualitySettings, bool) = framing::decode_known(&wire).unwrap();
        assert_eq!((new.sanitized(), audio), (q, true));
    }
    q.codec = Codec::AV1;
    assert_eq!(q.sanitized().riv_video_mask, 0);
}

#[test]
fn paused_video_is_a_trailing_extension_of_the_old_quality_settings() {
    // 与旧被控端一样只解前六项，不能把暂停误读成画光标，也不能影响握手里的下一项。
    #[derive(Decode)]
    struct Legacy {
        #[n(0)]
        fps: u8,
        #[n(1)]
        bitrate: u32,
        #[n(5)]
        draw_cursor: bool,
    }
    for draw_cursor in [false, true] {
        let paused = QualitySettings {
            fps: 5,
            bitrate_kbps: 417,
            draw_cursor,
            video_paused: true,
            ..Default::default()
        };
        let wire = framing::to_vec(&(paused, true));
        let (old, audio): (Legacy, bool) = framing::decode_known(&wire).unwrap();
        assert_eq!(
            (old.fps, old.bitrate, old.draw_cursor, audio),
            (5, 417, draw_cursor, true)
        );
        let (new, _): (QualitySettings, bool) = framing::decode_known(&wire).unwrap();
        assert_eq!(new.sanitized(), paused);
    }
}
