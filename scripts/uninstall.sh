#!/usr/bin/env bash
# macOS 및 Linux 환경에서 RDBClient를 제거하는 스크립트

set -euo pipefail

BIN_NAME="rdbclient"
PURGE=false
CUSTOM_DIR="${RDBCLIENT_INSTALL_DIR:-}"

usage() {
  cat <<'EOF'
Usage: uninstall.sh [OPTIONS]

Options:
  --prefix <dir>   Remove binary from <dir> as well
  --purge          Also remove saved configuration, history, and query files
  -h, --help       Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --prefix)
      [[ $# -lt 2 ]] && { echo "Error: --prefix requires a directory" >&2; exit 1; }
      CUSTOM_DIR="$2"
      shift 2
      ;;
    --purge)
      PURGE=true
      shift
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

removed_any=false
CANDIDATE_DIRS=("$HOME/.local/bin" "/usr/local/bin")
if [[ -n "$CUSTOM_DIR" ]]; then
  CANDIDATE_DIRS=("$CUSTOM_DIR" "${CANDIDATE_DIRS[@]}")
fi

for dir in "${CANDIDATE_DIRS[@]}"; do
  target="$dir/$BIN_NAME"
  if [[ -e "$target" || -L "$target" ]]; then
    if [[ -w "$dir" ]]; then
      rm -f "$target"
    else
      echo "Removing $target requires elevated permissions..."
      sudo rm -f "$target"
    fi
    echo "Removed $target"
    removed_any=true
  fi
done

if [[ "$removed_any" == false ]]; then
  echo "$BIN_NAME binary was not found in standard install directories."
fi

OS="$(uname -s)"
if [[ "$OS" == "Darwin" ]]; then
  CONFIG_DIR="$HOME/Library/Application Support/rdbclient"
else
  CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/rdbclient"
fi

if [[ "$PURGE" == true ]]; then
  if [[ -d "$CONFIG_DIR" ]]; then
    rm -rf "$CONFIG_DIR"
    echo "Removed configuration directory: $CONFIG_DIR"
  fi
else
  if [[ -d "$CONFIG_DIR" ]]; then
    echo "Preserved configuration directory: $CONFIG_DIR (use --purge to remove)"
  fi
fi

echo "Uninstall complete."
