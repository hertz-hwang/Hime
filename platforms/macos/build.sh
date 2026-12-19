#!/bin/bash
# Build the Hime macOS input method (SPEC_MACOS §1, §3.6).
#
# 1. cargo build --release -p hime-ffi          -> target/release/libhime_ffi.a
# 2. swiftc sources + hime.h bridge header      -> Hime.app/Contents/MacOS/Hime
# 3. assemble bundle (Info.plist + schemes + pinyin index + icons + localized
#    names), codesign
# 4. optional: --universal (or --arch <arm64|x86_64|universal>) builds a fat binary
# 5. optional: --install copies to ~/Library/Input Methods/ and (re)launches
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/../.." && pwd)"

DO_INSTALL=0
MACOS_ARCH="${HIME_MACOS_ARCH:-$(uname -m)}"
CODESIGN_ID="${HIME_CODESIGN_IDENTITY:--}"
while [[ $# -gt 0 ]]; do
    case "$1" in
        --install)
            DO_INSTALL=1
            shift
            ;;
        --universal)
            MACOS_ARCH="universal"
            shift
            ;;
        --arch)
            MACOS_ARCH="${2:-}"
            shift 2
            ;;
        -h|--help)
            echo "Usage: $0 [--universal | --arch <arm64|x86_64|universal>] [--install]"
            exit 0
            ;;
        *)
            echo "Unknown argument: $1" >&2
            exit 1
            ;;
    esac
done

case "${MACOS_ARCH}" in
    arm64|x86_64|universal) ;;
    *)
        echo "error: unsupported macOS arch '${MACOS_ARCH}' (expected arm64, x86_64, or universal)" >&2
        exit 1
        ;;
esac

APP_NAME="Hime"
BUILD_DIR="${SCRIPT_DIR}/build"
APP_BUNDLE="${BUILD_DIR}/${APP_NAME}.app"
CONTENTS="${APP_BUNDLE}/Contents"
BRIDGE_HEADER="${ROOT_DIR}/crates/hime-ffi/hime.h"
# All input schemes ship under Resources/schemes: one folder per scheme
# (metadata.toml + table). 琉璃v1 is the default folder of that directory.
SCHEMES_DIR="${ROOT_DIR}/data/schemes"

# The workspace .cargo/config.toml may redirect the target dir; ask cargo.
TARGET_DIR="$(cargo metadata --no-deps --format-version 1 \
    --manifest-path "${ROOT_DIR}/Cargo.toml" \
    | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"

if [[ "${MACOS_ARCH}" == "universal" ]]; then
    ARCH_LIST=(arm64 x86_64)
else
    ARCH_LIST=("${MACOS_ARCH}")
fi

rust_target_for_arch() {
    case "$1" in
        arm64)  echo "aarch64-apple-darwin" ;;
        x86_64) echo "x86_64-apple-darwin" ;;
    esac
}

rust_lib_for_arch() {
    local arch="$1"
    local rust_target
    rust_target="$(rust_target_for_arch "${arch}")"
    if [[ "${MACOS_ARCH}" != "universal" && "${arch}" == "$(uname -m)" ]]; then
        echo "${TARGET_DIR}/release/libhime_ffi.a"
    else
        echo "${TARGET_DIR}/${rust_target}/release/libhime_ffi.a"
    fi
}

export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-13.0}"

for arch in "${ARCH_LIST[@]}"; do
    RUST_TARGET="$(rust_target_for_arch "${arch}")"
    if [[ "${MACOS_ARCH}" != "universal" && "${arch}" == "$(uname -m)" ]]; then
        echo "==> cargo build --release -p hime-ffi --features voice (${arch})"
        cargo build --release -p hime-ffi --features voice --manifest-path "${ROOT_DIR}/Cargo.toml"
    else
        echo "==> cargo build --release --target ${RUST_TARGET} -p hime-ffi --features voice"
        cargo build --release --target "${RUST_TARGET}" -p hime-ffi --features voice --manifest-path "${ROOT_DIR}/Cargo.toml"
    fi
    LIB_PATH="$(rust_lib_for_arch "${arch}")"
    test -f "${LIB_PATH}" || { echo "error: ${LIB_PATH} not found" >&2; exit 1; }
done

echo "==> Assembling ${APP_BUNDLE} (arch: ${MACOS_ARCH})"
rm -rf "${APP_BUNDLE}"
mkdir -p "${CONTENTS}/MacOS" "${CONTENTS}/Resources"

MAIN_SWIFT_SRCS=(
    "${SCRIPT_DIR}/main.swift"
    "${SCRIPT_DIR}/EngineTypes.swift"
    "${SCRIPT_DIR}/CandidatesWindow.swift"
    "${SCRIPT_DIR}/HimeInputController.swift"
    "${SCRIPT_DIR}/ModelManager.swift"
    "${SCRIPT_DIR}/Preferences.swift"
    "${SCRIPT_DIR}/UserModelWindow.swift"
    "${SCRIPT_DIR}/Voice/VoiceBridge.swift"
    "${SCRIPT_DIR}/Voice/VoiceAudioCapture.swift"
    "${SCRIPT_DIR}/Voice/VoiceHotkeyMonitor.swift"
    "${SCRIPT_DIR}/Voice/VoicePaster.swift"
    "${SCRIPT_DIR}/Voice/VoiceHudWindow.swift"
    "${SCRIPT_DIR}/Voice/VoiceModelDownloader.swift"
    "${SCRIPT_DIR}/Voice/VoiceAppleSpeech.swift"
    "${SCRIPT_DIR}/Voice/VoiceOpenAIASR.swift"
    "${SCRIPT_DIR}/Voice/VoiceCoordinator.swift"
    "${SCRIPT_DIR}/Voice/VoiceStudioWindow.swift"
    "${SCRIPT_DIR}/Voice/VoiceGeneralViews.swift"
    "${SCRIPT_DIR}/Voice/VoiceOutputViews.swift"
    "${SCRIPT_DIR}/Voice/VoiceHistoryViews.swift"
)

MAIN_LINK_FLAGS=(
    -framework Cocoa
    -framework InputMethodKit
    -framework AVFoundation
    -framework CoreAudio
    -framework AudioToolbox
    -framework Speech
    -framework QuartzCore
    -framework ApplicationServices
    -framework Metal
    -framework MetalKit
    -framework Accelerate
    -framework Foundation
    -lc++
)

echo "==> swiftc compile + link (${MACOS_ARCH})"
if [[ "${MACOS_ARCH}" == "universal" ]]; then
    SLICE_DIR="${BUILD_DIR}/slices"
    rm -rf "${SLICE_DIR}"
    mkdir -p "${SLICE_DIR}"
    MAIN_SLICES=()
    for arch in "${ARCH_LIST[@]}"; do
        SLICE_OUT="${SLICE_DIR}/${APP_NAME}-${arch}"
        swiftc \
            -target "${arch}-apple-macos13.0" \
            -swift-version 5 \
            -O \
            -module-name "${APP_NAME}" \
            -import-objc-header "${BRIDGE_HEADER}" \
            -o "${SLICE_OUT}" \
            "${MAIN_SWIFT_SRCS[@]}" \
            "${MAIN_LINK_FLAGS[@]}" \
            "$(rust_lib_for_arch "${arch}")"
        MAIN_SLICES+=("${SLICE_OUT}")
    done
    lipo -create "${MAIN_SLICES[@]}" -output "${CONTENTS}/MacOS/${APP_NAME}"
else
    swiftc \
        -target "${MACOS_ARCH}-apple-macos13.0" \
        -swift-version 5 \
        -O \
        -module-name "${APP_NAME}" \
        -import-objc-header "${BRIDGE_HEADER}" \
        -o "${CONTENTS}/MacOS/${APP_NAME}" \
        "${MAIN_SWIFT_SRCS[@]}" \
        "${MAIN_LINK_FLAGS[@]}" \
        "$(rust_lib_for_arch "${MACOS_ARCH}")"
fi

cp "${SCRIPT_DIR}/Info.plist" "${CONTENTS}/Info.plist"
cp -R "${SCHEMES_DIR}" "${CONTENTS}/Resources/schemes"
if [ -d "${ROOT_DIR}/data/shuangpin" ]; then
    cp -R "${ROOT_DIR}/data/shuangpin" "${CONTENTS}/Resources/shuangpin"
fi

# The whole-sentence evaluation corpus (SPEC §11). The panel scores every
# sentence scheme against these lines; without the file the 测评 page reports
# that it has no corpus instead of scoring nothing.
if [ -f "${ROOT_DIR}/data/corpus/sentences.jsonl" ]; then
    mkdir -p "${CONTENTS}/Resources/corpus"
    cp "${ROOT_DIR}/data/corpus/sentences.jsonl" "${CONTENTS}/Resources/corpus/sentences.jsonl"
fi

# Compile the 全拼 table into the `.hidx` index the engine maps in place of
# parsing and sorting it (SPEC §8.1). Without it the first 反查 or 全拼 keystroke
# would parse the table inside a keystroke; a stale or damaged index is ignored
# at load time, and `build-index` verifies what it wrote before it succeeds.
echo "==> Compiling the pinyin index"
cargo run --release --manifest-path "${ROOT_DIR}/Cargo.toml" -p hime-cli -- \
    build-index "${CONTENTS}/Resources/schemes/pinyin/py.hdict"

# Extend the 形码整句 table with word edges (plan Phase 2 item 2): one edge per
# common two-character word, coded as its characters' own codes strung
# together, with the word's character PMI as the count column. The engine reads
# it in place of the table when it sits beside it as `<table>.words`.
#
# The word and character counts come from the cleaned CES corpus, which is not
# part of this repository. Point HIME_WORD_BIGRAM / HIME_WORD_CHARFREQ at the
# two files (defaults below) to include the word edges; without them the build
# still succeeds and ships the authored table unchanged (99.00 % top-1 rather
# than 99.27 %). The sidecar is built straight into the bundle copy, so the
# working tree stays as authored.
SENTENCE_TABLE="${CONTENTS}/Resources/schemes/liuli_v1_sentence/liuli_table.txt"
WORD_BIGRAM="${HIME_WORD_BIGRAM:-/Users/hertz/workspace/CES/corpus/out/bigram/bigram_all.txt}"
WORD_CHARFREQ="${HIME_WORD_CHARFREQ:-/Users/hertz/workspace/CES/corpus/out/charfreq/char_freq_han.txt}"
if [ -f "${SENTENCE_TABLE}" ] && [ -f "${WORD_BIGRAM}" ] && [ -f "${WORD_CHARFREQ}" ]; then
    echo "==> Building the 形码整句 word-edge table"
    cargo run --release --manifest-path "${ROOT_DIR}/Cargo.toml" -p hime-cli -- \
        build-words "${SENTENCE_TABLE}" \
        --bigram "${WORD_BIGRAM}" --charfreq "${WORD_CHARFREQ}"
else
    echo "==> Skipping 形码整句 word edges (counts not found; set HIME_WORD_BIGRAM/HIME_WORD_CHARFREQ)"
fi
printf 'APPL????' > "${CONTENTS}/PkgInfo"

echo "==> Rendering icons from assets/*.svg"
ICON_BUILD_DIR="${BUILD_DIR}/icons"
xcrun swift "${SCRIPT_DIR}/tools/make-icons.swift" "${SCRIPT_DIR}/assets" "${ICON_BUILD_DIR}"
iconutil -c icns "${ICON_BUILD_DIR}/AppIcon.iconset" -o "${ICON_BUILD_DIR}/AppIcon.icns"
iconutil -c icns "${ICON_BUILD_DIR}/Datch.iconset" -o "${ICON_BUILD_DIR}/Datch.icns"
cp "${ICON_BUILD_DIR}/AppIcon.icns" "${CONTENTS}/Resources/AppIcon.icns"
cp "${ICON_BUILD_DIR}/HimeMenuIcon.pdf" "${CONTENTS}/Resources/HimeMenuIcon.pdf"

# 跟打器: a regular app bundled inside Hime.app. Its executable is named
# "Higen Datch" (the process name); the window title and localized display
# name carry the Chinese label. It links the same Rust FFI archive.
echo "==> Building the 跟打 helper (${MACOS_ARCH})"
HELPER_NAME="Higen Datch"
HELPER_APP="${CONTENTS}/Helpers/${HELPER_NAME}.app"
HELPER_CONTENTS="${HELPER_APP}/Contents"
rm -rf "${HELPER_APP}"
mkdir -p "${HELPER_CONTENTS}/MacOS" "${HELPER_CONTENTS}/Resources"
HELPER_SWIFT_SRCS=(
    "${SCRIPT_DIR}/Datch/main.swift"
    "${SCRIPT_DIR}/Datch/DatchModels.swift"
    "${SCRIPT_DIR}/Datch/DatchModel.swift"
    "${SCRIPT_DIR}/Datch/DatchTheme.swift"
    "${SCRIPT_DIR}/Datch/DatchTextEditor.swift"
    "${SCRIPT_DIR}/Datch/DatchSheets.swift"
    "${SCRIPT_DIR}/Datch/DatchViews.swift"
)
HELPER_LINK_FLAGS=(
    -framework Cocoa
    -framework Metal
    -framework Accelerate
    -framework Foundation
    -lc++
)
if [[ "${MACOS_ARCH}" == "universal" ]]; then
    HELPER_SLICES=()
    for arch in "${ARCH_LIST[@]}"; do
        SLICE_OUT="${BUILD_DIR}/slices/HigenDatch-${arch}"
        swiftc \
            -target "${arch}-apple-macos13.0" \
            -swift-version 5 \
            -O \
            -module-name "HigenDatch" \
            -import-objc-header "${BRIDGE_HEADER}" \
            -o "${SLICE_OUT}" \
            "${HELPER_SWIFT_SRCS[@]}" \
            "${HELPER_LINK_FLAGS[@]}" \
            "$(rust_lib_for_arch "${arch}")"
        HELPER_SLICES+=("${SLICE_OUT}")
    done
    lipo -create "${HELPER_SLICES[@]}" -output "${HELPER_CONTENTS}/MacOS/${HELPER_NAME}"
else
    swiftc \
        -target "${MACOS_ARCH}-apple-macos13.0" \
        -swift-version 5 \
        -O \
        -module-name "HigenDatch" \
        -import-objc-header "${BRIDGE_HEADER}" \
        -o "${HELPER_CONTENTS}/MacOS/${HELPER_NAME}" \
        "${HELPER_SWIFT_SRCS[@]}" \
        "${HELPER_LINK_FLAGS[@]}" \
        "$(rust_lib_for_arch "${MACOS_ARCH}")"
fi
cp "${SCRIPT_DIR}/Datch/Info.plist" "${HELPER_CONTENTS}/Info.plist"
cp "${ICON_BUILD_DIR}/Datch.icns" "${HELPER_CONTENTS}/Resources/AppIcon.icns"
printf 'APPL????' > "${HELPER_CONTENTS}/PkgInfo"

echo "==> Copying localized display names"
cp -R "${SCRIPT_DIR}/resources/en.lproj" "${SCRIPT_DIR}/resources/zh-Hans.lproj" "${CONTENTS}/Resources/"

echo "==> Codesigning (identity: ${CODESIGN_ID})"
codesign --force --sign "${CODESIGN_ID}" "${HELPER_APP}"
codesign --force --sign "${CODESIGN_ID}" "${APP_BUNDLE}"

echo "==> Built ${APP_BUNDLE}"

if [[ "${DO_INSTALL}" -eq 1 ]]; then
    INSTALL_DIR="${HOME}/Library/Input Methods"
    INSTALL_BUNDLE="${INSTALL_DIR}/${APP_NAME}.app"
    mkdir -p "${INSTALL_DIR}"
    # Stop running instances first so they release the IMK connection and
    # the old helper binary.
    pkill -x "Higen Datch" 2>/dev/null || true
    pkill -x "${APP_NAME}" 2>/dev/null || true
    rm -rf "${INSTALL_BUNDLE}"
    cp -R "${APP_BUNDLE}" "${INSTALL_DIR}/"
    codesign --force --sign - "${INSTALL_BUNDLE}"

    # Refresh LaunchServices so System Settings drops its cached bundle name and
    # icon instead of showing the previous build's labels.
    LSREGISTER="/System/Library/Frameworks/CoreServices.framework/Versions/A/Frameworks/LaunchServices.framework/Versions/A/Support/lsregister"
    if [[ -x "${LSREGISTER}" ]]; then
        "${LSREGISTER}" -f "${INSTALL_BUNDLE}"
    fi

    echo "==> Registering and enabling the input source via TIS"
    xcrun swift - "${INSTALL_BUNDLE}" <<'SWIFT_EOF'
import Carbon
import Foundation

let bundlePath = CommandLine.arguments[1]
let bundleURL = URL(fileURLWithPath: bundlePath) as CFURL

let regStatus = TISRegisterInputSource(bundleURL)
print("TISRegisterInputSource(\(bundlePath)): \(regStatus == noErr ? "ok" : "failed, OSStatus \(regStatus)")")
if regStatus != noErr { exit(1) }

// The mode id is what System Settings lists; the app-level id may also
// appear. Enable whichever of the two TIS actually exposes.
let targets: Set<String> = [
    "com.hime.inputmethod.Hime",
    "com.hime.inputmethod.Hime.Hans",
]

guard let listRef = TISCreateInputSourceList(nil, true)?.takeRetainedValue() as? [TISInputSource]
else {
    print("TISCreateInputSourceList returned no list")
    exit(1)
}

func inputSourceID(_ source: TISInputSource) -> String? {
    guard let ptr = TISGetInputSourceProperty(source, kTISPropertyInputSourceID) else { return nil }
    return Unmanaged<CFString>.fromOpaque(ptr).takeUnretainedValue() as String
}

var enabled: Set<String> = []
var failed: Set<String> = []
for source in listRef {
    guard let id = inputSourceID(source), targets.contains(id) else { continue }
    let status = TISEnableInputSource(source)
    if status == noErr {
        print("TISEnableInputSource(\(id)): enabled")
        enabled.insert(id)
    } else {
        print("TISEnableInputSource(\(id)): failed, OSStatus \(status)")
        failed.insert(id)
    }
}
for id in targets.subtracting(enabled).subtracting(failed) {
    print("input source not registered in TIS list: \(id)")
}
if enabled.isEmpty { exit(1) }
SWIFT_EOF

    killall Hime 2>/dev/null || true
    # The input menu keeps its own cache of the mode list, so replacing the bundle
    # in place leaves the old label and icon there; the agent relaunches on demand.
    killall TextInputMenuAgent 2>/dev/null || true
    echo "==> Installed to ${INSTALL_DIR}"
fi
