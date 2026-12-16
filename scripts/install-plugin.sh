#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PLUGIN_NAME="antigravity-terminal"
DEST_DIR="${HOME}/.gemini/config/plugins/${PLUGIN_NAME}"

echo "Building UI bundle..."
(cd "${ROOT_DIR}/ui" && npm run build)

echo "Building Rust release binary..."
(cd "${ROOT_DIR}" && cargo build --release --offline)

echo "Installing plugin to ${DEST_DIR}..."
mkdir -p "${DEST_DIR}/bin" "${DEST_DIR}/assets" "${DEST_DIR}/skills/antigravity-terminal"

cp "${ROOT_DIR}/plugin/plugin.json" "${DEST_DIR}/plugin.json"
cp "${ROOT_DIR}/plugin/mcp_config.json" "${DEST_DIR}/mcp_config.json"
cp "${ROOT_DIR}/plugin/assets/logo.svg" "${DEST_DIR}/assets/logo.svg"
cp "${ROOT_DIR}/plugin/skills/antigravity-terminal/SKILL.md" "${DEST_DIR}/skills/antigravity-terminal/SKILL.md"
cp "${ROOT_DIR}/target/release/antigravity-terminal" "${DEST_DIR}/bin/antigravity-terminal"
chmod +x "${DEST_DIR}/bin/antigravity-terminal"

echo "Installed ${PLUGIN_NAME} to ${DEST_DIR}"
