// 로컬 OS 클립보드(pbcopy/xclip/wl-copy) 및 SSH 터미널(OSC 52) 복사를 지원하는 모듈

use std::io::Write;
use std::process::{Command, Stdio};

pub fn copy_to_clipboard(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }

    let mut copied = false;

    #[cfg(target_os = "macos")]
    {
        if try_pipe_command("pbcopy", &[], text) {
            copied = true;
        }
    }

    #[cfg(target_os = "linux")]
    {
        if try_pipe_command("wl-copy", &[], text)
            || try_pipe_command("xclip", &["-selection", "clipboard"], text)
            || try_pipe_command("xsel", &["--clipboard", "--input"], text)
        {
            copied = true;
        }
    }

    #[cfg(target_os = "windows")]
    {
        if try_pipe_command("clip", &[], text) {
            copied = true;
        }
    }

    // SSH·Antigravity(xterm.js) 및 tmux 호환 OSC 52 전송 (ST 종료자 사용)
    let encoded = encode_base64(text.as_bytes());
    let osc = if std::env::var_os("TMUX").is_some() {
        format!("\x1bPtmux;\x1b\x1b]52;c;{}\x1b\\\x1b\\", encoded)
    } else {
        format!("\x1b]52;c;{}\x1b\\", encoded)
    };
    let mut stdout = std::io::stdout();
    if stdout.write_all(osc.as_bytes()).is_ok() {
        let _ = stdout.flush();
        copied = true;
    }

    copied
}

fn try_pipe_command(cmd: &str, args: &[&str], text: &str) -> bool {
    let Ok(mut child) = Command::new(cmd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };

    if let Some(mut stdin) = child.stdin.take() {
        if stdin.write_all(text.as_bytes()).is_err() {
            return false;
        }
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}
