#!/usr/bin/env bash
# Build the patched fastboot (byte-level transfer progress) on macOS.
#
# Requirements (Homebrew):
#   brew install cmake pkg-config protobuf brotli lz4 zstd pcre2 libusb fmt go
#
# Uses upstream android-tools' own CMake build (it supports macOS), applies the
# patch to vendor/core after configure (configure re-applies android-tools' own
# patches and would otherwise reset the submodule), and builds only fastboot.
#
# Output: <workdir>/build/vendor/fastboot. With --install it replaces
# src-tauri/resources/platform-tools-macos/fastboot.
#
# Note: Google's binary is a signed x86_64+arm64 universal build. This one is
# built for the current machine's architecture and ad-hoc signed; build on
# both architectures and `lipo -create` them if you need a universal binary.
set -euo pipefail

WORKDIR="${WORKDIR:-$HOME/fastboot-src}"
INSTALL=0
[[ "${1:-}" == "--install" ]] && INSTALL=1

ANDROID_TOOLS_REPO="https://github.com/nmeum/android-tools"
ANDROID_TOOLS_COMMIT="376103af28f505d73b3a7fceec21d3c3af549c43"   # platform-tools 37.0.1

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
PATCH="$HERE/patches/0001-fastboot-byte-level-transfer-progress.patch"

if [[ ! -d "$WORKDIR/.git" ]]; then
	git clone "$ANDROID_TOOLS_REPO" "$WORKDIR"
fi
git -C "$WORKDIR" fetch --depth 1 origin "$ANDROID_TOOLS_COMMIT" || true
git -C "$WORKDIR" checkout -q "$ANDROID_TOOLS_COMMIT"
git -C "$WORKDIR" submodule update --init --depth 1

cmake -S "$WORKDIR" -B "$WORKDIR/build" -DCMAKE_BUILD_TYPE=Release \
	-DANDROID_TOOLS_USE_BUNDLED_FMT=ON

if ! git -C "$WORKDIR/vendor/core" apply --check --reverse "$PATCH" 2>/dev/null; then
	git -C "$WORKDIR/vendor/core" apply "$PATCH"
fi
# transfer_progress.cpp is new: add it to android-tools' fastboot source list
grep -q transfer_progress.cpp "$WORKDIR/vendor/CMakeLists.fastboot.txt" || \
	sed -i '' 's#core/fastboot/util.cpp)#core/fastboot/util.cpp\
	core/fastboot/transfer_progress.cpp)#' "$WORKDIR/vendor/CMakeLists.fastboot.txt"
cmake "$WORKDIR/build" >/dev/null

cmake --build "$WORKDIR/build" --target fastboot -j "$(sysctl -n hw.ncpu)"
OUT="$WORKDIR/build/vendor/fastboot"
strip "$OUT"
codesign --force --sign - "$OUT"
"$OUT" --version

if [[ $INSTALL == 1 ]]; then
	cp "$OUT" "$REPO/src-tauri/resources/platform-tools-macos/fastboot"
	echo "Installed into src-tauri/resources/platform-tools-macos/"
fi
