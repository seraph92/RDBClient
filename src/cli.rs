// 저장된 연결 프로파일을 이용해 비대화형 CLI 모드로 쿼리를 실행하고 표준 출력으로 결과를 내보내는 모듈

use crate::config::{ConfigStore, ConnectionProfile};
use crate::db::{connect_driver, is_select_like_query, QueryResult};
use crate::ssh;
use anyhow::{anyhow, Context, Result};
use std::io::{IsTerminal, Read, Write};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Table,
    Csv,
    Json,
    Tsv,
}

impl OutputFormat {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "table" => Ok(Self::Table),
            "csv" => Ok(Self::Csv),
            "json" => Ok(Self::Json),
            "tsv" => Ok(Self::Tsv),
            other => Err(anyhow!(
                "Unsupported output format '{other}'. Expected one of: table, csv, json, tsv."
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliAction {
    Help,
    Version,
    Update {
        check_only: bool,
        list: bool,
        force: bool,
        version: Option<String>,
    },
    ListConnections,
    RunQuery {
        connection: Option<String>,
        query: Option<String>,
        file: Option<String>,
        format: OutputFormat,
        no_header: bool,
    },
}

fn parse_update_args<I>(it: &mut I) -> Result<CliAction>
where
    I: Iterator<Item = String>,
{
    let mut check_only = false;
    let mut list = false;
    let mut force = false;
    let mut version: Option<String> = None;

    for arg in it.by_ref() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(CliAction::Help),
            "--check" => check_only = true,
            "-l" | "--list" => list = true,
            "--force" => force = true,
            other if other.starts_with('-') => {
                return Err(anyhow!(
                    "Unknown update option '{other}'. Run 'rdbclient --help' for usage."
                ));
            }
            other => {
                if version.is_some() {
                    return Err(anyhow!(
                        "Unexpected extra version argument '{other}'. Specify only one version."
                    ));
                }
                version = Some(other.to_string());
            }
        }
    }

    Ok(CliAction::Update {
        check_only,
        list,
        force,
        version,
    })
}

pub fn parse_args<I>(args: I) -> Result<CliAction>
where
    I: IntoIterator<Item = String>,
{
    let mut it = args.into_iter().skip(1);
    let mut list_connections = false;
    let mut connection: Option<String> = None;
    let mut query: Option<String> = None;
    let mut file: Option<String> = None;
    let mut format = OutputFormat::Table;
    let mut no_header = false;

    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(CliAction::Help),
            "-V" | "--version" => return Ok(CliAction::Version),
            "--update" | "update" => return parse_update_args(&mut it),
            "-l" | "--list-connections" => list_connections = true,
            "--no-header" | "-N" => no_header = true,
            "-c" | "--connection" => {
                let val = it
                    .next()
                    .ok_or_else(|| anyhow!("{arg} requires a connection name or ID."))?;
                connection = Some(val);
            }
            "-q" | "--query" => {
                let val = it
                    .next()
                    .ok_or_else(|| anyhow!("{arg} requires a SQL query string."))?;
                query = Some(val);
            }
            "-f" | "--file" => {
                let val = it
                    .next()
                    .ok_or_else(|| anyhow!("{arg} requires a .sql file path."))?;
                file = Some(val);
            }
            "--format" | "-o" => {
                let val = it
                    .next()
                    .ok_or_else(|| anyhow!("{arg} requires a format (table, csv, json, tsv)."))?;
                format = OutputFormat::parse(&val)?;
            }
            other => {
                return Err(anyhow!(
                    "Unknown argument '{other}'. Run 'rdbclient --help' for usage."
                ));
            }
        }
    }

    if list_connections {
        return Ok(CliAction::ListConnections);
    }

    Ok(CliAction::RunQuery {
        connection,
        query,
        file,
        format,
        no_header,
    })
}

pub fn help_text() -> &'static str {
    concat!(
        "RDBClient ",
        env!("CARGO_PKG_VERSION"),
        " - Cross-platform Multi-RDB TUI & CLI Client\n\n",
        "USAGE:\n",
        "  rdbclient                          Launch interactive TUI\n",
        "  rdbclient --list-connections       List saved connection profiles\n",
        "  rdbclient update [OPTIONS] [VER]   Update to latest or switch/rollback to a release\n",
        "  rdbclient -c <NAME|ID> -q <SQL>    Execute SQL and print results to stdout\n",
        "  rdbclient -c <NAME|ID> -f <FILE>   Execute .sql file and print results to stdout\n\n",
        "OPTIONS:\n",
        "  -l, --list-connections             List saved connection profiles\n",
        "  -c, --connection <NAME|ID>         Saved connection name or ID\n",
        "  -q, --query <SQL>                  SQL query to execute\n",
        "  -f, --file <PATH>                  Path to .sql file to execute\n",
        "      --format <FORMAT>              Output format: table (default), csv, json, tsv\n",
        "  -N, --no-header                    Omit column header row (table, csv, tsv)\n",
        "      --update                       Alias for 'rdbclient update'\n",
        "  -h, --help                         Print help\n",
        "  -V, --version                      Print version\n\n",
        "UPDATE OPTIONS:\n",
        "  rdbclient update                   Download and install latest release if newer\n",
        "  rdbclient update --check           Check whether a newer release is available\n",
        "  rdbclient update --list (-l)       List published GitHub releases\n",
        "  rdbclient update <VERSION>         Install/rollback to a specific version (e.g. v0.2.1)\n",
        "  rdbclient update --force           Reinstall even if already on the target version\n"
    )
}

pub fn find_profile<'a>(
    profiles: &'a [ConnectionProfile],
    selector: Option<&str>,
) -> Result<&'a ConnectionProfile> {
    if profiles.is_empty() {
        return Err(anyhow!(
            "No saved connections found. Launch 'rdbclient' to create a connection profile first."
        ));
    }
    let Some(sel) = selector.map(str::trim).filter(|s| !s.is_empty()) else {
        if profiles.len() == 1 {
            return Ok(&profiles[0]);
        }
        let names: Vec<&str> = profiles.iter().map(|p| p.name.as_str()).collect();
        return Err(anyhow!(
            "Multiple saved connections exist. Specify one with -c <NAME>: {}",
            names.join(", ")
        ));
    };

    profiles
        .iter()
        .find(|p| p.id == sel || p.name == sel)
        .or_else(|| profiles.iter().find(|p| p.name.eq_ignore_ascii_case(sel)))
        .ok_or_else(|| anyhow!("Saved connection '{sel}' not found."))
}

pub fn format_connections_list(profiles: &[ConnectionProfile]) -> String {
    if profiles.is_empty() {
        return "No saved connections.\n".to_string();
    }
    let mut out = String::new();
    for p in profiles {
        let target = if p.kind.is_file_based() {
            p.database.clone()
        } else {
            format!("{}:{}/{}", p.host, p.port, p.database)
        };
        let env = p
            .env_tag
            .badge()
            .map(|b| format!(" [{b}]"))
            .unwrap_or_default();
        let ro = if p.read_only { " [READ-ONLY]" } else { "" };
        let ssh = if p.ssh_enabled { " [SSH]" } else { "" };
        out.push_str(&format!(
            "{}\t{}\t{}{}{}{}\n",
            p.name,
            p.kind.short_tag(),
            target,
            env,
            ro,
            ssh
        ));
    }
    out
}

pub fn format_query_result(
    res: &QueryResult,
    format: OutputFormat,
    no_header: bool,
) -> Result<String> {
    if !res.is_select {
        return match format {
            OutputFormat::Json => {
                let obj = serde_json::json!({
                    "affected_rows": res.affected_rows,
                    "elapsed_ms": res.elapsed_ms,
                });
                Ok(format!("{}\n", serde_json::to_string_pretty(&obj)?))
            }
            _ => Ok(format!(
                "Affected rows: {} ({}ms)\n",
                res.affected_rows, res.elapsed_ms
            )),
        };
    }

    match format {
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            if !no_header {
                wtr.write_record(&res.columns)?;
            }
            for row in &res.rows {
                wtr.write_record(row)?;
            }
            let bytes = wtr.into_inner()?;
            Ok(String::from_utf8(bytes)?)
        }
        OutputFormat::Tsv => {
            let mut out = String::new();
            if !no_header {
                out.push_str(&res.columns.join("\t"));
                out.push('\n');
            }
            for row in &res.rows {
                out.push_str(&row.join("\t"));
                out.push('\n');
            }
            Ok(out)
        }
        OutputFormat::Json => {
            let mut objects = Vec::with_capacity(res.rows.len());
            for row in &res.rows {
                let mut map = serde_json::Map::new();
                for (i, col) in res.columns.iter().enumerate() {
                    let val = row.get(i).cloned().unwrap_or_default();
                    if val == "NULL" {
                        map.insert(col.clone(), serde_json::Value::Null);
                    } else {
                        map.insert(col.clone(), serde_json::Value::String(val));
                    }
                }
                objects.push(serde_json::Value::Object(map));
            }
            Ok(format!("{}\n", serde_json::to_string_pretty(&objects)?))
        }
        OutputFormat::Table => {
            if res.columns.is_empty() {
                return Ok("0 rows returned.\n".to_string());
            }
            let mut widths: Vec<usize> = res.columns.iter().map(|c| c.chars().count()).collect();
            for row in &res.rows {
                for (i, cell) in row.iter().enumerate() {
                    if let Some(w) = widths.get_mut(i) {
                        *w = (*w).max(cell.chars().count());
                    }
                }
            }
            let mut out = String::new();
            let format_row = |cells: &[String], widths: &[usize]| -> String {
                let parts: Vec<String> = widths
                    .iter()
                    .enumerate()
                    .map(|(i, &w)| {
                        let val = cells.get(i).map(|s| s.as_str()).unwrap_or("");
                        format!("{:<width$}", val, width = w)
                    })
                    .collect();
                format!(" {} \n", parts.join(" | "))
            };
            if !no_header {
                out.push_str(&format_row(&res.columns, &widths));
                let sep: Vec<String> = widths.iter().map(|&w| "-".repeat(w)).collect();
                out.push_str(&format!("-{}-\n", sep.join("-+-")));
            }
            for row in &res.rows {
                out.push_str(&format_row(row, &widths));
            }
            Ok(out)
        }
    }
}

pub async fn run_cli_with_store(action: CliAction, store: &ConfigStore) -> Result<()> {
    let mut stdout = std::io::stdout();
    match action {
        CliAction::Help => {
            stdout.write_all(help_text().as_bytes())?;
            stdout.flush()?;
            Ok(())
        }
        CliAction::Version => {
            writeln!(stdout, "rdbclient {}", env!("CARGO_PKG_VERSION"))?;
            Ok(())
        }
        CliAction::Update {
            check_only,
            list,
            force,
            version,
        } => {
            if list {
                let releases = crate::updater::list_releases().await?;
                if releases.is_empty() {
                    writeln!(stdout, "No releases found.")?;
                    return Ok(());
                }
                let current_tag = format!("v{}", crate::updater::CURRENT_VERSION);
                for rel in releases {
                    let marker = if rel.tag_name == current_tag {
                        " (current)"
                    } else {
                        ""
                    };
                    let pre = if rel.prerelease { " [prerelease]" } else { "" };
                    let date = rel
                        .published_at
                        .as_deref()
                        .map(|d| format!("  {d}"))
                        .unwrap_or_default();
                    writeln!(stdout, "{}{date}{pre}{marker}", rel.tag_name)?;
                }
                return Ok(());
            }

            if let Some(target_ver) = version {
                let tag = crate::updater::normalize_version_tag(&target_ver);
                let current_tag = format!("v{}", crate::updater::CURRENT_VERSION);
                if check_only {
                    let info = crate::updater::fetch_release_by_tag(&tag).await?;
                    writeln!(
                        stdout,
                        "Release {} is available (asset: {}, current: {current_tag}).",
                        info.version, info.asset_name
                    )?;
                    return Ok(());
                }
                if !force && tag == current_tag {
                    writeln!(
                        stdout,
                        "Already on version {current_tag}. Use --force to reinstall."
                    )?;
                    return Ok(());
                }
                writeln!(stdout, "Fetching release {tag}...")?;
                let info = crate::updater::fetch_release_by_tag(&tag).await?;
                writeln!(
                    stdout,
                    "Downloading {} ({})...",
                    info.version, info.asset_name
                )?;
                let ver = crate::updater::download_and_install(&info).await?;
                writeln!(stdout, "Installed version {ver} successfully.")?;
                return Ok(());
            }

            writeln!(
                stdout,
                "Checking for updates (current: v{})...",
                crate::updater::CURRENT_VERSION
            )?;
            let info = crate::updater::fetch_latest_release().await?;
            let has_newer =
                crate::updater::is_newer_version(&info.version, crate::updater::CURRENT_VERSION);

            if check_only {
                if has_newer {
                    writeln!(
                        stdout,
                        "Update available: {} (current: v{}). Run 'rdbclient update' to install.",
                        info.version,
                        crate::updater::CURRENT_VERSION
                    )?;
                } else {
                    writeln!(
                        stdout,
                        "Already on the latest version (v{}).",
                        crate::updater::CURRENT_VERSION
                    )?;
                }
                return Ok(());
            }

            if !force && !has_newer {
                writeln!(
                    stdout,
                    "Already on the latest version (v{}). Use --force to reinstall.",
                    crate::updater::CURRENT_VERSION
                )?;
                return Ok(());
            }

            writeln!(
                stdout,
                "Downloading {} ({})...",
                info.version, info.asset_name
            )?;
            let ver = crate::updater::download_and_install(&info).await?;
            writeln!(stdout, "Updated successfully to {ver}.")?;
            Ok(())
        }
        CliAction::ListConnections => {
            let profiles = store.load_connections()?;
            stdout.write_all(format_connections_list(&profiles).as_bytes())?;
            stdout.flush()?;
            Ok(())
        }
        CliAction::RunQuery {
            connection,
            query,
            file,
            format,
            no_header,
        } => {
            let sql = match (query, file) {
                (Some(q), _) => q,
                (None, Some(path)) => std::fs::read_to_string(&path)
                    .with_context(|| format!("Failed to read SQL file: {path}"))?,
                (None, None) => {
                    if !std::io::stdin().is_terminal() {
                        let mut buf = String::new();
                        std::io::stdin().read_to_string(&mut buf)?;
                        buf
                    } else {
                        return Err(anyhow!(
                            "No SQL provided. Pass -q <SQL>, -f <FILE>, or pipe SQL via stdin."
                        ));
                    }
                }
            };
            let sql_trimmed = sql.trim();
            if sql_trimmed.is_empty() {
                return Err(anyhow!("SQL query is empty."));
            }

            let profiles = store.load_connections()?;
            let profile = find_profile(&profiles, connection.as_deref())?.clone();

            if profile.read_only && !is_select_like_query(sql_trimmed) {
                return Err(anyhow!(
                    "Connection '{}' is Read-Only; only SELECT-like queries are allowed.",
                    profile.name
                ));
            }

            let _tunnel = if !profile.kind.is_file_based() && profile.ssh_enabled {
                Some(ssh::open_tunnel(&profile).await?)
            } else {
                None
            };
            let effective = match &_tunnel {
                Some(t) => ssh::tunneled_profile(&profile, t.local_port),
                None => profile,
            };

            let driver = connect_driver(&effective).await?;
            let result = driver.execute_query(sql_trimmed).await?;
            let rendered = format_query_result(&result, format, no_header)?;
            stdout.write_all(rendered.as_bytes())?;
            stdout.flush()?;
            Ok(())
        }
    }
}
