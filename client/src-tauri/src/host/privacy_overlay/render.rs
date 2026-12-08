//! 6 套内置隐私屏保预设的离屏 DIBSection 渲染管线。
//!
//! 仅在遮罩窗口创建、尺寸变化或切换预设时重绘一次，结果缓存为兼容 `HBITMAP`，
//! `WM_PAINT` 直接 `BitBlt` 到屏幕，确保无闪烁且绘制耗时 `< 1ms`。

use std::ptr::null_mut;
use std::sync::OnceLock;

use image::ImageFormat;
use tracing::warn;
use windows::Win32::Foundation::{COLORREF, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush,
    DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW, FF_DONTCARE,
    FW_BOLD, FW_LIGHT, FW_NORMAL, FW_SEMIBOLD, FillRect, GdiFlush, HBITMAP, HBRUSH, HFONT, HGDIOBJ,
    HPEN, LineTo, MoveToEx, OUT_DEFAULT_PRECIS, PS_SOLID, Polygon, RoundRect, SelectObject,
    SetBkMode,
    SetTextColor, TRANSPARENT,
};
use windows::core::PCWSTR;

const OVERTIME_DESK_WEBP: &[u8] = include_bytes!("../../../assets/privacy/overtime_desk.webp");
const NO_PEEKING_WEBP: &[u8] = include_bytes!("../../../assets/privacy/no_peeking.webp");
const COFFEE_CODER_WEBP: &[u8] = include_bytes!("../../../assets/privacy/coffee_coder.webp");

const HOTKEY_HINT: &str = "按 Ctrl+Alt+Shift+F12 可应急退出";

struct DecodedImage {
    width: u32,
    height: u32,
    bgra: Vec<u8>,
}

static OVERTIME_DESK_IMG: OnceLock<Option<DecodedImage>> = OnceLock::new();
static NO_PEEKING_IMG: OnceLock<Option<DecodedImage>> = OnceLock::new();
static COFFEE_CODER_IMG: OnceLock<Option<DecodedImage>> = OnceLock::new();

fn decode_webp(bytes: &[u8], name: &str) -> Option<DecodedImage> {
    match image::load_from_memory_with_format(bytes, ImageFormat::WebP) {
        Ok(dyn_img) => {
            let rgba = dyn_img.to_rgba8();
            let (width, height) = rgba.dimensions();
            let raw = rgba.into_raw();
            let mut bgra = Vec::with_capacity(raw.len());
            for px in raw.chunks_exact(4) {
                bgra.push(px[2]);
                bgra.push(px[1]);
                bgra.push(px[0]);
                bgra.push(255);
            }
            Some(DecodedImage {
                width,
                height,
                bgra,
            })
        }
        Err(e) => {
            warn!("failed to decode privacy preset image {name}: {e}");
            None
        }
    }
}

fn preset_image(preset: &str) -> Option<&'static DecodedImage> {
    match preset {
        "overtime_desk" => OVERTIME_DESK_IMG
            .get_or_init(|| decode_webp(OVERTIME_DESK_WEBP, "overtime_desk"))
            .as_ref(),
        "no_peeking" => NO_PEEKING_IMG
            .get_or_init(|| decode_webp(NO_PEEKING_WEBP, "no_peeking"))
            .as_ref(),
        "coffee_coder" => COFFEE_CODER_IMG
            .get_or_init(|| decode_webp(COFFEE_CODER_WEBP, "coffee_coder"))
            .as_ref(),
        _ => None,
    }
}

/// 等比居中 Cover 裁剪矩形：在不拉伸变形的前提下填满目标分辨率 `(dst_w, dst_h)`。
pub(crate) fn cover_crop_rect(
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) -> (u32, u32, u32, u32) {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return (0, 0, src_w, src_h);
    }
    let lhs = (src_w as u64) * (dst_h as u64);
    let rhs = (dst_w as u64) * (src_h as u64);
    if lhs > rhs {
        // 源图更宽：保留全部高度，水平居中裁剪
        let crop_w = ((src_h as u64 * dst_w as u64) / dst_h as u64).clamp(1, src_w as u64) as u32;
        let crop_x = (src_w - crop_w) / 2;
        (crop_x, 0, crop_w, src_h)
    } else if lhs < rhs {
        // 源图更高：保留全部宽度，垂直居中裁剪
        let crop_h = ((src_w as u64 * dst_h as u64) / dst_w as u64).clamp(1, src_h as u64) as u32;
        let crop_y = (src_h - crop_h) / 2;
        (0, crop_y, src_w, crop_h)
    } else {
        (0, 0, src_w, src_h)
    }
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

fn fill_solid_bgra(buf: &mut [u8], r: u8, g: u8, b: u8) {
    for px in buf.chunks_exact_mut(4) {
        px[0] = b;
        px[1] = g;
        px[2] = r;
        px[3] = 255;
    }
}

fn blit_cover_bgra(
    src: &DecodedImage,
    dst: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    top_scrim_navy: bool,
) {
    let (cx, cy, cw, ch) = cover_crop_rect(src.width, src.height, dst_w, dst_h);
    if cw == 0 || ch == 0 || dst_w == 0 || dst_h == 0 {
        return;
    }
    let src_w = src.width as usize;
    let src_max_x = (src.width - 1) as f32;
    let src_max_y = (src.height - 1) as f32;
    let scale_x = cw as f32 / dst_w as f32;
    let scale_y = ch as f32 / dst_h as f32;
    let scrim_h = if top_scrim_navy {
        (dst_h as f32 * 0.28).max(1.0)
    } else {
        0.0
    };

    for dy in 0..dst_h {
        let sy = (cy as f32 + (dy as f32 + 0.5) * scale_y - 0.5).clamp(0.0, src_max_y);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(src.height as usize - 1);
        let fy = sy - y0 as f32;
        let fy_q = (fy * 256.0) as u32;
        let iy_q = 256 - fy_q;

        // 顶部暗角遮罩强度（在最顶部保证文字对比度 >= 7:1）
        let scrim_alpha = if top_scrim_navy && (dy as f32) < scrim_h {
            let t = 1.0 - (dy as f32 / scrim_h);
            ((t * t * 0.62) * 256.0) as u32
        } else {
            0
        };
        let inv_scrim = 256 - scrim_alpha;

        let row_dst = (dy as usize) * (dst_w as usize) * 4;
        for dx in 0..dst_w {
            let sx = (cx as f32 + (dx as f32 + 0.5) * scale_x - 0.5).clamp(0.0, src_max_x);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(src.width as usize - 1);
            let fx_q = ((sx - x0 as f32) * 256.0) as u32;
            let ix_q = 256 - fx_q;

            let i00 = (y0 * src_w + x0) * 4;
            let i10 = (y0 * src_w + x1) * 4;
            let i01 = (y1 * src_w + x0) * 4;
            let i11 = (y1 * src_w + x1) * 4;

            let w00 = ix_q * iy_q;
            let w10 = fx_q * iy_q;
            let w01 = ix_q * fy_q;
            let w11 = fx_q * fy_q;

            let mut b = ((src.bgra[i00] as u32 * w00
                + src.bgra[i10] as u32 * w10
                + src.bgra[i01] as u32 * w01
                + src.bgra[i11] as u32 * w11)
                >> 16) as u32;
            let mut g = ((src.bgra[i00 + 1] as u32 * w00
                + src.bgra[i10 + 1] as u32 * w10
                + src.bgra[i01 + 1] as u32 * w01
                + src.bgra[i11 + 1] as u32 * w11)
                >> 16) as u32;
            let mut r = ((src.bgra[i00 + 2] as u32 * w00
                + src.bgra[i10 + 2] as u32 * w10
                + src.bgra[i01 + 2] as u32 * w01
                + src.bgra[i11 + 2] as u32 * w11)
                >> 16) as u32;

            if scrim_alpha > 0 {
                // 混合至深藏青 #0A1830 (10, 24, 48)
                b = (b * inv_scrim + 48 * scrim_alpha) >> 8;
                g = (g * inv_scrim + 24 * scrim_alpha) >> 8;
                r = (r * inv_scrim + 10 * scrim_alpha) >> 8;
            }

            let out = row_dst + (dx as usize) * 4;
            dst[out] = b as u8;
            dst[out + 1] = g as u8;
            dst[out + 2] = r as u8;
            dst[out + 3] = 255;
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn create_font(face: &str, px_height: i32, weight: i32) -> HFONT {
    let face_w = to_wide_null(face);
    unsafe {
        CreateFontW(
            -px_height.max(10),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            PCWSTR(face_w.as_ptr()),
        )
    }
}

fn draw_text_box(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    text: &str,
    rect: RECT,
    color: COLORREF,
    font: HFONT,
    flags: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT,
) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return;
    }
    let mut r = rect;
    unsafe {
        let prev = SelectObject(hdc, HGDIOBJ(font.0));
        SetTextColor(hdc, color);
        DrawTextW(hdc, &mut wide, &mut r, flags | DT_NOPREFIX);
        SelectObject(hdc, prev);
    }
}

fn draw_hotkey_hint(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    w: i32,
    h: i32,
    scale: f32,
    color: COLORREF,
    centered: bool,
) {
    let font = create_font("Microsoft YaHei UI", (15.0 * scale).round() as i32, FW_NORMAL.0 as i32);
    let pad_y = (22.0 * scale).round() as i32;
    let hint_h = (30.0 * scale).round() as i32;
    let rect = if centered {
        RECT {
            left: (w as f32 * 0.08) as i32,
            top: h - pad_y - hint_h,
            right: (w as f32 * 0.92) as i32,
            bottom: h - pad_y,
        }
    } else {
        RECT {
            left: (w as f32 * 0.06) as i32,
            top: h - pad_y - hint_h,
            right: (w as f32 * 0.94) as i32,
            bottom: h - pad_y,
        }
    };
    let align = if centered { DT_CENTER } else { DT_LEFT };
    draw_text_box(hdc, HOTKEY_HINT, rect, color, font, align | DT_VCENTER | DT_SINGLELINE);
    unsafe {
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
}

fn draw_black_preset(hdc: windows::Win32::Graphics::Gdi::HDC, w: i32, h: i32, scale: f32) {
    let cx = w / 2;
    let cy = (h as f32 * 0.39) as i32;
    let r = (58.0 * scale).round() as i32;

    unsafe {
        // 几何盾牌轮廓
        let pts = [
            POINT { x: cx, y: cy - r },
            POINT { x: cx + r, y: cy - (r * 6) / 10 },
            POINT { x: cx + (r * 85) / 100, y: cy + (r * 35) / 100 },
            POINT { x: cx, y: cy + r },
            POINT { x: cx - (r * 85) / 100, y: cy + (r * 35) / 100 },
            POINT { x: cx - r, y: cy - (r * 6) / 10 },
        ];
        let fill: HBRUSH = CreateSolidBrush(rgb(18, 28, 45));
        let pen: HPEN = CreatePen(PS_SOLID, (4.0 * scale).round().max(2.0) as i32, rgb(59, 130, 246));
        let prev_b = SelectObject(hdc, HGDIOBJ(fill.0));
        let prev_p = SelectObject(hdc, HGDIOBJ(pen.0));
        let _ = Polygon(hdc, &pts);

        // 盾牌内部菱形高光与隐蔽斜杠
        let inner_fill: HBRUSH = CreateSolidBrush(rgb(59, 130, 246));
        SelectObject(hdc, HGDIOBJ(inner_fill.0));
        let lock_w = (r * 28) / 100;
        let lock_h = (r * 24) / 100;
        let _ = RoundRect(
            hdc,
            cx - lock_w,
            cy - lock_h / 4,
            cx + lock_w,
            cy + lock_h,
            (6.0 * scale) as i32,
            (6.0 * scale) as i32,
        );
        let arc_pen: HPEN = CreatePen(PS_SOLID, (4.0 * scale).round().max(2.0) as i32, rgb(147, 197, 253));
        SelectObject(hdc, HGDIOBJ(arc_pen.0));
        let _ = MoveToEx(hdc, cx - lock_w / 2, cy - lock_h / 4, None);
        let _ = LineTo(hdc, cx - lock_w / 2, cy - (lock_h * 9) / 10);
        let _ = LineTo(hdc, cx + lock_w / 2, cy - (lock_h * 9) / 10);
        let _ = LineTo(hdc, cx + lock_w / 2, cy - lock_h / 4);

        SelectObject(hdc, prev_b);
        SelectObject(hdc, prev_p);
        let _ = DeleteObject(HGDIOBJ(fill.0));
        let _ = DeleteObject(HGDIOBJ(inner_fill.0));
        let _ = DeleteObject(HGDIOBJ(pen.0));
        let _ = DeleteObject(HGDIOBJ(arc_pen.0));
    }

    let title_font = create_font("Microsoft YaHei UI", (44.0 * scale).round() as i32, FW_SEMIBOLD.0 as i32);
    let sub_font = create_font("Microsoft YaHei UI", (22.0 * scale).round() as i32, FW_NORMAL.0 as i32);
    let side = (w as f32 * 0.12) as i32;
    let title_top = cy + r + (42.0 * scale).round() as i32;
    draw_text_box(
        hdc,
        "正在远程办公中",
        RECT {
            left: side,
            top: title_top,
            right: w - side,
            bottom: title_top + (70.0 * scale).round() as i32,
        },
        rgb(249, 250, 251),
        title_font,
        DT_CENTER | DT_WORDBREAK,
    );
    let sub_top = title_top + (68.0 * scale).round() as i32;
    draw_text_box(
        hdc,
        "当前由本人远程使用，请暂时不要操作键鼠",
        RECT {
            left: side,
            top: sub_top,
            right: w - side,
            bottom: sub_top + (90.0 * scale).round() as i32,
        },
        rgb(156, 163, 175),
        sub_font,
        DT_CENTER | DT_WORDBREAK,
    );
    unsafe {
        let _ = DeleteObject(HGDIOBJ(title_font.0));
        let _ = DeleteObject(HGDIOBJ(sub_font.0));
    }
    draw_hotkey_hint(hdc, w, h, scale, rgb(75, 85, 99), true);
}

fn draw_bsod_preset(hdc: windows::Win32::Graphics::Gdi::HDC, w: i32, h: i32, scale: f32) {
    let left = (w as f32 * 0.12) as i32;
    let right = (w as f32 * 0.88) as i32;

    let smile_font = create_font("Segoe UI", (148.0 * scale).round() as i32, FW_LIGHT.0 as i32);
    let title_font = create_font("Microsoft YaHei UI", (46.0 * scale).round() as i32, FW_NORMAL.0 as i32);
    let sub_font = create_font("Microsoft YaHei UI", (24.0 * scale).round() as i32, FW_NORMAL.0 as i32);
    let foot_font = create_font("Microsoft YaHei UI", (20.0 * scale).round() as i32, FW_NORMAL.0 as i32);

    let smile_top = (h as f32 * 0.17) as i32;
    draw_text_box(
        hdc,
        ":)",
        RECT {
            left,
            top: smile_top,
            right,
            bottom: smile_top + (180.0 * scale).round() as i32,
        },
        rgb(255, 255, 255),
        smile_font,
        DT_LEFT | DT_SINGLELINE,
    );

    let title_top = smile_top + (195.0 * scale).round() as i32;
    draw_text_box(
        hdc,
        "为了生活 100% 努力工作中，请勿碰电脑！",
        RECT {
            left,
            top: title_top,
            right,
            bottom: title_top + (130.0 * scale).round() as i32,
        },
        rgb(255, 255, 255),
        title_font,
        DT_LEFT | DT_WORDBREAK,
    );

    let sub_top = title_top + (110.0 * scale).round() as i32;
    draw_text_box(
        hdc,
        "Working hard to make a living. Please stay away from the computer!",
        RECT {
            left,
            top: sub_top,
            right,
            bottom: sub_top + (90.0 * scale).round() as i32,
        },
        rgb(220, 235, 255),
        sub_font,
        DT_LEFT | DT_WORDBREAK,
    );

    // 底部百分比与装饰方块
    let bar_top = sub_top + (115.0 * scale).round() as i32;
    let box_sz = (64.0 * scale).round() as i32;
    unsafe {
        let qr_brush = CreateSolidBrush(rgb(255, 255, 255));
        let inner_brush = CreateSolidBrush(rgb(0, 120, 215));
        FillRect(
            hdc,
            &RECT {
                left,
                top: bar_top,
                right: left + box_sz,
                bottom: bar_top + box_sz,
            },
            qr_brush,
        );
        let pad = (12.0 * scale).round() as i32;
        FillRect(
            hdc,
            &RECT {
                left: left + pad,
                top: bar_top + pad,
                right: left + box_sz - pad,
                bottom: bar_top + box_sz - pad,
            },
            inner_brush,
        );
        FillRect(
            hdc,
            &RECT {
                left: left + pad * 2,
                top: bar_top + pad * 2,
                right: left + box_sz - pad * 2,
                bottom: bar_top + box_sz - pad * 2,
            },
            qr_brush,
        );
        let _ = DeleteObject(HGDIOBJ(qr_brush.0));
        let _ = DeleteObject(HGDIOBJ(inner_brush.0));
    }

    draw_text_box(
        hdc,
        "100% 完成 · 远程隐私保护生效中",
        RECT {
            left: left + box_sz + (24.0 * scale).round() as i32,
            top: bar_top,
            right,
            bottom: bar_top + box_sz,
        },
        rgb(220, 235, 255),
        foot_font,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );

    unsafe {
        let _ = DeleteObject(HGDIOBJ(smile_font.0));
        let _ = DeleteObject(HGDIOBJ(title_font.0));
        let _ = DeleteObject(HGDIOBJ(sub_font.0));
        let _ = DeleteObject(HGDIOBJ(foot_font.0));
    }
    draw_hotkey_hint(hdc, w, h, scale, rgb(180, 214, 245), false);
}

fn draw_ai_terminal_preset(hdc: windows::Win32::Graphics::Gdi::HDC, w: i32, h: i32, scale: f32) {
    let logs = [
        "[agent] session attached -> privacy guard active",
        "[planner] scanning workspace tree & git index...",
        "[reader] inspecting crates/airhand-proto/src/session.rs",
        "[reader] inspecting client/src-tauri/src/host/session.rs",
        "[patch] applying win32 multi-monitor overlay pipeline",
        "[patch] verifying WDA_EXCLUDEFROMCAPTURE affinity ... OK",
        "[build] cargo check --manifest-path client/src-tauri/Cargo.toml",
        "   Compiling airhand-proto v0.4.2",
        "   Compiling airhand-link v0.4.2",
        "   Compiling airhand v0.4.2",
        "    Finished `dev` profile [optimized + debuginfo] target(s)",
        "[test] running privacy_overlay & audio_mute test suite...",
        "test host::privacy_overlay::tests::cover_crop ... ok",
        "test host::audio_mute::tests::restore_matrix ... ok",
        "[agent] task running under remote supervision ... _",
    ];

    let portrait = w < h;
    let split_x = (w as f32 * 0.55) as i32;
    let split_y = (h as f32 * 0.52) as i32;

    unsafe {
        let pen = CreatePen(PS_SOLID, 1, rgb(46, 204, 113));
        let prev = SelectObject(hdc, HGDIOBJ(pen.0));
        if portrait {
            let _ = MoveToEx(hdc, (w as f32 * 0.08) as i32, split_y, None);
            let _ = LineTo(hdc, (w as f32 * 0.92) as i32, split_y);
        } else {
            let _ = MoveToEx(hdc, split_x, (h as f32 * 0.08) as i32, None);
            let _ = LineTo(hdc, split_x, (h as f32 * 0.92) as i32);
        }
        SelectObject(hdc, prev);
        let _ = DeleteObject(HGDIOBJ(pen.0));
    }

    let log_font = create_font("Consolas", (18.0 * scale).round() as i32, FW_NORMAL.0 as i32);
    let title_font = create_font("Microsoft YaHei UI", (36.0 * scale).round() as i32, FW_SEMIBOLD.0 as i32);
    let sub_font = create_font("Consolas", (20.0 * scale).round() as i32, FW_NORMAL.0 as i32);

    let log_left = (w as f32 * 0.05) as i32;
    let log_right = if portrait {
        (w as f32 * 0.95) as i32
    } else {
        split_x - (24.0 * scale).round() as i32
    };
    let line_h = (32.0 * scale).round() as i32;
    let mut y = (h as f32 * 0.12) as i32;
    let max_y = if portrait {
        split_y - line_h
    } else {
        (h as f32 * 0.88) as i32
    };
    for (idx, line) in logs.iter().enumerate() {
        if y + line_h > max_y {
            break;
        }
        let color = if idx == logs.len() - 1 {
            rgb(110, 231, 183)
        } else {
            rgb(46, 204, 113)
        };
        draw_text_box(
            hdc,
            line,
            RECT {
                left: log_left,
                top: y,
                right: log_right,
                bottom: y + line_h,
            },
            color,
            log_font,
            DT_LEFT | DT_SINGLELINE,
        );
        y += line_h + (6.0 * scale).round() as i32;
    }

    let (msg_left, msg_right, msg_top) = if portrait {
        (
            (w as f32 * 0.08) as i32,
            (w as f32 * 0.92) as i32,
            split_y + (60.0 * scale).round() as i32,
        )
    } else {
        (
            split_x + (36.0 * scale).round() as i32,
            w - (36.0 * scale).round() as i32,
            (h as f32 * 0.40) as i32,
        )
    };
    draw_text_box(
        hdc,
        "远程监督 AI 干活中，请勿碰电脑",
        RECT {
            left: msg_left,
            top: msg_top,
            right: msg_right,
            bottom: msg_top + (120.0 * scale).round() as i32,
        },
        rgb(249, 250, 251),
        title_font,
        DT_CENTER | DT_WORDBREAK,
    );
    draw_text_box(
        hdc,
        "AI Agent Running · Remote Control Active",
        RECT {
            left: msg_left,
            top: msg_top + (108.0 * scale).round() as i32,
            right: msg_right,
            bottom: msg_top + (168.0 * scale).round() as i32,
        },
        rgb(46, 204, 113),
        sub_font,
        DT_CENTER | DT_WORDBREAK,
    );

    unsafe {
        let _ = DeleteObject(HGDIOBJ(log_font.0));
        let _ = DeleteObject(HGDIOBJ(title_font.0));
        let _ = DeleteObject(HGDIOBJ(sub_font.0));
    }
    draw_hotkey_hint(hdc, w, h, scale, rgb(74, 124, 95), true);
}

fn draw_overtime_desk_text(hdc: windows::Win32::Graphics::Gdi::HDC, w: i32, h: i32, scale: f32) {
    let title_font = create_font("Microsoft YaHei UI", (44.0 * scale).round() as i32, FW_BOLD.0 as i32);
    let sub_font = create_font("Microsoft YaHei UI", (22.0 * scale).round() as i32, FW_NORMAL.0 as i32);
    let side = (w as f32 * 0.08) as i32;
    let top = (h as f32 * 0.055) as i32;

    draw_text_box(
        hdc,
        "为了生活日以继夜努力搬砖中，请勿碰电脑！",
        RECT {
            left: side,
            top,
            right: w - side,
            bottom: top + (110.0 * scale).round() as i32,
        },
        rgb(255, 255, 255),
        title_font,
        DT_CENTER | DT_WORDBREAK,
    );
    let sub_top = top + (72.0 * scale).round() as i32;
    draw_text_box(
        hdc,
        "Working hard day and night. Please stay away from the computer!",
        RECT {
            left: side,
            top: sub_top,
            right: w - side,
            bottom: sub_top + (70.0 * scale).round() as i32,
        },
        rgb(203, 221, 255),
        sub_font,
        DT_CENTER | DT_WORDBREAK,
    );
    unsafe {
        let _ = DeleteObject(HGDIOBJ(title_font.0));
        let _ = DeleteObject(HGDIOBJ(sub_font.0));
    }
    draw_hotkey_hint(hdc, w, h, scale, rgb(148, 173, 214), true);
}

fn draw_no_peeking_text(hdc: windows::Win32::Graphics::Gdi::HDC, w: i32, h: i32, scale: f32) {
    let title_font = create_font("Microsoft YaHei UI", (52.0 * scale).round() as i32, FW_BOLD.0 as i32);
    let sub_font = create_font("Microsoft YaHei UI", (28.0 * scale).round() as i32, FW_SEMIBOLD.0 as i32);
    let side = (w as f32 * 0.08) as i32;

    draw_text_box(
        hdc,
        "停停停停，禁止偷看！",
        RECT {
            left: side,
            top: (h as f32 * 0.09) as i32,
            right: w - side,
            bottom: (h as f32 * 0.23) as i32,
        },
        rgb(61, 37, 22),
        title_font,
        DT_CENTER | DT_VCENTER | DT_WORDBREAK,
    );
    draw_text_box(
        hdc,
        "正在被远程控制，请勿碰电脑",
        RECT {
            left: side,
            top: (h as f32 * 0.77) as i32,
            right: w - side,
            bottom: (h as f32 * 0.89) as i32,
        },
        rgb(78, 46, 26),
        sub_font,
        DT_CENTER | DT_VCENTER | DT_WORDBREAK,
    );
    unsafe {
        let _ = DeleteObject(HGDIOBJ(title_font.0));
        let _ = DeleteObject(HGDIOBJ(sub_font.0));
    }
    draw_hotkey_hint(hdc, w, h, scale, rgb(120, 74, 42), true);
}

fn draw_coffee_coder_text(hdc: windows::Win32::Graphics::Gdi::HDC, w: i32, h: i32, scale: f32) {
    let title_font = create_font("Microsoft YaHei UI", (42.0 * scale).round() as i32, FW_BOLD.0 as i32);
    let sub_font = create_font("Microsoft YaHei UI", (24.0 * scale).round() as i32, FW_SEMIBOLD.0 as i32);

    if w >= h {
        // 横屏：精确放在白色对话框左半空白区域内
        let left = (w as f32 * 0.13) as i32;
        let right = (w as f32 * 0.49) as i32;
        let top = (h as f32 * 0.39) as i32;
        draw_text_box(
            hdc,
            "咖啡续到第三杯，\n请勿碰电脑",
            RECT {
                left,
                top,
                right,
                bottom: top + (140.0 * scale).round() as i32,
            },
            rgb(43, 27, 18),
            title_font,
            DT_LEFT | DT_WORDBREAK,
        );
        draw_text_box(
            hdc,
            "专注搬砖中 · 禁止偷看",
            RECT {
                left,
                top: top + (135.0 * scale).round() as i32,
                right,
                bottom: top + (200.0 * scale).round() as i32,
            },
            rgb(117, 81, 57),
            sub_font,
            DT_LEFT | DT_WORDBREAK,
        );
    } else {
        // 竖屏居中排版：垫高对比度圆角底板确保清晰
        let pad_x = (w as f32 * 0.09) as i32;
        let card_top = (h as f32 * 0.08) as i32;
        let card_bot = (h as f32 * 0.25) as i32;
        unsafe {
            let brush = CreateSolidBrush(rgb(255, 255, 255));
            let pen = CreatePen(PS_SOLID, (4.0 * scale).round().max(2.0) as i32, rgb(43, 27, 18));
            let prev_b = SelectObject(hdc, HGDIOBJ(brush.0));
            let prev_p = SelectObject(hdc, HGDIOBJ(pen.0));
            let _ = RoundRect(hdc, pad_x, card_top, w - pad_x, card_bot, 24, 24);
            SelectObject(hdc, prev_b);
            SelectObject(hdc, prev_p);
            let _ = DeleteObject(HGDIOBJ(brush.0));
            let _ = DeleteObject(HGDIOBJ(pen.0));
        }
        draw_text_box(
            hdc,
            "咖啡续到第三杯，请勿碰电脑",
            RECT {
                left: pad_x + 24,
                top: card_top + (24.0 * scale).round() as i32,
                right: w - pad_x - 24,
                bottom: card_bot - (60.0 * scale).round() as i32,
            },
            rgb(43, 27, 18),
            title_font,
            DT_CENTER | DT_WORDBREAK,
        );
        draw_text_box(
            hdc,
            "专注搬砖中 · 禁止偷看",
            RECT {
                left: pad_x + 24,
                top: card_bot - (62.0 * scale).round() as i32,
                right: w - pad_x - 24,
                bottom: card_bot - 14,
            },
            rgb(117, 81, 57),
            sub_font,
            DT_CENTER | DT_SINGLELINE,
        );
    }

    unsafe {
        let _ = DeleteObject(HGDIOBJ(title_font.0));
        let _ = DeleteObject(HGDIOBJ(sub_font.0));
    }
    draw_hotkey_hint(hdc, w, h, scale, rgb(232, 214, 198), true);
}

/// 生成指定预设和物理像素尺寸的 32 位顶部向下 `HBITMAP`。
pub(super) fn render_preset_dib(preset: &str, w: i32, h: i32) -> Option<HBITMAP> {
    render_preset_dib_with_bits(preset, w, h).map(|(bmp, _)| bmp)
}

fn render_preset_dib_with_bits(preset: &str, w: i32, h: i32) -> Option<(HBITMAP, *const u8)> {
    if w <= 0 || h <= 0 {
        return None;
    }

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [Default::default()],
    };

    let mut bits_ptr: *mut std::ffi::c_void = null_mut();
    let bmp = unsafe { CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) }.ok()?;
    if bmp.is_invalid() || bits_ptr.is_null() {
        return None;
    }

    let byte_len = (w as usize) * (h as usize) * 4;
    let pixels = unsafe { std::slice::from_raw_parts_mut(bits_ptr.cast::<u8>(), byte_len) };

    match preset {
        "bsod" => fill_solid_bgra(pixels, 0, 120, 215),
        "ai_terminal" => fill_solid_bgra(pixels, 11, 14, 13),
        "overtime_desk" => {
            if let Some(img) = preset_image("overtime_desk") {
                blit_cover_bgra(img, pixels, w as u32, h as u32, true);
            } else {
                fill_solid_bgra(pixels, 14, 34, 66);
            }
        }
        "no_peeking" => {
            if let Some(img) = preset_image("no_peeking") {
                blit_cover_bgra(img, pixels, w as u32, h as u32, false);
            } else {
                fill_solid_bgra(pixels, 242, 188, 121);
            }
        }
        "coffee_coder" => {
            if let Some(img) = preset_image("coffee_coder") {
                blit_cover_bgra(img, pixels, w as u32, h as u32, false);
            } else {
                fill_solid_bgra(pixels, 117, 81, 57);
            }
        }
        _ => fill_solid_bgra(pixels, 8, 9, 12),
    }

    let mem_dc = unsafe { CreateCompatibleDC(None) };
    if mem_dc.is_invalid() {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(bmp.0));
        }
        return None;
    }

    let scale = (h.min(w) as f32 / 1080.0).clamp(0.45, 3.0);
    unsafe {
        let prev = SelectObject(mem_dc, HGDIOBJ(bmp.0));
        SetBkMode(mem_dc, TRANSPARENT);
        match preset {
            "bsod" => draw_bsod_preset(mem_dc, w, h, scale),
            "ai_terminal" => draw_ai_terminal_preset(mem_dc, w, h, scale),
            "overtime_desk" => draw_overtime_desk_text(mem_dc, w, h, scale),
            "no_peeking" => draw_no_peeking_text(mem_dc, w, h, scale),
            "coffee_coder" => draw_coffee_coder_text(mem_dc, w, h, scale),
            _ => draw_black_preset(mem_dc, w, h, scale),
        }
        SelectObject(mem_dc, prev);
        let _ = DeleteDC(mem_dc);
        let _ = GdiFlush();
    }

    Some((bmp, bits_ptr.cast::<u8>()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_crop_rect_preserves_aspect_without_stretch() {
        assert_eq!(cover_crop_rect(1920, 1080, 1920, 1080), (0, 0, 1920, 1080));
        assert_eq!(cover_crop_rect(1920, 1080, 3840, 2160), (0, 0, 1920, 1080));

        // 16:9 裁剪适配 4:3 (1600x1200 -> 裁剪宽度为 1440)
        assert_eq!(cover_crop_rect(1920, 1080, 1600, 1200), (240, 0, 1440, 1080));

        // 16:9 裁剪适配 9:16 竖屏 (1080x1920 -> 裁剪宽度为 607)
        let (x, y, cw, ch) = cover_crop_rect(1920, 1080, 1080, 1920);
        assert_eq!(y, 0);
        assert_eq!(ch, 1080);
        assert_eq!(cw, 607);
        assert_eq!(x, (1920 - 607) / 2);

        // 16:9 裁剪适配 21:9 带鱼屏 (2560x1080 -> 裁剪高度为 810)
        assert_eq!(cover_crop_rect(1920, 1080, 2560, 1080), (0, 135, 1920, 810));
    }

    #[test]
    fn embedded_webp_assets_decode_at_1920x1080() {
        for preset in ["overtime_desk", "no_peeking", "coffee_coder"] {
            let img = preset_image(preset).expect("embedded preset webp should decode");
            assert_eq!((img.width, img.height), (1920, 1080));
            assert_eq!(img.bgra.len(), 1920 * 1080 * 4);
        }
    }

    #[test]
    fn render_all_presets_landscape_and_portrait() {
        for preset in [
            "black",
            "bsod",
            "ai_terminal",
            "overtime_desk",
            "no_peeking",
            "coffee_coder",
        ] {
            for (w, h) in [(1920, 1080), (1080, 1920)] {
                let bmp = render_preset_dib(preset, w, h).expect("DIB should render");
                unsafe {
                    assert!(DeleteObject(HGDIOBJ(bmp.0)).as_bool());
                }
            }
        }
    }

    #[test]
    #[ignore]
    fn dump_preset_previews() {
        let out_dir = std::env::var("AIRHAND_PREVIEW_DIR")
            .expect("AIRHAND_PREVIEW_DIR must be set");
        let w = 1920i32;
        let h = 1080i32;
        for (preset, filename) in [
            ("black", "black.png"),
            ("bsod", "bsod.png"),
            ("ai_terminal", "ai_terminal.png"),
            ("overtime_desk", "overtime_desk_final.png"),
            ("no_peeking", "no_peeking_final.png"),
            ("coffee_coder", "coffee_coder_final.png"),
        ] {
            let (bmp, ptr) =
                render_preset_dib_with_bits(preset, w, h).expect("DIB should render");
            let bgra = unsafe { std::slice::from_raw_parts(ptr, (w as usize) * (h as usize) * 4) };
            let mut rgba = Vec::with_capacity(bgra.len());
            for px in bgra.chunks_exact(4) {
                rgba.push(px[2]);
                rgba.push(px[1]);
                rgba.push(px[0]);
                rgba.push(255);
            }
            unsafe {
                let _ = DeleteObject(HGDIOBJ(bmp.0));
            }
            let img = image::RgbaImage::from_raw(w as u32, h as u32, rgba)
                .expect("valid RGBA image");
            let path = std::path::Path::new(&out_dir).join(filename);
            img.save(&path).expect("save preview PNG");
        }
    }
}
