#!/usr/bin/env bash
# macOS 및 Linux 환경에서 RDBClient를 설치하는 스크립트

set -euo pipefail

REPO="seraph92/RDBClient"
BIN_NAME="rdbclient"
INSTALL_DIR="${RDBCLIENT_INSTALL_DIR:-$HOME/.local/bin}"
FROM_RELEASE=false
VERSION="latest"
SYSTEM_INSTALL=false

usage() {
  cat <<'EOF'
Usage: install.sh [OPTIONS]

Options:
  --system             Install to /usr/local/bin (may require sudo)
  --prefix <dir>       Install binary into <dir> (default: ~/.local/bin)
  --from-release       Download prebuilt binary from GitHub Releases
  --version <tag>      Release tag to download (e.g. v0.1.0, default: latest)
  -h, --help           Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --system)
      SYSTEM_INSTALL=true
      INSTALL_DIR="/usr/local/bin"
      shift
      ;;
    --prefix)
      [[ $# -lt 2 ]] && { echo "Error: --prefix requires a directory" >&2; exit 1; }
      INSTALL_DIR="$2"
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
    *)
      echo "Unknown option: $1" >&2
      usage
      exit 1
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

install_binary() {
  local src="$1"
  local dest="$INSTALL_DIR/$BIN_NAME"

  if [[ ! -d "$INSTALL_DIR" ]]; then
    if [[ "$SYSTEM_INSTALL" == true ]] && [[ ! -w "$(dirname "$INSTALL_DIR")" ]]; then
      sudo mkdir -p "$INSTALL_DIR"
    else
      mkdir -p "$INSTALL_DIR"
    fi
  fi

  if [[ -w "$INSTALL_DIR" ]]; then
    install -m 755 "$src" "$dest"
  else
    echo "Installing to $INSTALL_DIR requires elevated permissions..."
    sudo install -m 755 "$src" "$dest"
  fi
  echo "Installed $BIN_NAME -> $dest"
}

PROJECT_ROOT=""
if [[ -n "${BASH_SOURCE[0]:-}" ]] && [[ -f "${BASH_SOURCE[0]}" ]]; then
  SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
  PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
fi

if [[ "$FROM_RELEASE" == false ]] && [[ -n "$PROJECT_ROOT" ]] && [[ -f "$PROJECT_ROOT/Cargo.toml" ]] && command -v cargo >/dev/null 2>&1; then
  echo "Building $BIN_NAME from local source ($PROJECT_ROOT)..."
  (cd "$PROJECT_ROOT" && cargo build --release)
  install_binary "$PROJECT_ROOT/target/release/$BIN_NAME"
else
  TARGET="$(detect_target)"
  ARCHIVE="${BIN_NAME}-${TARGET}.tar.gz"
  if [[ "$VERSION" == "latest" ]]; then
    URL="https://github.com/${REPO}/releases/latest/download/${ARCHIVE}"
  else
    URL="https://github.com/${REPO}/releases/download/${VERSION}/${ARCHIVE}"
  fi

  TMP_DIR="$(mktemp -d)"
  trap 'rm -rf "$TMP_DIR"' EXIT

  echo "Downloading $URL ..."
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL "$URL" -o "$TMP_DIR/$ARCHIVE"
  elif command -v wget >/dev/null 2>&1; then
    wget -qO "$TMP_DIR/$ARCHIVE" "$URL"
  else
    echo "Error: curl or wget is required to download releases." >&2
    exit 1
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
    echo ""
    echo "Note: $INSTALL_DIR is not in your PATH."
    echo "Add it to your shell profile (~/.zshrc or ~/.bashrc):"
    echo "  export PATH=\"$INSTALL_DIR:\$PATH\""
    ;;
esac
