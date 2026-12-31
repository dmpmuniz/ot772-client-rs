//! Embedded zero-dependency HTTP + RFC 6455 WebSocket browser client mode (`--web-port`).
//! Pure safe Rust (`#![forbid(unsafe_code)]`) using `std::net::TcpListener`, SHA-1, and Base64.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tibia_assets::{AssetProvider, ClassicAssetPack};
use tibia_protocol::ClientMessage;

use crate::config::ClientConfig;
use crate::net::ConnectConfig;
use crate::renderer::{FrameBuffer, ViewportMode, VisualStyle};
use crate::vulkan::{RenderBackend, VulkanHeadlessPipeline};
use crate::window::{AppScreen, ClientApp};

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

const INDEX_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>OpenTibia 7.72 Rust Client (Vulkan / Web)</title>
<style>
  * { box-sizing: border-box; margin: 0; padding: 0; }
  html, body { width: 100%; height: 100%; background: #141416; overflow: hidden; font-family: monospace; color: #ddd; }
  canvas { display: block; image-rendering: pixelated; cursor: default; outline: none; }
  #hud { position: fixed; top: 6px; left: 6px; background: rgba(0,0,0,.6); padding: 3px 8px; border: 1px solid #444; font-size: 11px; pointer-events: none; }
</style>
</head>
<body>
<div id="hud">Connecting...</div>
<canvas id="c" tabindex="0"></canvas>
<script>
const canvas = document.getElementById('c');
const ctx = canvas.getContext('2d');
const hud = document.getElementById('hud');
let ws = null;
function send(obj) {
  if (ws && ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify(obj));
}
function resize() {
  canvas.width = Math.max(640, window.innerWidth);
  canvas.height = Math.max(480, window.innerHeight);
  send({ t: 'resize', w: canvas.width, h: canvas.height });
}
window.addEventListener('resize', resize);
resize();

function connect() {
  const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
  ws = new WebSocket(proto + '//' + location.host + '/ws');
  ws.binaryType = 'arraybuffer';
  ws.onopen = () => {
    hud.textContent = 'Connected — Rust 7.72 Client';
    setTimeout(() => { hud.style.display = 'none'; }, 2500);
    resize();
    canvas.focus();
  };
  ws.onmessage = async (ev) => {
    if (ev.data instanceof ArrayBuffer) {
      const blob = new Blob([ev.data], { type: 'image/png' });
      const bmp = await createImageBitmap(blob);
      ctx.drawImage(bmp, 0, 0, canvas.width, canvas.height);
      bmp.close();
    }
  };
  ws.onclose = () => {
    hud.style.display = 'block';
    hud.textContent = 'Disconnected from client session.';
  };
}
connect();

canvas.addEventListener('contextmenu', e => e.preventDefault());
canvas.addEventListener('mousemove', e => send({ t: 'move', x: Math.round(e.clientX), y: Math.round(e.clientY) }));
canvas.addEventListener('mousedown', e => { canvas.focus(); send({ t: 'down', x: Math.round(e.clientX), y: Math.round(e.clientY), b: e.button }); });
canvas.addEventListener('mouseup', e => send({ t: 'up', x: Math.round(e.clientX), y: Math.round(e.clientY), b: e.button }));
canvas.addEventListener('wheel', e => { e.preventDefault(); send({ t: 'wheel', x: Math.round(e.clientX), y: Math.round(e.clientY), d: e.deltaY < 0 ? 1 : -1 }); }, { passive: false });
window.addEventListener('keydown', e => {
  if (e.repeat && e.key.startsWith('Arrow')) return;
  if (['ArrowUp','ArrowDown','ArrowLeft','ArrowRight','Tab','Space',' '].includes(e.key) || /^F([1-9]|1[0-2])$/.test(e.key) || (e.ctrlKey && ['s','b','p','o','k','i','z'].includes(e.key.toLowerCase()))) {
    e.preventDefault();
  }
  send({ t: 'key', k: e.key, ctrl: e.ctrlKey, shift: e.shiftKey });
});
window.addEventListener('keyup', e => {
  if (e.key.startsWith('Arrow')) send({ t: 'keyup', k: e.key });
});
window.addEventListener('blur', () => send({ t: 'keyup', k: '' }));
</script>
</body>
</html>
"#;

/// Starts a single-session HTTP + WebSocket bridge serving the interactive client in a browser.
#[allow(clippy::too_many_arguments)]
pub fn run_web_server(
    port: u16,
    world: tibia_world::WorldState,
    pack: &ClassicAssetPack,
    assets: &dyn AssetProvider,
    screen: AppScreen,
    login_cfg_template: ConnectConfig,
    client_cfg: ClientConfig,
    config_path: PathBuf,
    mode: ViewportMode,
    style: VisualStyle,
    backend: RenderBackend,
) -> Result<()> {
    let listener = TcpListener::bind(("0.0.0.0", port))
        .with_context(|| format!("failed to bind web port {port}"))?;
    let mut vk = if backend == RenderBackend::Vulkan {
        match VulkanHeadlessPipeline::new() {
            Ok(p) => {
                println!("web mode Vulkan pipeline: {}", p.adapter_name());
                Some(p)
            }
            Err(e) => {
                eprintln!("Vulkan headless init failed ({e}); using CPU PNG encoding");
                None
            }
        }
    } else {
        None
    };

    let mut app = ClientApp::new_session(
        world,
        pack,
        assets,
        screen,
        login_cfg_template,
        client_cfg,
        config_path,
        mode,
        style,
        backend,
    );

    println!("web client listening on http://0.0.0.0:{port}/ (ws://127.0.0.1:{port}/ws)");

    for conn in listener.incoming() {
        let Ok(stream) = conn else { continue };
        let _ = stream.set_nodelay(true);
        let mut reader = BufReader::new(match stream.try_clone() {
            Ok(s) => s,
            Err(_) => continue,
        });
        let mut req_line = String::new();
        if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
            continue;
        }
        let mut ws_key = None;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':')
                && k.trim().eq_ignore_ascii_case("sec-websocket-key")
            {
                ws_key = Some(v.trim().to_owned());
            }
        }

        if req_line.starts_with("GET /ws ")
            && let Some(key) = ws_key
        {
            let accept = compute_ws_accept(&key);
            let mut out = stream;
            let resp = format!(
                "HTTP/1.1 101 Switching Protocols\r\n\
                 Upgrade: websocket\r\n\
                 Connection: Upgrade\r\n\
                 Sec-WebSocket-Accept: {accept}\r\n\r\n"
            );
            if out.write_all(resp.as_bytes()).is_err() {
                continue;
            }
            let _ = out.set_read_timeout(Some(Duration::from_millis(25)));
            run_ws_session(&mut out, &mut app, &mut vk, style == VisualStyle::HdEnhanced);
            break;
        }

        let mut out = stream;
        let body = INDEX_HTML.as_bytes();
        let resp = format!(
            "HTTP/1.1 200 OK\r\n\
             Content-Type: text/html; charset=utf-8\r\n\
             Content-Length: {}\r\n\
             Connection: close\r\n\r\n",
            body.len()
        );
        let _ = out.write_all(resp.as_bytes());
        let _ = out.write_all(body);
    }

    app.shutdown();
    Ok(())
}

fn run_ws_session(
    stream: &mut TcpStream,
    app: &mut ClientApp<'_>,
    vk: &mut Option<VulkanHeadlessPipeline>,
    smooth: bool,
) {
    let mut win_w = 800u32;
    let mut win_h = 600u32;
    let mut last_tick = Instant::now();
    let mut last_png_send = Instant::now() - Duration::from_secs(1);
    let mut first = true;

    let mut closed = false;
    loop {
        match read_ws_frame(stream) {
            Ok(Some((0x8, _))) => break, // Close frame
            Ok(Some((0x9, payload))) => {
                let _ = write_ws_frame(stream, 0xA, &payload);
            }
            Ok(Some((0x1, payload))) => {
                if let Ok(txt) = std::str::from_utf8(&payload) {
                    apply_web_event(app, txt, &mut win_w, &mut win_h);
                    first = true;
                }
            }
            Ok(Some(_)) => {}
            Ok(None) => break, // EOF
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => break,
        }

        // Drain any additional buffered frames so input never lags behind PNG encoding.
        let _ = stream.set_read_timeout(Some(Duration::from_millis(1)));
        for _ in 0..32 {
            match read_ws_frame(stream) {
                Ok(Some((0x8, _))) | Ok(None) => {
                    closed = true;
                    break;
                }
                Ok(Some((0x9, payload))) => {
                    let _ = write_ws_frame(stream, 0xA, &payload);
                }
                Ok(Some((0x1, payload))) => {
                    if let Ok(txt) = std::str::from_utf8(&payload) {
                        apply_web_event(app, txt, &mut win_w, &mut win_h);
                        first = true;
                    }
                }
                Ok(Some(_)) => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    break;
                }
                Err(_) => {
                    closed = true;
                    break;
                }
            }
        }
        let _ = stream.set_read_timeout(Some(Duration::from_millis(25)));
        if closed {
            break;
        }

        let now = Instant::now();
        let dt = now.saturating_duration_since(last_tick).as_millis() as u32;
        if dt >= 16 || first {
            last_tick = now;
            let _ = app.tick_and_drain(dt.clamp(1, 250));
        }

        if first || now.saturating_duration_since(last_png_send) >= Duration::from_millis(33) {
            first = false;
            last_png_send = now;
            let fb = app.render_frame(win_w, win_h);
            let final_fb = if let Some(pipe) = vk.as_mut() {
                pipe.render_offscreen(&fb, smooth).unwrap_or(fb)
            } else {
                fb
            };
            if let Ok(png_bytes) = encode_png(&final_fb)
                && write_ws_frame(stream, 0x2, &png_bytes).is_err()
            {
                break;
            }
        }
    }
    let _ = ClientMessage::Logout;
}

fn apply_web_event(app: &mut ClientApp<'_>, json: &str, win_w: &mut u32, win_h: &mut u32) {
    let t = json_str(json, "t").unwrap_or_default();
    match t.as_str() {
        "resize" => {
            if let Some(w) = json_i32(json, "w") {
                *win_w = w.clamp(640, 1920) as u32;
            }
            if let Some(h) = json_i32(json, "h") {
                *win_h = h.clamp(480, 1080) as u32;
            }
        }
        "move" => {
            if let (Some(x), Some(y)) = (json_i32(json, "x"), json_i32(json, "y")) {
                app.web_mouse_move(x, y);
            }
        }
        "down" => {
            if let (Some(x), Some(y)) = (json_i32(json, "x"), json_i32(json, "y")) {
                let b = json_i32(json, "b").unwrap_or(0) as u8;
                app.web_mouse_down(x, y, b);
            }
        }
        "up" => {
            if let (Some(x), Some(y)) = (json_i32(json, "x"), json_i32(json, "y")) {
                let b = json_i32(json, "b").unwrap_or(0) as u8;
                let _ = app.web_mouse_up(x, y, b);
            }
        }
        "wheel" => {
            if let (Some(x), Some(y)) = (json_i32(json, "x"), json_i32(json, "y")) {
                let d = json_i32(json, "d").unwrap_or(0);
                app.web_wheel(x, y, d);
            }
        }
        "key" => {
            if let Some(k) = json_str(json, "k") {
                let ctrl = json_bool(json, "ctrl");
                let shift = json_bool(json, "shift");
                app.web_key(&k, ctrl, shift);
            }
        }
        "keyup" => {
            if let Some(k) = json_str(json, "k") {
                app.web_key_up(&k);
            }
        }
        _ => {}
    }
}

fn json_str(s: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":\"");
    let start = s.find(&needle)? + needle.len();
    let rest = &s[start..];
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        if c == '"' {
            return Some(out);
        }
        if c == '\\' {
            if let Some(esc) = chars.next() {
                out.push(esc);
            }
        } else {
            out.push(c);
        }
    }
    None
}

fn json_i32(s: &str, key: &str) -> Option<i32> {
    let needle = format!("\"{key}\":");
    let start = s.find(&needle)? + needle.len();
    let rest = s[start..].trim_start();
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '-'))
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

fn json_bool(s: &str, key: &str) -> bool {
    let needle = format!("\"{key}\":true");
    s.contains(&needle)
}

fn encode_png(fb: &FrameBuffer) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity((fb.width * fb.height) as usize);
    {
        let mut enc = png::Encoder::new(&mut out, fb.width, fb.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut writer = enc.write_header()?;
        writer.write_image_data(&fb.rgba)?;
    }
    Ok(out)
}

fn read_ws_frame(stream: &mut TcpStream) -> std::io::Result<Option<(u8, Vec<u8>)>> {
    let mut hdr = [0u8; 2];
    match stream.read_exact(&mut hdr) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let opcode = hdr[0] & 0x0F;
    let masked = (hdr[1] & 0x80) != 0;
    let mut len = (hdr[1] & 0x7F) as usize;
    if len == 126 {
        let mut ext = [0u8; 2];
        stream.read_exact(&mut ext)?;
        len = u16::from_be_bytes(ext) as usize;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        stream.read_exact(&mut ext)?;
        len = u64::from_be_bytes(ext).min(1_048_576) as usize;
    }
    let mut mask = [0u8; 4];
    if masked {
        stream.read_exact(&mut mask)?;
    }
    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload)?;
    if masked {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask[i % 4];
        }
    }
    Ok(Some((opcode, payload)))
}

fn write_ws_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut hdr = Vec::with_capacity(10);
    hdr.push(0x80 | opcode);
    let len = payload.len();
    if len < 126 {
        hdr.push(len as u8);
    } else if len <= u16::MAX as usize {
        hdr.push(126);
        hdr.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        hdr.push(127);
        hdr.extend_from_slice(&(len as u64).to_be_bytes());
    }
    stream.write_all(&hdr)?;
    stream.write_all(payload)
}

fn compute_ws_accept(client_key: &str) -> String {
    let combined = format!("{client_key}{WS_GUID}");
    base64_encode(&sha1_digest(combined.as_bytes()))
}

/// Pure safe Rust SHA-1 (`FIPS 180-4`) used solely for RFC 6455 WebSocket handshake.
fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    for (i, v) in [h0, h1, h2, h3, h4].into_iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ws_accept_matches_rfc6455_test_vector() {
        assert_eq!(
            compute_ws_accept("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }
}
