// 시스템 ssh 프로세스(-N -L)를 이용해 로컬 포트 포워딩 터널을 관리하는 모듈

use crate::config::ConnectionProfile;
use anyhow::{anyhow, Context, Result};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;
use tokio::process::{Child, Command};

#[derive(Debug)]
pub struct SshTunnel {
    child: Child,
    pub local_port: u16,
}

impl Drop for SshTunnel {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

pub fn find_free_local_port() -> Result<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")
        .context("로컬 SSH 터널용 임시 포트를 할당하지 못했습니다.")?;
    let port = listener.local_addr()?.port();
    Ok(port)
}

fn expand_tilde(path: &str) -> PathBuf {
    let trimmed = path.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(trimmed)
}

pub fn build_ssh_args(profile: &ConnectionProfile, local_port: u16) -> Result<Vec<String>> {
    let ssh_host = profile.ssh_host.trim();
    if ssh_host.is_empty() {
        return Err(anyhow!("SSH 호스트가 비어 있습니다."));
    }
    if ssh_host.starts_with('-') || profile.ssh_user.trim().starts_with('-') {
        return Err(anyhow!("SSH 호스트 또는 사용자명은 '-'로 시작할 수 없습니다."));
    }
    let db_host = if profile.host.trim().is_empty() {
        "127.0.0.1"
    } else {
        profile.host.trim()
    };
    let db_port = if profile.port == 0 {
        profile.kind.default_port()
    } else {
        profile.port
    };
    if db_port == 0 {
        return Err(anyhow!("원격 DB 포트가 올바르지 않습니다."));
    }
    let ssh_port = if profile.ssh_port == 0 { 22 } else { profile.ssh_port };

    let mut args = vec![
        "-N".to_string(),
        "-L".to_string(),
        format!("127.0.0.1:{local_port}:{db_host}:{db_port}"),
        "-p".to_string(),
        ssh_port.to_string(),
        "-o".to_string(),
        "ExitOnForwardFailure=yes".to_string(),
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "ConnectTimeout=10".to_string(),
        "-o".to_string(),
        "ServerAliveInterval=30".to_string(),
    ];

    if !profile.ssh_key_path.trim().is_empty() {
        args.push("-i".to_string());
        args.push(expand_tilde(&profile.ssh_key_path).to_string_lossy().to_string());
    }

    let destination = if profile.ssh_user.trim().is_empty() {
        ssh_host.to_string()
    } else {
        format!("{}@{ssh_host}", profile.ssh_user.trim())
    };
    args.push("--".to_string());
    args.push(destination);
    Ok(args)
}

pub fn tunneled_profile(profile: &ConnectionProfile, local_port: u16) -> ConnectionProfile {
    let mut cloned = profile.clone();
    cloned.host = "127.0.0.1".to_string();
    cloned.port = local_port;
    cloned
}

pub async fn open_tunnel(profile: &ConnectionProfile) -> Result<SshTunnel> {
    let local_port = find_free_local_port()?;
    let args = build_ssh_args(profile, local_port)?;

    let mut child = Command::new("ssh")
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("ssh 실행 파일을 시작하지 못했습니다. OpenSSH 클라이언트가 설치되어 있는지 확인하세요.")?;

    for _ in 0..100 {
        if let Some(status) = child.try_wait()? {
            let mut err_msg = String::new();
            if let Some(mut stderr) = child.stderr.take() {
                let _ = stderr.read_to_string(&mut err_msg).await;
            }
            let detail = err_msg.trim();
            return Err(anyhow!(
                "SSH 터널 연결 실패 (종료 코드: {}){}",
                status,
                if detail.is_empty() {
                    String::new()
                } else {
                    format!(": {detail}")
                }
            ));
        }
        if TcpStream::connect(("127.0.0.1", local_port)).await.is_ok() {
            return Ok(SshTunnel { child, local_port });
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let _ = child.start_kill();
    Err(anyhow!(
        "SSH 터널 연결 시간이 초과되었습니다 (10초). 호스트·계정·키 인증 설정을 확인하세요."
    ))
}
