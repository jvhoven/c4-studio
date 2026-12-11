#!/usr/bin/env bash
# Cross-compiles C4 Studio for Windows from WSL.
#
# GPUI's Windows renderer (gpui_renderer_d3d11) embeds HLSL shaders that must
# be compiled with Microsoft's fxc.exe, which only runs on Windows. WSL can
# run Windows programs, so this script compiles them with the fxc.exe from
# your Windows SDK, then points GPUI at the result via GPUI_SHADERS_DIR and
# builds with cargo-xwin (MSVC target, no Visual Studio needed in WSL).
#
# One-time setup in WSL:
#   rustup target add x86_64-pc-windows-msvc
#   cargo install --locked cargo-xwin
#   sudo apt install clang lld llvm        # llvm provides llvm-rc
# On Windows: the Windows SDK (comes with the Visual Studio Build Tools),
# for fxc.exe.
#
# Usage: scripts/build-windows-from-wsl.sh [--debug]

set -euo pipefail

TARGET=x86_64-pc-windows-msvc
PROFILE=release
CARGO_FLAGS=(--release)
FXC_OPT=/O3
if [[ "${1:-}" == "--debug" ]]; then
  PROFILE=debug
  CARGO_FLAGS=()
  FXC_OPT=/Od
fi

cd "$(dirname "$0")/.."

# 1. Find fxc.exe in the Windows SDK (or use $GPUI_FXC_PATH).
FXC="${GPUI_FXC_PATH:-}"
if [[ -z "$FXC" ]]; then
  FXC=$(ls -d "/mnt/c/Program Files (x86)/Windows Kits/10/bin/"10.*/x64/fxc.exe 2>/dev/null | sort -V | tail -1 || true)
fi
if [[ -z "$FXC" || ! -f "$FXC" ]]; then
  echo "Couldn't find fxc.exe. Install the Windows SDK, or set GPUI_FXC_PATH to it." >&2
  exit 1
fi
echo "Using $FXC"

# 2. Find the HLSL source of the gpui_renderer_d3d11 version in Cargo.lock.
VERSION=$(awk '/^name = "gpui_renderer_d3d11"$/ { getline; gsub(/"/, "", $3); print $3 }' Cargo.lock)
cargo fetch --target "$TARGET" >/dev/null
HLSL=$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/"gpui_renderer_d3d11-$VERSION"/src/shaders.hlsl | head -1)
echo "Compiling shaders from gpui_renderer_d3d11 $VERSION"

# 3. Compile each shader. fxc.exe gets Windows paths, so work in a folder
#    Windows can see.
SHADERS="$PWD/target/gpui-shaders/$PROFILE"
mkdir -p "$SHADERS"
cp "$HLSL" "$SHADERS/shaders.hlsl"
WIN_DIR=$(wslpath -w "$SHADERS")
for module in quad opaque_quad shadow path_tile underline monochrome_sprite subpixel_sprite polychrome_sprite; do
  for stage in vertex:vs fragment:ps; do
    entry="${module}_${stage%%:*}"
    suffix="${stage##*:}"
    "$FXC" /nologo /T "${suffix}_4_1" /E "$entry" /Fo "$WIN_DIR\\${module}_${suffix}.cso" $FXC_OPT "$WIN_DIR\\shaders.hlsl" >/dev/null
  done
done
echo "Shaders ready in $SHADERS"

# 4. GPUI embeds a Windows resource (its app manifest) with llvm-rc. Ubuntu
#    and Debian install it with a version suffix (llvm-rc-18), so find it.
RC_TOOL="${RC_x86_64_pc_windows_msvc:-${RC:-}}"
if [[ -z "$RC_TOOL" ]]; then
  RC_TOOL=$(command -v llvm-rc || true)
fi
if [[ -z "$RC_TOOL" ]]; then
  RC_TOOL=$( { compgen -c llvm-rc- | sort -V | tail -1; ls -d /usr/lib/llvm-*/bin/llvm-rc 2>/dev/null | sort -V | tail -1; } | head -1 || true)
  [[ -n "$RC_TOOL" ]] && RC_TOOL=$(command -v "$RC_TOOL" || echo "$RC_TOOL")
fi
if [[ -z "$RC_TOOL" ]]; then
  echo "Couldn't find llvm-rc. Install it with: sudo apt install llvm" >&2
  exit 1
fi
echo "Using $RC_TOOL"
export RC_x86_64_pc_windows_msvc="$RC_TOOL"

# 5. Build the app and the c4 command line tool.
GPUI_SHADERS_DIR="$SHADERS" cargo xwin build --workspace --target "$TARGET" "${CARGO_FLAGS[@]}"

echo
for EXE in "target/$TARGET/$PROFILE/c4studio.exe" "target/$TARGET/$PROFILE/c4.exe"; do
    echo "Built $EXE"
    echo "  Windows path: $(wslpath -w "$EXE")"
done
