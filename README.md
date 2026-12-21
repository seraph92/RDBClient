# RDBClient

[English](README.md) | [한국어](README.ko.md)

A cross-platform, beginner-friendly yet VIM-capable terminal-based multi-RDB client written in Rust.

![RDBClient Demo](docs/demo.svg)

> **Standalone Binary**: RDBClient compiles into a single self-contained executable (`rdbclient` / `rdbclient.exe`) with no external database client or runtime dependencies required (only your system `ssh` client is used if SSH tunneling is enabled).
> **Default Language**: The UI starts in **English** by default. You can switch to **Korean (`한국어`)** anytime in **Settings** (`Alt+U` or `F10`, or `s` on the Connections screen) → `Language`.

## Supported Databases
- **PostgreSQL** (`sqlx`)
- **MySQL / MariaDB** (`sqlx`)
- **SQLite** (with built-in File Open dialog)
- **Oracle Database** (`oracledb` Thin mode — no Oracle Instant Client required)

## Key Features
- **Multi-Tab SQL Editor**: Switch between **TEXT** and **VIM** modes (`F3` / `Alt+G`), automatic session persistence, SQL formatting (`Alt+F`), and right-border scrollbars on all scrollable panels.
- **VIM Mode Power Features**:
  - Motions, operators, visual selection (`v`/`V`), and text objects (`dt;`, `ct;`, `diw`, `ciw`, `u`).
  - Search with `/` (`n`/`N`), word-under-cursor search with `*`/`#`, plus persistent `:set ic`/`:set noic` (`ignorecase`) and `:set hls`/`:set nohls` (`hlsearch`) / `:noh`.
  - Command-line (`:`): `:w`, `:w <path>`, `:wq`, `:e`, `:e <path>`, `:q`, `:q!`, `:tabnew`, `:bd`, `:fmt`, `:<line>`.
- **Real-Time Context-Aware SQL Autocomplete**: Live suggestions as you type (`.`, identifiers) plus manual `Ctrl+Space` trigger for keywords, schemas, tables (including comma-separated `FROM a, b` aliases), and columns. Accepts with `Tab` by default (`Enter` acceptance configurable in Settings).
- **Transactions & Safety Guards**: Per-connection `Read-Only` mode, `Auto-Commit ON/OFF` (`Alt+A`), `COMMIT` (`Alt+M`), `ROLLBACK` (`Alt+Z`), destructive SQL confirmation, and color-coded `PROD` / `STG` / `DEV` environment badges.
- **Execution Control & Analysis**: Cancel running queries with `Esc` or `Ctrl+C`, one-click `EXPLAIN` execution plan (`Alt+I`), and automatic query paging.
- **Schema Explorer & DDL**: Real-time table filter (`/`), column/index inspection, Table DDL export (`x`/`d`), and `INSERT`/`UPDATE` template generation (`i`/`u`).
- **Results Grid**: In-grid search (`/` · `n`/`N`), column sorting (`s`), Row Detail popup with JSON pretty-printing (`Enter`), row/cell copy (`y`/`Y`/`Alt+C`/mouse drag), and CSV/JSON export (`x` with Save Path Picker dialog).
- **Antigravity / SSH Terminal Friendly**: `OSC 52` + `tmux` passthrough + local OS clipboard (`pbcopy` / `wl-copy` / `xclip` / `clip`), plus `F12` toggle between App Mouse Capture and Terminal Native Mouse Selection.
- **SSH Tunneling**: Built-in `ssh -N -L` local port forwarding per connection profile.
- **Auto-Update & Rollback**: Checks GitHub Releases asynchronously on TUI startup and prompts to download, verify SHA-256, and restart in place (`y` / `n`), or manage versions via `rdbclient update` (`--check`, `--list`, `<VERSION>`, `--force`).
- **Bilingual UI & Keymap Presets**: English / Korean UI and `Antigravity Remote`, `macOS`, `Linux`, `Windows`, or custom keybindings.

## Installation & Uninstallation

### macOS / Linux
```bash
# Quick one-line install from GitHub Releases (no Rust toolchain required)
curl -fsSL https://raw.githubusercontent.com/seraph92/RDBClient/main/install.sh | bash

# Or build and install from local clone (auto-selects /usr/local/bin or ~/.local/bin)
./install.sh

# Install to a custom directory or system-wide
./install.sh /opt/bin
./install.sh --system
```

Self-update & rollback:
```bash
rdbclient update            # Update to the latest release
rdbclient update --check    # Check if a newer release is available
rdbclient update --list     # List published releases
rdbclient update v0.2.1     # Switch/rollback to a specific version
rdbclient update --force    # Reinstall even on the same version
```

Uninstall:
```bash
./scripts/uninstall.sh          # Remove binary only (preserves config)
./scripts/uninstall.sh --purge  # Remove binary and saved config/history
```

### Windows (PowerShell)
```powershell
# Quick one-line install from GitHub Releases (%LOCALAPPDATA%\Programs\RDBClient)
irm https://raw.githubusercontent.com/seraph92/RDBClient/main/scripts/install.ps1 | iex

# Or build locally / install from GitHub Releases in a cloned repo
.\scripts\install.ps1
.\scripts\install.ps1 -FromRelease
```

Uninstall:
```powershell
.\scripts\uninstall.ps1         # Remove binary and PATH entry (preserves config)
.\scripts\uninstall.ps1 -Purge  # Remove binary, PATH entry, and config
```

## Default Keybindings (`Antigravity Remote` preset)
| Scope | Key | Action |
|---|---|---|
| Global | `Alt+1` / `Alt+2` / `Alt+3` | Focus Explorer / Editor / Results |
| Global | `Alt+U` (`F10`) | Settings & Keybindings |
| Global | `Alt+K` (`F1`, `?`) | Shortcut Help |
| Global | `Alt+H` | DB SQL Syntax Help |
| Global | `F12` | Toggle Terminal Mouse Mode (native Copy) |
| Editor | `Alt+R` (`F5`) / `Alt+Enter` (`F6`) | Run All / Run Current Line |
| Editor | `Ctrl+Space` | Trigger SQL Autocomplete |
| Editor | `Alt+I` | Execution Plan (`EXPLAIN`) |
| Editor | `Alt+A` / `Alt+M` / `Alt+Z` | Toggle Auto-Commit / COMMIT / ROLLBACK |
| Explorer | `/` / `p` / `i` / `u` | Filter / Preview / INSERT or UPDATE template |
| Results | `/` / `s` / `Enter` / `y` / `Y` / `x` | Search / Sort / Row Detail / Copy Row or Cell / Export |

> Switch between `Antigravity Remote`, `macOS`, `Linux`, and `Windows` presets or customize any shortcut in Settings (`Alt+U` or `F10`).

## Additional Documentation
- [Architecture & Design Docs Index](docs/README.md)
- [Security Policy](SECURITY.md)

## CLI Batch Mode (Stdout Export)
You can also execute SQL queries non-interactively using any saved connection profile and export the output directly to `stdout`:

```bash
# List saved connection profiles
rdbclient --list-connections

# Execute a query and print as an aligned table (default), csv, json, or tsv
rdbclient -c prod-analytics -q "SELECT id, name FROM users LIMIT 10"
rdbclient -c prod-analytics -q "SELECT id, name FROM users" --format csv > users.csv
rdbclient -c prod-analytics -f report.sql --format json
echo "SELECT COUNT(*) AS cnt FROM orders;" | rdbclient -c prod-analytics --format tsv

# When running directly via Cargo without installing, pass arguments after `--`
cargo run --release -- -c prod-analytics -q "SELECT id, name FROM users" --format tsv
```

### Using `tsv` Output in Shell Scripts
```bash
# Omit the header row with `--no-header` (`-N`) and parse tab-separated columns in bash/zsh
rdbclient -c prod-analytics -q "SELECT id, name FROM users" --format tsv --no-header \
  | while IFS=$'\t' read -r id name; do
      echo "User #$id: $name"
    done
```

## Development & Testing
```bash
cargo test
cargo build --release
```

## License
Licensed under the [MIT License](LICENSE). See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for third-party crate attributions.
