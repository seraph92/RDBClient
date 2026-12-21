#!/usr/bin/env bash
# macOS 및 Linux 환경에서 RDBClient를 원격(curl | bash) 또는 로컬 소스로 설치하는 스크립트

set -euo pipefail

REPO="seraph92/RDBClient"
BIN_NAME="rdbclient"
EXPLICIT_INSTALL_DIR=""
INSTALL_DIR="${RDBCLIENT_INSTALL_DIR:-${INSTALL_DIR:-}}"
FROM_RELEASE=false
VERSION="latest"
SYSTEM_INSTALL=false

if [[ -n "$INSTALL_DIR" ]]; then
  EXPLICIT_INSTALL_DIR="$INSTALL_DIR"
fi

usage() {
  cat <<'EOF'
Usage: install.sh [INSTALL_DIR] [OPTIONS]

Arguments:
  INSTALL_DIR          Optional target directory for installing rdbclient

Environment variables:
  RDBCLIENT_INSTALL_DIR  Target install directory (takes precedence over auto-detection)
  INSTALL_DIR            Alias for RDBCLIENT_INSTALL_DIR

Options:
  --system             Install to /usr/local/bin (may require sudo)
  --prefix <dir>       Install binary into <dir>
  --from-release       Download prebuilt binary from GitHub Releases
  --version <tag>      Release tag to download (e.g. v0.2.1, default: latest)
  -h, --help           Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --system)
      SYSTEM_INSTALL=true
      EXPLICIT_INSTALL_DIR="/usr/local/bin"
      shift
      ;;
    --prefix)
      [[ $# -lt 2 ]] && { echo "Error: --prefix requires a directory" >&2; exit 1; }
      EXPLICIT_INSTALL_DIR="$2"
      shift 2
      ;;
    --from-release)
      FROM_RELEASE=true
      shift
      ;;
    --version)
      [[ $# -lt 2 ]] && { echo "Error: --version requires a tag" >&2; exit 1; }
      VERSION="$2"
      FROM_RELEASE=true
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    -*)
      echo "Unknown option: $1" >&2
      usage
      exit 1
      ;;
    *)
      if [[ -z "$EXPLICIT_INSTALL_DIR" ]]; then
        EXPLICIT_INSTALL_DIR="$1"
        shift
      else
        echo "Unknown argument: $1" >&2
        usage
        exit 1
      fi
      ;;
  esac
done

detect_target() {
  local os arch
  os="$(uname -s)"
  arch="$(uname -m)"

  case "$os" in
    Darwin)
      case "$arch" in
        arm64|aarch64) echo "aarch64-apple-darwin" ;;
        x86_64)        echo "x86_64-apple-darwin" ;;
        *) echo "Unsupported macOS architecture: $arch" >&2; exit 1 ;;
      esac
      ;;
    Linux)
      case "$arch" in
        x86_64|amd64)  echo "x86_64-unknown-linux-gnu" ;;
        arm64|aarch64) echo "aarch64-unknown-linux-gnu" ;;
        *) echo "Unsupported Linux architecture: $arch" >&2; exit 1 ;;
      esac
      ;;
    *)
      echo "Unsupported OS: $os (Use install.ps1 on Windows)" >&2
      exit 1
      ;;
  esac
}

download_file() {
  local url="$1"
  local dest="$2"
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL "$url" -o "$dest"
  elif command -v wget >/dev/null 2>&1; then
    wget -qO "$dest" "$url"
  else
    echo "Error: curl or wget is required to download releases." >&2
    exit 1
  fi
}

verify_checksum() {
  local archive_path="$1"
  local checksum_path="$2"
  local expected actual

  expected="$(awk '{print $1}' "$checksum_path" | head -n 1 | tr '[:upper:]' '[:lower:]')"
  if [[ -z "$expected" ]]; then
    echo "Error: checksum file is empty: $checksum_path" >&2
    exit 1
  fi

  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$archive_path" | awk '{print $1}' | tr '[:upper:]' '[:lower:]')"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 "$archive_path" | awk '{print $1}' | tr '[:upper:]' '[:lower:]')"
  elif command -v openssl >/dev/null 2>&1; then
    actual="$(openssl dgst -sha256 "$archive_path" | awk '{print $NF}' | tr '[:upper:]' '[:lower:]')"
  else
    echo "Error: sha256sum, shasum, or openssl is required for checksum verification." >&2
    exit 1
  fi

  if [[ "$actual" != "$expected" ]]; then
    echo "Error: SHA-256 checksum mismatch!" >&2
    echo "  Expected: $expected" >&2
    echo "  Actual:   $actual" >&2
    exit 1
  fi
  echo "Verified SHA-256 checksum."
}

ensure_profile_path() {
  local dir="$1"
  local profile="$HOME/.profile"
  local line="export PATH=\"\$HOME/.local/bin:\$PATH\""

  if [[ "$dir" != "$HOME/.local/bin" ]]; then
    line="export PATH=\"$dir:\$PATH\""
  fi

  if [[ -f "$profile" ]] && grep -qF "$line" "$profile"; then
    return 0
  fi

  printf '\n%s\n' "$line" >> "$profile"
  echo "Added $dir to PATH in $profile"
}

try_install_to() {
  local src="$1"
  local dir="$2"
  local allow_sudo="$3"
  local dest="$dir/$BIN_NAME"

  if [[ ! -d "$dir" ]]; then
    if mkdir -p "$dir" 2>/dev/null; then
      :
    elif [[ "$allow_sudo" == true ]] && command -v sudo >/dev/null 2>&1; then
      sudo mkdir -p "$dir" || return 1
    else
      return 1
    fi
  fi

  if [[ -w "$dir" ]]; then
    install -m 755 "$src" "$dest" || return 1
  elif [[ "$allow_sudo" == true ]] && command -v sudo >/dev/null 2>&1; then
    echo "Installing to $dir requires elevated permissions..."
    sudo install -m 755 "$src" "$dest" || return 1
  else
    return 1
  fi

  INSTALL_DIR="$dir"
  echo "Installed $BIN_NAME -> $dest"
  return 0
}

install_binary() {
  local src="$1"

  if [[ -n "$EXPLICIT_INSTALL_DIR" ]]; then
    if ! try_install_to "$src" "$EXPLICIT_INSTALL_DIR" true; then
      echo "Error: failed to install $BIN_NAME to $EXPLICIT_INSTALL_DIR" >&2
      exit 1
    fi
    return 0
  fi

  if [[ "$SYSTEM_INSTALL" == true ]]; then
    if ! try_install_to "$src" "/usr/local/bin" true; then
      echo "Error: failed to install $BIN_NAME to /usr/local/bin" >&2
      exit 1
    fi
    return 0
  fi

  # root이거나 /usr/local/bin 쓰기 가능 또는 sudo 가능하면 /usr/local/bin 설치 시도 (sudo 실패 시 ~/.local/bin 폴백)
  if [[ "$(id -u)" -eq 0 ]] || [[ -w "/usr/local/bin" ]]; then
    if try_install_to "$src" "/usr/local/bin" false; then
      return 0
    fi
  elif command -v sudo >/dev/null 2>&1; then
    if sudo -n true 2>/dev/null || [[ -t 0 ]]; then
      if try_install_to "$src" "/usr/local/bin" true; then
        return 0
      fi
      echo "Warning: sudo install to /usr/local/bin failed; falling back to $HOME/.local/bin." >&2
    fi
  fi

  if ! try_install_to "$src" "$HOME/.local/bin" false; then
    echo "Error: failed to install $BIN_NAME to $HOME/.local/bin" >&2
    exit 1
  fi
}

PROJECT_ROOT=""
if [[ -n "${BASH_SOURCE[0]:-}" ]] && [[ -f "${BASH_SOURCE[0]}" ]]; then
  SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
  if [[ -f "$SCRIPT_DIR/Cargo.toml" ]]; then
    PROJECT_ROOT="$SCRIPT_DIR"
  elif [[ -f "$SCRIPT_DIR/../Cargo.toml" ]]; then
    PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
  fi
fi

if [[ "$FROM_RELEASE" == false ]] && [[ -n "$PROJECT_ROOT" ]] && [[ -f "$PROJECT_ROOT/Cargo.toml" ]] && command -v cargo >/dev/null 2>&1; then
  echo "Building $BIN_NAME from local source ($PROJECT_ROOT)..."
  (cd "$PROJECT_ROOT" && cargo build --release)
  install_binary "$PROJECT_ROOT/target/release/$BIN_NAME"
else
  TARGET="$(detect_target)"
  ARCHIVE="${BIN_NAME}-${TARGET}.tar.gz"
  if [[ "$VERSION" == "latest" ]]; then
    BASE_URL="https://github.com/${REPO}/releases/latest/download"
  else
    BASE_URL="https://github.com/${REPO}/releases/download/${VERSION}"
  fi
  URL="${BASE_URL}/${ARCHIVE}"
  CHECKSUM_URL="${URL}.sha256"

  TMP_DIR="$(mktemp -d)"
  trap 'rm -rf "$TMP_DIR"' EXIT

  echo "Downloading $URL ..."
  download_file "$URL" "$TMP_DIR/$ARCHIVE"

  if download_file "$CHECKSUM_URL" "$TMP_DIR/${ARCHIVE}.sha256" 2>/dev/null; then
    verify_checksum "$TMP_DIR/$ARCHIVE" "$TMP_DIR/${ARCHIVE}.sha256"
  else
    echo "Warning: checksum file not found at $CHECKSUM_URL; skipping SHA-256 verification." >&2
  fi

  tar -xzf "$TMP_DIR/$ARCHIVE" -C "$TMP_DIR"
  if [[ ! -f "$TMP_DIR/$BIN_NAME" ]]; then
    echo "Error: $BIN_NAME binary not found inside $ARCHIVE" >&2
    exit 1
  fi
  install_binary "$TMP_DIR/$BIN_NAME"
fi

case ":$PATH:" in
  *":$INSTALL_DIR:"*)
    echo "Run '$BIN_NAME' to start RDBClient."
    ;;
  *)
    ensure_profile_path "$INSTALL_DIR"
    echo ""
    echo "Note: $INSTALL_DIR is not currently in your PATH."
    echo "Restart your shell or run:"
    echo "  source ~/.profile"
    echo "Then run '$BIN_NAME' to start RDBClient."
    ;;
esac
