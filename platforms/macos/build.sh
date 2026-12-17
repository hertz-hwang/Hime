#!/bin/bash
# Build the Hime macOS input method (SPEC_MACOS §1, §3.6).
#
# 1. cargo build --release -p hime-ffi          -> target/release/libhime_ffi.a
# 2. swiftc sources + hime.h bridge header      -> Hime.app/Contents/MacOS/Hime
# 3. assemble bundle (Info.plist + schemes + pinyin index + icons + localized
#    names), codesign
# 4. optional: --install copies to ~/Library/Input Methods/ and (re)launches
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/../.." && pwd)"

APP_NAME="Hime"
BUILD_DIR="${SCRIPT_DIR}/build"
APP_BUNDLE="${BUILD_DIR}/${APP_NAME}.app"
CONTENTS="${APP_BUNDLE}/Contents"
BRIDGE_HEADER="${ROOT_DIR}/crates/hime-ffi/hime.h"
# All input schemes ship under Resources/schemes: one folder per scheme
# (metadata.toml + table). 琉璃v1 is the default folder of that directory.
SCHEMES_DIR="${ROOT_DIR}/data/schemes"

echo "==> cargo build --release -p hime-ffi"
cargo build --release -p hime-ffi --manifest-path "${ROOT_DIR}/Cargo.toml"
# The workspace .cargo/config.toml may redirect the target dir; ask cargo.
TARGET_DIR="$(cargo metadata --no-deps --format-version 1 \
    --manifest-path "${ROOT_DIR}/Cargo.toml" \
    | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
RUST_LIB="${TARGET_DIR}/release/libhime_ffi.a"
test -f "${RUST_LIB}" || { echo "error: ${RUST_LIB} not found"; exit 1; }

echo "==> Assembling ${APP_BUNDLE}"
rm -rf "${APP_BUNDLE}"
mkdir -p "${CONTENTS}/MacOS" "${CONTENTS}/Resources"

echo "==> swiftc compile + link"
swiftc \
    -swift-version 5 \
    -O \
    -module-name "${APP_NAME}" \
    -import-objc-header "${BRIDGE_HEADER}" \
    -o "${CONTENTS}/MacOS/${APP_NAME}" \
    "${SCRIPT_DIR}/main.swift" \
    "${SCRIPT_DIR}/EngineTypes.swift" \
    "${SCRIPT_DIR}/CandidatesWindow.swift" \
    "${SCRIPT_DIR}/HimeInputController.swift" \
    "${SCRIPT_DIR}/ModelManager.swift" \
    "${SCRIPT_DIR}/Preferences.swift" \
    "${SCRIPT_DIR}/UserModelWindow.swift" \
    -framework Cocoa \
    -framework InputMethodKit \
    "${RUST_LIB}"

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
echo "==> Building the 跟打 helper"
HELPER_NAME="Higen Datch"
HELPER_APP="${CONTENTS}/Helpers/${HELPER_NAME}.app"
HELPER_CONTENTS="${HELPER_APP}/Contents"
rm -rf "${HELPER_APP}"
mkdir -p "${HELPER_CONTENTS}/MacOS" "${HELPER_CONTENTS}/Resources"
swiftc \
    -swift-version 5 \
    -O \
    -module-name "HigenDatch" \
    -import-objc-header "${BRIDGE_HEADER}" \
    -o "${HELPER_CONTENTS}/MacOS/${HELPER_NAME}" \
    "${SCRIPT_DIR}/Datch/main.swift" \
    "${SCRIPT_DIR}/Datch/DatchModels.swift" \
    "${SCRIPT_DIR}/Datch/DatchModel.swift" \
    "${SCRIPT_DIR}/Datch/DatchTheme.swift" \
    "${SCRIPT_DIR}/Datch/DatchTextEditor.swift" \
    "${SCRIPT_DIR}/Datch/DatchSheets.swift" \
    "${SCRIPT_DIR}/Datch/DatchViews.swift" \
    -framework Cocoa \
    "${RUST_LIB}"
cp "${SCRIPT_DIR}/Datch/Info.plist" "${HELPER_CONTENTS}/Info.plist"
cp "${ICON_BUILD_DIR}/Datch.icns" "${HELPER_CONTENTS}/Resources/AppIcon.icns"
printf 'APPL????' > "${HELPER_CONTENTS}/PkgInfo"

echo "==> Copying localized display names"
cp -R "${SCRIPT_DIR}/resources/en.lproj" "${SCRIPT_DIR}/resources/zh-Hans.lproj" "${CONTENTS}/Resources/"

echo "==> Ad-hoc codesign"
codesign --force --sign - "${HELPER_APP}"
codesign --force --sign - "${APP_BUNDLE}"

echo "==> Built ${APP_BUNDLE}"

if [[ "${1:-}" == "--install" ]]; then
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
