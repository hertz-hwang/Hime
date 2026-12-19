#!/bin/bash
# Build Hime multi-platform release artifacts (macOS + Android).
#
# Usage:
#   ./build.sh                                   # Build macOS + Android release packages
#   ./build.sh --macos                           # Build macOS release pkg only
#   ./build.sh --android                         # Build Android release APK only
#   ./build.sh --version v0.2.1 --out-dir dist/v0.2.1
#
# Outputs (default: dist/v<Cargo.toml version>/):
#   - Hime-<version>-macos-<universal|arm64|x86_64>.pkg
#   - Hime-<version>-android.apk
#   - SHA256SUMS.txt
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

read_workspace_version() {
    python3 - "${ROOT_DIR}/Cargo.toml" <<'PY'
import re, sys
text = open(sys.argv[1], encoding="utf-8").read()
m = re.search(r'(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"', text)
print(m.group(1) if m else "0.2.1")
PY
}

VERSION="v$(read_workspace_version)"
BUILD_MACOS=0
BUILD_ANDROID=0
PLATFORM_EXPLICIT=0
MACOS_ARCH="${HIME_MACOS_ARCH:-auto}"
ANDROID_ABIS="${HIME_ANDROID_ABIS:-arm64-v8a,x86_64}"
OUT_DIR=""
SKIP_TESTS=0
WITH_CARGO_TESTS=0
UNSIGNED_ANDROID=0

usage() {
    cat <<EOF
Usage: $0 [options]

Build optimized release packages for Hime across platforms.

Platform selection (default: all):
  --all                       Build both macOS and Android release packages
  --macos                     Build macOS release installer pkg (Hime.app + Higen Datch)
  --android                   Build Android R8-minified release APK

Options:
  --version <tag>             Release version label (default: ${VERSION})
  --out-dir <dir>             Output directory (default: dist/<version>)
  --macos-arch <arch>         macOS arch: auto | universal | arm64 | x86_64 (default: auto)
  --android-abis <abis>       Android ABIs (default: ${ANDROID_ABIS})
  --unsigned-android          Do not fall back to debug keystore when HIME_KEYSTORE_PATH is unset
  --with-cargo-tests          Also run 'cargo test -p hime-core --lib' and '-p hime-ffi'
  --skip-tests                Skip Android Gradle unit tests
  -h, --help                  Show this help message

Signing environment variables:
  HIME_CODESIGN_IDENTITY      macOS codesign identity (default: '-' ad-hoc)
  HIME_INSTALLER_IDENTITY     macOS .pkg installer signing identity (default: unsigned)
  HIME_KEYSTORE_PATH          Android release keystore file
  HIME_KEYSTORE_PASSWORD      Android keystore password
  HIME_KEY_ALIAS              Android signing key alias
  HIME_KEY_PASSWORD           Android signing key password
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --all)
            BUILD_MACOS=1
            BUILD_ANDROID=1
            PLATFORM_EXPLICIT=1
            shift
            ;;
        --macos)
            BUILD_MACOS=1
            PLATFORM_EXPLICIT=1
            shift
            ;;
        --android)
            BUILD_ANDROID=1
            PLATFORM_EXPLICIT=1
            shift
            ;;
        --version)
            VERSION="${2:-}"
            shift 2
            ;;
        --out-dir)
            OUT_DIR="${2:-}"
            shift 2
            ;;
        --macos-arch)
            MACOS_ARCH="${2:-}"
            shift 2
            ;;
        --android-abis)
            ANDROID_ABIS="${2:-}"
            shift 2
            ;;
        --unsigned-android)
            UNSIGNED_ANDROID=1
            shift
            ;;
        --with-cargo-tests)
            WITH_CARGO_TESTS=1
            shift
            ;;
        --skip-tests)
            SKIP_TESTS=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "error: unknown argument '$1' (try --help)" >&2
            exit 1
            ;;
    esac
done

if [[ "${PLATFORM_EXPLICIT}" -eq 0 ]]; then
    BUILD_MACOS=1
    BUILD_ANDROID=1
fi

if [[ -z "${VERSION}" ]]; then
    echo "error: --version must not be empty" >&2
    exit 1
fi

if [[ -z "${OUT_DIR}" ]]; then
    OUT_DIR="${ROOT_DIR}/dist/${VERSION}"
fi
mkdir -p "${OUT_DIR}"

if [[ "${WITH_CARGO_TESTS}" -eq 1 && "${SKIP_TESTS}" -eq 0 ]]; then
    echo "==> Running Rust core & FFI tests"
    cargo test --manifest-path "${ROOT_DIR}/Cargo.toml" -p hime-core --lib
    cargo test --manifest-path "${ROOT_DIR}/Cargo.toml" -p hime-ffi
fi

ARTIFACTS=()

# ---- 1. macOS Release (.pkg installer for /Library/Input Methods/Hime.app) ----
if [[ "${BUILD_MACOS}" -eq 1 ]]; then
    if [[ "$(uname -s)" != "Darwin" ]]; then
        echo "error: macOS release build requires a macOS host" >&2
        exit 1
    fi

    RESOLVED_MACOS_ARCH="${MACOS_ARCH}"
    if [[ "${RESOLVED_MACOS_ARCH}" == "auto" ]]; then
        INSTALLED_TARGETS="$(rustup target list --installed 2>/dev/null || true)"
        if grep -qx "aarch64-apple-darwin" <<< "${INSTALLED_TARGETS}" \
            && grep -qx "x86_64-apple-darwin" <<< "${INSTALLED_TARGETS}"; then
            RESOLVED_MACOS_ARCH="universal"
        else
            RESOLVED_MACOS_ARCH="$(uname -m)"
        fi
    fi

    echo "==> Building macOS release (${RESOLVED_MACOS_ARCH})"
    "${ROOT_DIR}/platforms/macos/build.sh" --arch "${RESOLVED_MACOS_ARCH}"

    MACOS_APP="${ROOT_DIR}/platforms/macos/build/Hime.app"
    test -d "${MACOS_APP}" || { echo "error: ${MACOS_APP} not found" >&2; exit 1; }

    echo "==> Verifying macOS bundle signature & architectures"
    codesign --verify --deep --strict "${MACOS_APP}"
    lipo -info "${MACOS_APP}/Contents/MacOS/Hime"
    lipo -info "${MACOS_APP}/Contents/Helpers/Higen Datch.app/Contents/MacOS/Higen Datch"

    MACOS_PKG="${OUT_DIR}/Hime-${VERSION}-macos-${RESOLVED_MACOS_ARCH}.pkg"
    rm -f "${MACOS_PKG}"
    echo "==> Packaging ${MACOS_PKG}"
    PKG_ARGS=(
        --app "${MACOS_APP}"
        --version "${VERSION}"
        --arch "${RESOLVED_MACOS_ARCH}"
        --out "${MACOS_PKG}"
    )
    if [[ -n "${HIME_INSTALLER_IDENTITY:-}" ]]; then
        PKG_ARGS+=(--sign "${HIME_INSTALLER_IDENTITY}")
    fi
    "${ROOT_DIR}/platforms/macos/pkg/build-pkg.sh" "${PKG_ARGS[@]}"
    if [[ -n "${HIME_INSTALLER_IDENTITY:-}" ]]; then
        echo "==> Verifying macOS installer package signature"
        pkgutil --check-signature "${MACOS_PKG}"
    fi
    ARTIFACTS+=("$(basename "${MACOS_PKG}")")
fi

# ---- 2. Android Release (R8-minified, non-debuggable .apk) ----
if [[ "${BUILD_ANDROID}" -eq 1 ]]; then
    echo "==> Building Android release (ABIs: ${ANDROID_ABIS})"
    ANDROID_ARGS=(--release)
    if [[ "${SKIP_TESTS}" -eq 1 ]]; then
        ANDROID_ARGS+=(--skip-tests)
    fi
    if [[ -z "${HIME_KEYSTORE_PATH:-}" && "${UNSIGNED_ANDROID}" -eq 0 ]]; then
        ANDROID_ARGS+=(--debug-sign)
    fi

    HIME_ANDROID_ABIS="${ANDROID_ABIS}" "${ROOT_DIR}/platforms/android/build.sh" "${ANDROID_ARGS[@]}"

    SIGNED_APK="${ROOT_DIR}/platforms/android/app/build/outputs/apk/release/app-release.apk"
    UNSIGNED_APK="${ROOT_DIR}/platforms/android/app/build/outputs/apk/release/app-release-unsigned.apk"
    if [[ -f "${SIGNED_APK}" ]]; then
        ANDROID_OUT="${OUT_DIR}/Hime-${VERSION}-android.apk"
        cp "${SIGNED_APK}" "${ANDROID_OUT}"
        # Verify APK signature if apksigner is installed in Android SDK build-tools
        if [[ -z "${JAVA_HOME:-}" ]]; then
            for candidate in \
                "/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home" \
                "/usr/local/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home" \
                "/Applications/Android Studio.app/Contents/jbr/Contents/Home"; do
                if [[ -d "${candidate}" ]]; then
                    export JAVA_HOME="${candidate}"
                    export PATH="${JAVA_HOME}/bin:${PATH}"
                    break
                fi
            done
        fi
        SDK_DIR="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-${HOME}/Library/Android/sdk}}"
        if [[ -d "${SDK_DIR}/build-tools" ]]; then
            APKSIGNER="$(ls -1d "${SDK_DIR}/build-tools"/*/apksigner 2>/dev/null | sort -V | tail -n 1 || true)"
            if [[ -n "${APKSIGNER}" && -x "${APKSIGNER}" ]]; then
                echo "==> Verifying Android APK signature"
                "${APKSIGNER}" verify --print-certs "${ANDROID_OUT}"
            fi
        fi
    elif [[ -f "${UNSIGNED_APK}" ]]; then
        ANDROID_OUT="${OUT_DIR}/Hime-${VERSION}-android-unsigned.apk"
        cp "${UNSIGNED_APK}" "${ANDROID_OUT}"
    else
        echo "error: Android release APK not found under platforms/android/app/build/outputs/apk/release/" >&2
        exit 1
    fi
    ARTIFACTS+=("$(basename "${ANDROID_OUT}")")
fi

# ---- 3. Checksums & Summary ----
if [[ "${#ARTIFACTS[@]}" -gt 0 ]]; then
    echo "==> Generating SHA256SUMS.txt"
    (
        cd "${OUT_DIR}"
        shasum -a 256 "${ARTIFACTS[@]}" > SHA256SUMS.txt
    )
    echo ""
    echo "==> Release artifacts ready in ${OUT_DIR}:"
    ls -lh "${OUT_DIR}"
    echo ""
    cat "${OUT_DIR}/SHA256SUMS.txt"
fi
