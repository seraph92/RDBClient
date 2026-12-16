// 실행 시 GitHub Releases 최신 버전을 확인하고 사용자 승인 시 바이너리를 자동 업데이트하는 모듈

use anyhow::{anyhow, Context, Result};
use std::fs;
use std::path::PathBuf;
use std::process::Stdio;
use tokio::process::Command;
use uuid::Uuid;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "seraph92/RDBClient";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub version: String,
    pub asset_name: String,
    pub download_url: String,
}

pub fn parse_semver(tag: &str) -> Option<(u64, u64, u64)> {
    let cleaned = tag.trim().trim_start_matches(['v', 'V']);
    let core = cleaned.split('-').next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(latest_tag: &str, current_version: &str) -> bool {
    match (parse_semver(latest_tag), parse_semver(current_version)) {
        (Some(latest), Some(cur)) => latest > cur,
        _ => false,
    }
}

pub fn current_target_asset() -> Option<(&'static str, &'static str)> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some(("aarch64-apple-darwin", "tar.gz")),
        ("macos", "x86_64") => Some(("x86_64-apple-darwin", "tar.gz")),
        ("linux", "x86_64") => Some(("x86_64-unknown-linux-gnu", "tar.gz")),
        ("linux", "aarch64") => Some(("aarch64-unknown-linux-gnu", "tar.gz")),
        ("windows", "x86_64") => Some(("x86_64-pc-windows-msvc", "zip")),
        _ => None,
    }
}

pub async fn check_latest_release() -> Option<UpdateInfo> {
    let (target, ext) = current_target_asset()?;
    let expected_asset = format!("rdbclient-{target}.{ext}");
    let api_url = format!("https://api.github.com/repos/{REPO}/releases/latest");

    let output = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "3",
            "-H",
            "User-Agent: rdbclient",
            &api_url,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .await
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let json: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let tag = json.get("tag_name")?.as_str()?.trim().to_string();
    if !is_newer_version(&tag, CURRENT_VERSION) {
        return None;
    }

    let download_url = json
        .get("assets")
        .and_then(|a| a.as_array())
        .and_then(|arr| {
            arr.iter().find_map(|item| {
                let name = item.get("name")?.as_str()?;
                if name == expected_asset {
                    item.get("browser_download_url")?
                        .as_str()
                        .map(|s| s.to_string())
                } else {
                    None
                }
            })
        })
        .unwrap_or_else(|| {
            format!("https://github.com/{REPO}/releases/download/{tag}/{expected_asset}")
        });

    Some(UpdateInfo {
        version: tag,
        asset_name: expected_asset,
        download_url,
    })
}

pub async fn download_and_install(info: &UpdateInfo) -> Result<String> {
    let current_exe =
        std::env::current_exe().context("현재 실행 파일 경로를 확인할 수 없습니다.")?;
    let exe_dir = current_exe
        .parent()
        .ok_or_else(|| anyhow!("실행 파일의 상위 디렉터리를 찾을 수 없습니다."))?;

    let tmp_dir = std::env::temp_dir().join(format!("rdbclient_update_{}", Uuid::new_v4()));
    fs::create_dir_all(&tmp_dir)?;
    let res = perform_download_and_replace(info, &tmp_dir, &current_exe, exe_dir).await;
    let _ = fs::remove_dir_all(&tmp_dir);
    res
}

async fn perform_download_and_replace(
    info: &UpdateInfo,
    tmp_dir: &PathBuf,
    current_exe: &PathBuf,
    exe_dir: &std::path::Path,
) -> Result<String> {
    let archive_path = tmp_dir.join(&info.asset_name);
    let archive_str = archive_path.to_string_lossy().to_string();

    let dl = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "60",
            "-H",
            "User-Agent: rdbclient",
            "-o",
            &archive_str,
            &info.download_url,
        ])
        .stdin(Stdio::null())
        .output()
        .await
        .context("curl 실행에 실패했습니다.")?;
    if !dl.status.success() {
        let err = String::from_utf8_lossy(&dl.stderr);
        return Err(anyhow!("릴리즈 다운로드 실패: {}", err.trim()));
    }

    let tmp_dir_str = tmp_dir.to_string_lossy().to_string();
    let extract_args: Vec<&str> = if info.asset_name.ends_with(".zip") {
        vec!["-xf", &archive_str, "-C", &tmp_dir_str]
    } else {
        vec!["-xzf", &archive_str, "-C", &tmp_dir_str]
    };
    let ex = Command::new("tar")
        .args(&extract_args)
        .stdin(Stdio::null())
        .output()
        .await
        .context("압축 해제(tar) 실행에 실패했습니다.")?;
    if !ex.status.success() {
        let err = String::from_utf8_lossy(&ex.stderr);
        return Err(anyhow!("압축 해제 실패: {}", err.trim()));
    }

    let bin_name = if cfg!(windows) {
        "rdbclient.exe"
    } else {
        "rdbclient"
    };
    let extracted_bin = tmp_dir.join(bin_name);
    if !extracted_bin.exists() {
        return Err(anyhow!(
            "압축 파일 안에서 '{bin_name}' 바이너리를 찾지 못했습니다."
        ));
    }

    replace_executable(&extracted_bin, current_exe, exe_dir)?;
    Ok(info.version.clone())
}

#[cfg(unix)]
fn replace_executable(
    extracted_bin: &std::path::Path,
    current_exe: &std::path::Path,
    exe_dir: &std::path::Path,
) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let staged = exe_dir.join(format!(".rdbclient.new.{}", std::process::id()));
    fs::copy(extracted_bin, &staged).with_context(|| {
        format!(
            "설치 경로({})에 쓰기 권한이 없습니다. sudo ./scripts/install.sh --from-release로 업데이트하세요.",
            exe_dir.display()
        )
    })?;
    let mut perms = fs::metadata(&staged)?.permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&staged, perms)?;
    if let Err(e) = fs::rename(&staged, current_exe) {
        let _ = fs::remove_file(&staged);
        return Err(anyhow!(
            "실행 파일 교체 실패 ({}): {e}",
            current_exe.display()
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn replace_executable(
    extracted_bin: &std::path::Path,
    current_exe: &std::path::Path,
    _exe_dir: &std::path::Path,
) -> Result<()> {
    let old_exe = current_exe.with_extension("exe.old");
    let _ = fs::remove_file(&old_exe);
    fs::rename(current_exe, &old_exe).with_context(|| {
        format!(
            "기존 실행 파일({}) 이름 변경 실패",
            current_exe.display()
        )
    })?;
    if let Err(e) = fs::copy(extracted_bin, current_exe) {
        let _ = fs::rename(&old_exe, current_exe);
        return Err(anyhow!("새 실행 파일 복사 실패: {e}"));
    }
    Ok(())
}

pub fn cleanup_old_exe() {
    #[cfg(windows)]
    if let Ok(cur) = std::env::current_exe() {
        let old = cur.with_extension("exe.old");
        if old.exists() {
            let _ = fs::remove_file(old);
        }
    }
}
