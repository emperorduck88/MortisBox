#!/usr/bin/env bash
set -euo pipefail

REPO="emperorduck88/MortisBox"
APP_NAME="MortisBox.app"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "Error: This script is for macOS only." >&2
  echo "For Windows, run: irm https://raw.githubusercontent.com/${REPO}/main/install.ps1 | iex" >&2
  exit 1
fi

# Let user pick install directory via native macOS folder dialog (defaults to /Applications)
if [[ -n "${MORTISBOX_INSTALL_DIR:-}" ]]; then
  INSTALL_DIR="${MORTISBOX_INSTALL_DIR%/}"
elif [[ -z "${SSH_CONNECTION:-}" ]] && command -v osascript >/dev/null 2>&1; then
  echo "Please select the installation folder in the dialog (default: /Applications)..."
  set +e
  PICKED_DIR="$(osascript -e 'POSIX path of (choose folder with prompt "Select installation folder for MortisBox.app (recommended: Applications)" default location (POSIX file "/Applications"))' 2>/dev/null)"
  PICK_STATUS=$?
  set -e
  if [[ $PICK_STATUS -ne 0 || -z "$PICKED_DIR" ]]; then
    echo "Installation cancelled."
    exit 0
  fi
  INSTALL_DIR="${PICKED_DIR%/}"
else
  INSTALL_DIR="/Applications"
fi

# Detect native CPU architecture (handle Rosetta 2 shells on Apple Silicon)
RAW_ARCH="$(uname -m)"
if [[ "$RAW_ARCH" == "arm64" || "$RAW_ARCH" == "aarch64" ]]; then
  ARCH="aarch64"
elif [[ "$RAW_ARCH" == "x86_64" ]]; then
  if [[ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" == "1" ]]; then
    ARCH="aarch64"
  else
    ARCH="x64"
  fi
else
  echo "Error: Unsupported macOS architecture: ${RAW_ARCH}" >&2
  exit 1
fi

# Resolve latest release tag without hitting GitHub API rate limits
if [[ -n "${MORTISBOX_VERSION:-}" ]]; then
  TAG="v${MORTISBOX_VERSION#v}"
else
  echo "Checking latest MortisBox release..."
  FINAL_URL="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/${REPO}/releases/latest")"
  TAG="${FINAL_URL##*/}"
  if [[ -z "$TAG" || "$TAG" == "latest" || "$TAG" == "releases" ]]; then
    echo "Error: Failed to resolve latest release tag from ${FINAL_URL}" >&2
    exit 1
  fi
fi

TAG_VER="${TAG#v}"
ASSET_VER="${TAG_VER%%-*}"
ASSET_NAME="MortisBox_${ASSET_VER}_${ARCH}.dmg"
DOWNLOAD_URL="https://github.com/${REPO}/releases/download/${TAG}/${ASSET_NAME}"

TMP_DIR="$(mktemp -d)"
MOUNT_DIR="${TMP_DIR}/mount"
DMG_PATH="${TMP_DIR}/${ASSET_NAME}"
mkdir -p "$MOUNT_DIR"

cleanup() {
  if mount | grep -Fq "$MOUNT_DIR"; then
    hdiutil detach "$MOUNT_DIR" -quiet || hdiutil detach "$MOUNT_DIR" -force -quiet || true
  fi
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT

echo "Downloading MortisBox ${TAG} (${ARCH})..."
curl -fL --progress-bar "$DOWNLOAD_URL" -o "$DMG_PATH"

echo "Mounting disk image..."
hdiutil attach -nobrowse -readonly -mountpoint "$MOUNT_DIR" "$DMG_PATH" >/dev/null

SRC_APP="${MOUNT_DIR}/${APP_NAME}"
if [[ ! -d "$SRC_APP" ]]; then
  echo "Error: ${APP_NAME} not found inside ${ASSET_NAME}" >&2
  exit 1
fi

# Gracefully quit running MortisBox before replacing the app bundle
if pgrep -x "mortisbox" >/dev/null 2>&1 || pgrep -x "MortisBox" >/dev/null 2>&1; then
  echo "Closing running MortisBox instance..."
  osascript -e 'quit app "MortisBox"' >/dev/null 2>&1 || true
  sleep 1
fi

DEST_APP="${INSTALL_DIR}/${APP_NAME}"
echo "Installing to ${DEST_APP}..."

if [[ -w "$INSTALL_DIR" ]]; then
  rm -rf "$DEST_APP"
  ditto "$SRC_APP" "$DEST_APP"
  xattr -cr "$DEST_APP" 2>/dev/null || true
else
  echo "Administrator permission is required to write to ${INSTALL_DIR}."
  sudo rm -rf "$DEST_APP"
  sudo ditto "$SRC_APP" "$DEST_APP"
  sudo xattr -cr "$DEST_APP" 2>/dev/null || true
fi

echo ""
echo "MortisBox ${TAG} (${ARCH}) installed to: ${DEST_APP}"
echo "You can now open MortisBox, or run:"
echo "  open \"${DEST_APP}\""
