#!/usr/bin/env bash
# Build WrionFlashTool.app (Rust + Tauri v2) on macOS.
#   ./build-macos.sh              当前 CPU 架构
#   ./build-macos.sh --universal  Apple Silicon + Intel 通用版（需要 rustup target add x86_64-apple-darwin aarch64-apple-darwin）
set -euo pipefail
cd "$(dirname "$0")"

TARGET_ARGS=()
OUT_DIR="src-tauri/target/release/bundle"
if [[ "${1:-}" == "--universal" ]]; then
  TARGET_ARGS=(--target universal-apple-darwin)
  OUT_DIR="src-tauri/target/universal-apple-darwin/release/bundle"
elif [[ "${1:-}" == "--target" && -n "${2:-}" ]]; then
  TARGET_ARGS=(--target "$2")
  OUT_DIR="src-tauri/target/$2/release/bundle"
fi

PNPM=(pnpm)
if ! command -v pnpm >/dev/null 2>&1; then
  PNPM=(corepack pnpm)
fi

echo "==> Building frontend"
"${PNPM[@]}" --dir frontend install --frozen-lockfile
"${PNPM[@]}" --dir frontend build

echo "==> Building WrionFlashTool.app"
(cd src-tauri && cargo tauri build ${TARGET_ARGS[@]+"${TARGET_ARGS[@]}"})

mkdir -p dist
rm -rf dist/WrionFlashTool.app
cp -R "$OUT_DIR/macos/WrionFlashTool.app" dist/
cp "$OUT_DIR"/dmg/*.dmg dist/ 2>/dev/null || true
echo "OK: dist/WrionFlashTool.app"
echo "未签名的应用首次打开时，请在 Finder 里右键 → 打开（或到“系统设置 → 隐私与安全性”里允许）。"
