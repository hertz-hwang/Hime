#!/bin/bash
# Build the Hime Android input method APK (docs/SPEC_ANDROID.md).
#
# 1. Cross-compile crates/hime-ffi (cdylib) via Android NDK -> app/src/main/jniLibs/<abi>/libhime_ffi.so
# 2. Sync bundled data/schemes/ (excluding the 116 MB py.hidx; built once on-device)
#    and data/shuangpin/ -> app/src/main/assets/
# 3. Run Gradle unit tests and assemble Debug (or --release) APK
# 4. Optional: --install installs the built APK via adb
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/../.." && pwd)"

BUILD_VARIANT="debug"
DO_INSTALL=0
SKIP_TESTS=0
RELEASE_DEBUG_SIGN=0
for arg in "$@"; do
    case "$arg" in
        --release) BUILD_VARIANT="release" ;;
        --debug-sign) RELEASE_DEBUG_SIGN=1 ;;
        --install) DO_INSTALL=1 ;;
        --skip-tests) SKIP_TESTS=1 ;;
        -h|--help)
            echo "Usage: $0 [--release [--debug-sign]] [--install] [--skip-tests]"
            echo "  --release     Build R8-minified, non-debuggable Release APK (default: Debug APK)"
            echo "  --debug-sign  Sign --release APK with local debug keystore for adb install"
            echo "Env: HIME_ANDROID_ABIS='arm64-v8a,x86_64' ANDROID_HOME=... ANDROID_NDK_HOME=... JAVA_HOME=..."
            exit 0
            ;;
        *)
            echo "Unknown argument: $arg" >&2
            exit 1
            ;;
    esac
done

if [ -n "${HIME_KEYSTORE_PATH:-}" ]; then
    case "${HIME_KEYSTORE_PATH}" in
        "~/"*) HIME_KEYSTORE_PATH="${HOME}/${HIME_KEYSTORE_PATH#\~/}" ;;
    esac
    if [[ "${HIME_KEYSTORE_PATH}" != /* ]]; then
        HIME_KEYSTORE_PATH="$(pwd)/${HIME_KEYSTORE_PATH}"
    fi
    export HIME_KEYSTORE_PATH
    if [ "${BUILD_VARIANT}" = "release" ] && [ ! -f "${HIME_KEYSTORE_PATH}" ]; then
        echo "error: HIME_KEYSTORE_PATH not found: ${HIME_KEYSTORE_PATH}" >&2
        exit 1
    fi
fi

# ---- Locate JDK 17+ ----
if [ -z "${JAVA_HOME:-}" ]; then
    for candidate in \
        "/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home" \
        "/usr/local/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home" \
        "/Applications/Android Studio.app/Contents/jbr/Contents/Home"; do
        if [ -d "${candidate}" ]; then
            export JAVA_HOME="${candidate}"
            break
        fi
    done
fi
if [ -n "${JAVA_HOME:-}" ]; then
    export PATH="${JAVA_HOME}/bin:${PATH}"
fi

# ---- Locate Android SDK & NDK ----
if [ -z "${ANDROID_HOME:-}" ]; then
    if [ -n "${ANDROID_SDK_ROOT:-}" ]; then
        export ANDROID_HOME="${ANDROID_SDK_ROOT}"
    elif [ -d "${HOME}/Library/Android/sdk" ]; then
        export ANDROID_HOME="${HOME}/Library/Android/sdk"
    elif [ -d "${HOME}/Android/Sdk" ]; then
        export ANDROID_HOME="${HOME}/Android/Sdk"
    fi
fi
if [ -z "${ANDROID_HOME:-}" ] || [ ! -d "${ANDROID_HOME}" ]; then
    echo "error: ANDROID_HOME not found (expected ~/Library/Android/sdk or ~/Android/Sdk)" >&2
    exit 1
fi
export ANDROID_SDK_ROOT="${ANDROID_HOME}"

if [ -z "${ANDROID_NDK_HOME:-}" ]; then
    if [ -d "${ANDROID_HOME}/ndk" ]; then
        LATEST_NDK="$(ls -1 "${ANDROID_HOME}/ndk" | sort -V | tail -n 1 || true)"
        if [ -n "${LATEST_NDK}" ]; then
            export ANDROID_NDK_HOME="${ANDROID_HOME}/ndk/${LATEST_NDK}"
        fi
    fi
fi
if [ -z "${ANDROID_NDK_HOME:-}" ] || [ ! -d "${ANDROID_NDK_HOME}" ]; then
    echo "error: Android NDK not found under ${ANDROID_HOME}/ndk" >&2
    exit 1
fi

# Resolve host prebuilt toolchain directory (macOS NDK ships darwin-x86_64 universal binaries)
HOST_PREBUILT=""
for tag in darwin-x86_64 darwin-arm64 linux-x86_64; do
    if [ -d "${ANDROID_NDK_HOME}/toolchains/llvm/prebuilt/${tag}/bin" ]; then
        HOST_PREBUILT="${ANDROID_NDK_HOME}/toolchains/llvm/prebuilt/${tag}/bin"
        break
    fi
done
if [ -z "${HOST_PREBUILT}" ]; then
    echo "error: NDK LLVM prebuilt bin directory not found under ${ANDROID_NDK_HOME}" >&2
    exit 1
fi

TARGET_DIR="$(cargo metadata --no-deps --format-version 1 \
    --manifest-path "${ROOT_DIR}/Cargo.toml" \
    | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"

ABIS="${HIME_ANDROID_ABIS:-arm64-v8a,x86_64}"
JNI_LIBS_DIR="${SCRIPT_DIR}/app/src/main/jniLibs"
API_LEVEL=26

echo "==> Building Rust libhime_ffi.so (ABIs: ${ABIS})"
rm -rf "${JNI_LIBS_DIR}"
IFS=',' read -r -a ABI_LIST <<< "${ABIS}"
for abi in "${ABI_LIST[@]}"; do
    case "${abi}" in
        arm64-v8a)
            RUST_TARGET="aarch64-linux-android"
            CLANG_PREFIX="aarch64-linux-android${API_LEVEL}"
            ENV_KEY="AARCH64_LINUX_ANDROID"
            ;;
        x86_64)
            RUST_TARGET="x86_64-linux-android"
            CLANG_PREFIX="x86_64-linux-android${API_LEVEL}"
            ENV_KEY="X86_64_LINUX_ANDROID"
            ;;
        armeabi-v7a)
            RUST_TARGET="armv7-linux-androideabi"
            CLANG_PREFIX="armv7a-linux-androideabi${API_LEVEL}"
            ENV_KEY="ARMV7_LINUX_ANDROIDEABI"
            ;;
        *)
            echo "error: unsupported Android ABI '${abi}'" >&2
            exit 1
            ;;
    esac

    LINKER="${HOST_PREBUILT}/${CLANG_PREFIX}-clang"
    CXX_BIN="${HOST_PREBUILT}/${CLANG_PREFIX}-clang++"
    AR="${HOST_PREBUILT}/llvm-ar"
    NDK_TOOLCHAIN="${ANDROID_NDK_HOME}/build/cmake/android.toolchain.cmake"
    if [ ! -x "${LINKER}" ] || [ ! -x "${CXX_BIN}" ]; then
        echo "error: NDK linker not found at ${LINKER}" >&2
        exit 1
    fi

    # Android Bionic includes pthreads in libc and uses static LLVM libc++ instead of
    # GNU libstdc++; adapt upstream transcribe-cpp-sys link flags cleanly per ABI.
    WRAPPER_DIR="${TARGET_DIR}/hime-android-wrappers"
    mkdir -p "${WRAPPER_DIR}"
    LINKER_WRAPPER="${WRAPPER_DIR}/link-${abi}.sh"
    cat > "${LINKER_WRAPPER}" <<WRAP_EOF
#!/bin/bash
args=()
for a in "\$@"; do
    case "\$a" in
        -lpthread) ;;
        -lstdc++) args+=(-Wl,-Bstatic -lc++_static -lc++abi -Wl,-Bdynamic) ;;
        *) args+=("\$a") ;;
    esac
done
exec "${CXX_BIN}" "\${args[@]}"
WRAP_EOF
    chmod +x "${LINKER_WRAPPER}"

    CMAKE_EXTRA="-DCMAKE_TOOLCHAIN_FILE=${NDK_TOOLCHAIN} -DANDROID_ABI=${abi} -DANDROID_PLATFORM=android-${API_LEVEL} -DANDROID_STL=c++_static -DGGML_NATIVE=OFF -DGGML_OPENMP=OFF -DGGML_LLAMAFILE=OFF"
    if [ "${abi}" = "x86_64" ]; then
        CMAKE_EXTRA="${CMAKE_EXTRA} -DGGML_AVX=OFF -DGGML_AVX2=OFF -DGGML_FMA=OFF -DGGML_F16C=OFF"
    fi

    echo "  -> cargo build --release --target ${RUST_TARGET} -p hime-ffi --features voice"
    env \
        "CARGO_TARGET_${ENV_KEY}_LINKER=${LINKER_WRAPPER}" \
        "CC_${RUST_TARGET//-/_}=${LINKER}" \
        "CXX_${RUST_TARGET//-/_}=${CXX_BIN}" \
        "AR_${RUST_TARGET//-/_}=${AR}" \
        "TRANSCRIBE_CMAKE_ARGS=${CMAKE_EXTRA}" \
        cargo build --release --target "${RUST_TARGET}" -p hime-ffi --features voice \
            --manifest-path "${ROOT_DIR}/Cargo.toml"

    SO_SRC="${TARGET_DIR}/${RUST_TARGET}/release/libhime_ffi.so"
    test -f "${SO_SRC}" || { echo "error: ${SO_SRC} not found" >&2; exit 1; }
    mkdir -p "${JNI_LIBS_DIR}/${abi}"
    cp "${SO_SRC}" "${JNI_LIBS_DIR}/${abi}/libhime_ffi.so"
    if [ -x "${HOST_PREBUILT}/llvm-strip" ]; then
        "${HOST_PREBUILT}/llvm-strip" --strip-unneeded "${JNI_LIBS_DIR}/${abi}/libhime_ffi.so"
    fi
done

echo "==> Syncing bundled schemes & shuangpin assets (omitting py.hidx for compact APK)"
ASSETS_DIR="${SCRIPT_DIR}/app/src/main/assets"
rm -rf "${ASSETS_DIR}/schemes" "${ASSETS_DIR}/shuangpin"
mkdir -p "${ASSETS_DIR}/schemes" "${ASSETS_DIR}/shuangpin"

rsync -a --exclude='.DS_Store' --exclude='*.hidx' \
    "${ROOT_DIR}/data/schemes/" "${ASSETS_DIR}/schemes/"
if [ -d "${ROOT_DIR}/data/shuangpin" ]; then
    rsync -a --exclude='.DS_Store' \
        "${ROOT_DIR}/data/shuangpin/" "${ASSETS_DIR}/shuangpin/"
fi

# Ensure Gradle finds the SDK without requiring a committed local.properties
cat > "${SCRIPT_DIR}/local.properties" <<EOF
sdk.dir=${ANDROID_HOME}
EOF

echo "==> Running Gradle build (${BUILD_VARIANT})"
cd "${SCRIPT_DIR}"
GRADLE_ABI_PROP="-PhimeAbis=${ABIS}"
if [ "${SKIP_TESTS}" -eq 0 ]; then
    ./gradlew testDebugUnitTest "${GRADLE_ABI_PROP}"
fi

if [ "${BUILD_VARIANT}" = "release" ]; then
    RELEASE_SIGN_PROP=""
    if [ "${RELEASE_DEBUG_SIGN}" -eq 1 ]; then
        RELEASE_SIGN_PROP="-PhimeReleaseSignWithDebug=true"
    fi
    ./gradlew assembleRelease "${GRADLE_ABI_PROP}" ${RELEASE_SIGN_PROP}
    APK_PATH="${SCRIPT_DIR}/app/build/outputs/apk/release/app-release-unsigned.apk"
    [ -f "${SCRIPT_DIR}/app/build/outputs/apk/release/app-release.apk" ] && \
        APK_PATH="${SCRIPT_DIR}/app/build/outputs/apk/release/app-release.apk"
else
    ./gradlew assembleDebug "${GRADLE_ABI_PROP}"
    APK_PATH="${SCRIPT_DIR}/app/build/outputs/apk/debug/app-debug.apk"
fi

echo "==> Built APK: ${APK_PATH}"
ls -lh "${APK_PATH}"

if [ "${DO_INSTALL}" -eq 1 ]; then
    ADB="${ANDROID_HOME}/platform-tools/adb"
    echo "==> Installing via ${ADB}"
    "${ADB}" install -r "${APK_PATH}"
fi
