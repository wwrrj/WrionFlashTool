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

if [[ -d src-tauri/icons/AppIcon.icon ]] && xcrun --find actool >/dev/null 2>&1; then
  echo "==> Compiling macOS Liquid Glass AppIcon"
  ICON_TMP="$(mktemp -d -t wrion-icon.XXXXXX)"
  trap 'rm -rf "$ICON_TMP"' EXIT
  if xcrun actool src-tauri/icons/AppIcon.icon \
    --compile "$ICON_TMP" \
    --output-format human-readable-text \
    --warnings --errors \
    --output-partial-info-plist "$ICON_TMP/partial-Info.plist" \
    --app-icon AppIcon \
    --include-all-app-icons \
    --enable-on-demand-resources NO \
    --development-region en \
    --target-device mac \
    --minimum-deployment-target 11.0 \
    --platform macosx; then
    cp "$ICON_TMP/Assets.car" src-tauri/icons/Assets.car
    cp "$ICON_TMP/AppIcon.icns" src-tauri/icons/AppIcon.icns
  else
    echo "WARN: current actool does not support .icon bundles; reusing precompiled Assets.car / AppIcon.icns"
  fi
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
