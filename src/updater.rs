// GitHub Releases 조회, SHA-256 검증, 자체 업데이트 및 특정 버전 교체를 담당하는 모듈

use anyhow::{anyhow, Context, Result};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use tokio::process::Command;
use uuid::Uuid;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "seraph92/RDBClient";
const BIN_NAME: &str = "rdbclient";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub version: String,
    pub asset_name: String,
    pub download_url: String,
    pub checksum_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseSummary {
    pub tag_name: String,
    pub prerelease: bool,
    pub published_at: Option<String>,
}

pub fn parse_semver(tag: &str) -> Option<(u64, u64, u64)> {
    let cleaned = tag.trim().trim_start_matches(['v', 'V']);
    let core = cleaned.split('-').next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_newer_version(latest_tag: &str, current_version: &str) -> bool {
    match (parse_semver(latest_tag), parse_semver(current_version)) {
        (Some(latest), Some(cur)) => latest > cur,
        _ => false,
    }
}

pub fn normalize_version_tag(input: &str) -> String {
    let trimmed = input.trim();
    if let Some(rest) = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
    {
        format!("v{rest}")
    } else {
        format!("v{trimmed}")
    }
}

pub fn target_asset_for(os: &str, arch: &str) -> Option<(&'static str, &'static str)> {
    match (os, arch) {
        ("macos", "aarch64") | ("macos", "arm64") => Some(("aarch64-apple-darwin", "tar.gz")),
        ("macos", "x86_64") => Some(("x86_64-apple-darwin", "tar.gz")),
        ("linux", "x86_64") | ("linux", "amd64") => Some(("x86_64-unknown-linux-gnu", "tar.gz")),
        ("linux", "aarch64") | ("linux", "arm64") => Some(("aarch64-unknown-linux-gnu", "tar.gz")),
        ("windows", "x86_64") => Some(("x86_64-pc-windows-msvc", "zip")),
        _ => None,
    }
}

pub fn current_target_asset() -> Option<(&'static str, &'static str)> {
    target_asset_for(std::env::consts::OS, std::env::consts::ARCH)
}

pub fn parse_release_info(json: &serde_json::Value, expected_asset: &str) -> Option<UpdateInfo> {
    let tag = json.get("tag_name")?.as_str()?.trim().to_string();
    if tag.is_empty() {
        return None;
    }

    let expected_checksum = format!("{expected_asset}.sha256");
    let mut download_url: Option<String> = None;
    let mut checksum_url: Option<String> = None;

    if let Some(assets) = json.get("assets").and_then(|a| a.as_array()) {
        for item in assets {
            let Some(name) = item.get("name").and_then(|n| n.as_str()) else {
                continue;
            };
            let Some(url) = item
                .get("browser_download_url")
                .and_then(|u| u.as_str())
                .map(|s| s.to_string())
            else {
                continue;
            };
            if name == expected_asset {
                download_url = Some(url);
            } else if name == expected_checksum {
                checksum_url = Some(url);
            }
        }
    }

    let download_url = download_url.unwrap_or_else(|| {
        format!("https://github.com/{REPO}/releases/download/{tag}/{expected_asset}")
    });

    Some(UpdateInfo {
        version: tag,
        asset_name: expected_asset.to_string(),
        download_url,
        checksum_url,
    })
}

pub fn parse_release_list(json: &serde_json::Value) -> Vec<ReleaseSummary> {
    let Some(items) = json.as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter(|item| !item.get("draft").and_then(|d| d.as_bool()).unwrap_or(false))
        .filter_map(|item| {
            let tag_name = item.get("tag_name")?.as_str()?.trim().to_string();
            if tag_name.is_empty() {
                return None;
            }
            let prerelease = item
                .get("prerelease")
                .and_then(|p| p.as_bool())
                .unwrap_or(false);
            let published_at = item
                .get("published_at")
                .and_then(|p| p.as_str())
                .map(|s| s.chars().take(10).collect::<String>());
            Some(ReleaseSummary {
                tag_name,
                prerelease,
                published_at,
            })
        })
        .collect()
}

pub fn parse_sha256_checksum(content: &str, expected_filename: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?.to_ascii_lowercase();
        if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        if let Some(name) = parts.next() {
            let clean_name = name.trim_start_matches('*');
            let base_name = clean_name.rsplit('/').next().unwrap_or(clean_name);
            if base_name == expected_filename || clean_name == expected_filename {
                return Some(hash);
            }
        } else {
            return Some(hash);
        }
    }
    None
}

pub fn verify_sha256(file_path: &Path, expected_hex: &str) -> Result<()> {
    let mut file = fs::File::open(file_path)
        .with_context(|| format!("체크섬 검증을 위한 파일 열기 실패: {}", file_path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut actual_hex = String::with_capacity(64);
    for b in digest {
        actual_hex.push_str(&format!("{b:02x}"));
    }
    let expected_lower = expected_hex.trim().to_ascii_lowercase();
    if actual_hex != expected_lower {
        return Err(anyhow!(
            "SHA-256 체크섬 불일치! 예상: {expected_lower}, 실제: {actual_hex}"
        ));
    }
    Ok(())
}

/// 백그라운드 스레드에서 짧은 타임아웃으로 최신 릴리즈를 조회한다 (오프라인 시 실행 지연 방지).
pub fn check_latest_release_blocking() -> Option<UpdateInfo> {
    let (target, ext) = current_target_asset()?;
    let expected_asset = format!("{BIN_NAME}-{target}.{ext}");
    let api_url = format!("https://api.github.com/repos/{REPO}/releases/latest");

    let output = std::process::Command::new("curl")
        .args([
            "-fsSL",
            "--connect-timeout",
            "2",
            "--max-time",
            "4",
            "-H",
            "User-Agent: rdbclient",
            &api_url,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let json: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let info = parse_release_info(&json, &expected_asset)?;
    if is_newer_version(&info.version, CURRENT_VERSION) {
        Some(info)
    } else {
        None
    }
}

pub async fn check_latest_release() -> Option<UpdateInfo> {
    let info = fetch_latest_release().await.ok()?;
    if is_newer_version(&info.version, CURRENT_VERSION) {
        Some(info)
    } else {
        None
    }
}

pub async fn fetch_latest_release() -> Result<UpdateInfo> {
    let (target, ext) = current_target_asset().ok_or_else(|| {
        anyhow!(
            "지원되지 않는 플랫폼입니다 ({}/{}).",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })?;
    let expected_asset = format!("{BIN_NAME}-{target}.{ext}");
    let api_url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    fetch_release_json(&api_url, &expected_asset).await
}

pub async fn fetch_release_by_tag(version: &str) -> Result<UpdateInfo> {
    let (target, ext) = current_target_asset().ok_or_else(|| {
        anyhow!(
            "지원되지 않는 플랫폼입니다 ({}/{}).",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })?;
    let expected_asset = format!("{BIN_NAME}-{target}.{ext}");
    let tag = normalize_version_tag(version);
    let api_url = format!("https://api.github.com/repos/{REPO}/releases/tags/{tag}");
    fetch_release_json(&api_url, &expected_asset).await
}

async fn fetch_release_json(api_url: &str, expected_asset: &str) -> Result<UpdateInfo> {
    let output = Command::new("curl")
        .args([
            "-fsSL",
            "--connect-timeout",
            "5",
            "--max-time",
            "15",
            "-H",
            "User-Agent: rdbclient",
            api_url,
        ])
        .stdin(Stdio::null())
        .output()
        .await
        .context("curl 실행에 실패했습니다.")?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!("릴리즈 정보 조회 실패 ({api_url}): {}", err.trim()));
    }

    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).context("GitHub API 응답 JSON 파싱 실패")?;
    parse_release_info(&json, expected_asset)
        .ok_or_else(|| anyhow!("릴리즈 응답에서 태그 정보를 찾을 수 없습니다."))
}

pub async fn list_releases() -> Result<Vec<ReleaseSummary>> {
    let api_url = format!("https://api.github.com/repos/{REPO}/releases?per_page=30");
    let output = Command::new("curl")
        .args([
            "-fsSL",
            "--connect-timeout",
            "5",
            "--max-time",
            "15",
            "-H",
            "User-Agent: rdbclient",
            &api_url,
        ])
        .stdin(Stdio::null())
        .output()
        .await
        .context("curl 실행에 실패했습니다.")?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!("릴리즈 목록 조회 실패: {}", err.trim()));
    }

    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).context("GitHub API 릴리즈 목록 JSON 파싱 실패")?;
    Ok(parse_release_list(&json))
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
    tmp_dir: &Path,
    current_exe: &Path,
    exe_dir: &Path,
) -> Result<String> {
    let archive_path = tmp_dir.join(&info.asset_name);
    let archive_str = archive_path.to_string_lossy().to_string();

    let dl = Command::new("curl")
        .args([
            "-fsSL",
            "--connect-timeout",
            "10",
            "--max-time",
            "120",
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

    if let Some(checksum_url) = &info.checksum_url {
        let checksum_path = tmp_dir.join(format!("{}.sha256", info.asset_name));
        let checksum_str = checksum_path.to_string_lossy().to_string();
        let cdl = Command::new("curl")
            .args([
                "-fsSL",
                "--connect-timeout",
                "10",
                "--max-time",
                "30",
                "-H",
                "User-Agent: rdbclient",
                "-o",
                &checksum_str,
                checksum_url,
            ])
            .stdin(Stdio::null())
            .output()
            .await
            .context("체크섬 다운로드(curl) 실행에 실패했습니다.")?;
        if !cdl.status.success() {
            let err = String::from_utf8_lossy(&cdl.stderr);
            return Err(anyhow!("SHA-256 체크섬 다운로드 실패: {}", err.trim()));
        }
        let content = fs::read_to_string(&checksum_path)
            .context("SHA-256 체크섬 파일을 읽을 수 없습니다.")?;
        let expected_hash = parse_sha256_checksum(&content, &info.asset_name).ok_or_else(|| {
            anyhow!(
                "체크섬 파일에서 '{}' 해시를 찾을 수 없습니다.",
                info.asset_name
            )
        })?;
        verify_sha256(&archive_path, &expected_hash)?;
    } else {
        eprintln!(
            "Warning: {} release has no .sha256 asset; skipping SHA-256 verification.",
            info.version
        );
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
        BIN_NAME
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
fn is_dir_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".rdbclient_write_probe_{}", Uuid::new_v4()));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

#[cfg(unix)]
fn replace_executable(extracted_bin: &Path, current_exe: &Path, exe_dir: &Path) -> Result<()> {
    let status = if is_dir_writable(exe_dir) {
        std::process::Command::new("install")
            .args(["-m", "755"])
            .arg(extracted_bin)
            .arg(current_exe)
            .status()
            .context("install 명령 실행에 실패했습니다.")?
    } else {
        eprintln!(
            "Elevated permissions required to update {}; running sudo install...",
            current_exe.display()
        );
        std::process::Command::new("sudo")
            .args(["install", "-m", "755"])
            .arg(extracted_bin)
            .arg(current_exe)
            .status()
            .context("sudo install 명령 실행에 실패했습니다.")?
    };

    if !status.success() {
        return Err(anyhow!(
            "실행 파일 교체 실패 ({}): exit code {:?}",
            current_exe.display(),
            status.code()
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn replace_executable(extracted_bin: &Path, current_exe: &Path, _exe_dir: &Path) -> Result<()> {
    let old_exe = current_exe.with_extension("exe.old");
    let _ = fs::remove_file(&old_exe);
    fs::rename(current_exe, &old_exe)
        .with_context(|| format!("기존 실행 파일({}) 이름 변경 실패", current_exe.display()))?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn test_parse_semver_and_compare() {
        assert_eq!(parse_semver("v0.2.1"), Some((0, 2, 1)));
        assert_eq!(parse_semver("V1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_semver("0.2"), Some((0, 2, 0)));
        assert_eq!(parse_semver("v1.0.0-beta.1"), Some((1, 0, 0)));
        assert_eq!(parse_semver("invalid"), None);
        assert_eq!(parse_semver("1.2.3.4"), None);

        assert!(is_newer_version("v0.3.0", "0.2.1"));
        assert!(is_newer_version("0.2.2", "0.2.1"));
        assert!(!is_newer_version("v0.2.1", "0.2.1"));
        assert!(!is_newer_version("v0.2.0", "0.2.1"));
        assert!(!is_newer_version("bad", "0.2.1"));
    }

    #[test]
    fn test_normalize_version_tag() {
        assert_eq!(normalize_version_tag("0.2.1"), "v0.2.1");
        assert_eq!(normalize_version_tag("v0.2.1"), "v0.2.1");
        assert_eq!(normalize_version_tag("V0.2.1"), "v0.2.1");
        assert_eq!(normalize_version_tag("  0.3.0  "), "v0.3.0");
    }

    #[test]
    fn test_target_asset_mapping() {
        assert_eq!(
            target_asset_for("linux", "x86_64"),
            Some(("x86_64-unknown-linux-gnu", "tar.gz"))
        );
        assert_eq!(
            target_asset_for("linux", "aarch64"),
            Some(("aarch64-unknown-linux-gnu", "tar.gz"))
        );
        assert_eq!(
            target_asset_for("macos", "aarch64"),
            Some(("aarch64-apple-darwin", "tar.gz"))
        );
        assert_eq!(
            target_asset_for("macos", "arm64"),
            Some(("aarch64-apple-darwin", "tar.gz"))
        );
        assert_eq!(
            target_asset_for("macos", "x86_64"),
            Some(("x86_64-apple-darwin", "tar.gz"))
        );
        assert_eq!(
            target_asset_for("windows", "x86_64"),
            Some(("x86_64-pc-windows-msvc", "zip"))
        );
        assert_eq!(target_asset_for("freebsd", "x86_64"), None);
    }

    #[test]
    fn test_parse_release_info_and_list() {
        let json = serde_json::json!({
            "tag_name": "v0.3.0",
            "assets": [
                {
                    "name": "rdbclient-x86_64-unknown-linux-gnu.tar.gz",
                    "browser_download_url": "https://example.com/app.tar.gz"
                },
                {
                    "name": "rdbclient-x86_64-unknown-linux-gnu.tar.gz.sha256",
                    "browser_download_url": "https://example.com/app.tar.gz.sha256"
                }
            ]
        });
        let info = parse_release_info(&json, "rdbclient-x86_64-unknown-linux-gnu.tar.gz").unwrap();
        assert_eq!(info.version, "v0.3.0");
        assert_eq!(info.download_url, "https://example.com/app.tar.gz");
        assert_eq!(
            info.checksum_url.as_deref(),
            Some("https://example.com/app.tar.gz.sha256")
        );

        let list_json = serde_json::json!([
            { "tag_name": "v0.3.0-draft", "draft": true, "prerelease": false },
            { "tag_name": "v0.2.1", "draft": false, "prerelease": false, "published_at": "2026-12-20T00:00:00Z" },
            { "tag_name": "v0.2.0-rc1", "draft": false, "prerelease": true, "published_at": "2026-12-10T00:00:00Z" }
        ]);
        let list = parse_release_list(&list_json);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].tag_name, "v0.2.1");
        assert!(!list[0].prerelease);
        assert_eq!(list[0].published_at.as_deref(), Some("2026-12-20"));
        assert_eq!(list[1].tag_name, "v0.2.0-rc1");
        assert!(list[1].prerelease);
    }

    #[test]
    fn test_parse_and_verify_sha256() {
        let mut tmp = NamedTempFile::new().unwrap();
        tmp.write_all(b"hello world").unwrap();
        tmp.flush().unwrap();
        let expected = "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9";

        let content = format!("{expected}  rdbclient-x86_64-unknown-linux-gnu.tar.gz\n");
        assert_eq!(
            parse_sha256_checksum(&content, "rdbclient-x86_64-unknown-linux-gnu.tar.gz").as_deref(),
            Some(expected)
        );
        assert_eq!(
            parse_sha256_checksum(expected, "rdbclient-x86_64-unknown-linux-gnu.tar.gz").as_deref(),
            Some(expected)
        );
        assert!(verify_sha256(tmp.path(), expected).is_ok());
        assert!(verify_sha256(
            tmp.path(),
            "0000000000000000000000000000000000000000000000000000000000000000"
        )
        .is_err());
    }
}
