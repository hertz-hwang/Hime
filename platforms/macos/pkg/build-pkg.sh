#!/bin/bash
# Package a built Hime.app bundle into a macOS Installer product archive (.pkg)
# that installs into /Library/Input Methods/Hime.app.
#
# Usage:
#   platforms/macos/pkg/build-pkg.sh \
#     --app platforms/macos/build/Hime.app \
#     --version v0.2.1 \
#     --arch universal \
#     --out dist/v0.2.1/Hime-v0.2.1-macos-universal.pkg
set -euo pipefail

PKG_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MACOS_DIR="$(cd "${PKG_DIR}/.." && pwd)"

APP_BUNDLE="${MACOS_DIR}/build/Hime.app"
OUT_PKG=""
VERSION=""
ARCH=""
INSTALLER_SIGN_ID="${HIME_INSTALLER_IDENTITY:-}"

usage() {
    cat <<EOF
Usage: $0 [options]

Build a macOS Installer (.pkg) product archive for Hime.app.

Options:
  --app <path>       Path to built Hime.app (default: ${APP_BUNDLE})
  --out <path>       Output .pkg path (required)
  --version <ver>    Package version label (default: CFBundleShortVersionString from Info.plist)
  --arch <arch>      Target arch: universal | arm64 | x86_64 (default: detected from binary)
  --sign <identity>  Developer ID Installer identity (default: \$HIME_INSTALLER_IDENTITY)
  -h, --help         Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --app)
            APP_BUNDLE="${2:-}"
            shift 2
            ;;
        --out)
            OUT_PKG="${2:-}"
            shift 2
            ;;
        --version)
            VERSION="${2:-}"
            shift 2
            ;;
        --arch)
            ARCH="${2:-}"
            shift 2
            ;;
        --sign)
            INSTALLER_SIGN_ID="${2:-}"
            shift 2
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

if [[ "$(uname -s)" != "Darwin" ]]; then
    echo "error: macOS .pkg packaging requires a macOS host" >&2
    exit 1
fi

if [[ -z "${OUT_PKG}" ]]; then
    echo "error: --out <path> is required" >&2
    exit 1
fi

if [[ ! -d "${APP_BUNDLE}" || ! -f "${APP_BUNDLE}/Contents/Info.plist" || ! -x "${APP_BUNDLE}/Contents/MacOS/Hime" ]]; then
    echo "error: valid Hime.app bundle not found at ${APP_BUNDLE}" >&2
    exit 1
fi

INFO_PLIST="${APP_BUNDLE}/Contents/Info.plist"
BUNDLE_ID="$(plutil -extract CFBundleIdentifier raw "${INFO_PLIST}" 2>/dev/null || echo "com.hime.inputmethod.Hime")"
MIN_OS="$(plutil -extract LSMinimumSystemVersion raw "${INFO_PLIST}" 2>/dev/null || echo "13.0")"
PLIST_VERSION="$(plutil -extract CFBundleShortVersionString raw "${INFO_PLIST}" 2>/dev/null || echo "0.0.0")"

if [[ -z "${VERSION}" ]]; then
    PKG_VERSION="${PLIST_VERSION}"
else
    PKG_VERSION="${VERSION#v}"
fi
if [[ -z "${PKG_VERSION}" ]]; then
    echo "error: resolved package version must not be empty" >&2
    exit 1
fi

if [[ -z "${ARCH}" ]]; then
    DETECTED_ARCHS="$(lipo -archs "${APP_BUNDLE}/Contents/MacOS/Hime" 2>/dev/null || uname -m)"
    if grep -qw "arm64" <<< "${DETECTED_ARCHS}" && grep -qw "x86_64" <<< "${DETECTED_ARCHS}"; then
        ARCH="universal"
    elif grep -qw "arm64" <<< "${DETECTED_ARCHS}"; then
        ARCH="arm64"
    elif grep -qw "x86_64" <<< "${DETECTED_ARCHS}"; then
        ARCH="x86_64"
    else
        echo "error: could not determine architecture from '${DETECTED_ARCHS}'" >&2
        exit 1
    fi
fi

case "${ARCH}" in
    universal) HOST_ARCHS="arm64,x86_64" ;;
    arm64)     HOST_ARCHS="arm64" ;;
    x86_64)    HOST_ARCHS="x86_64" ;;
    *)
        echo "error: unsupported arch '${ARCH}' (expected universal, arm64, or x86_64)" >&2
        exit 1
        ;;
esac

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/hime-pkg.XXXXXX")"
trap 'rm -rf "${WORK_DIR}"' EXIT

STAGE_ROOT="${WORK_DIR}/root"
STAGE_SCRIPTS="${WORK_DIR}/scripts"
STAGE_RESOURCES="${WORK_DIR}/resources"
COMPONENT_PKG="${WORK_DIR}/Hime-component.pkg"
DISTRIBUTION_XML="${WORK_DIR}/distribution.xml"
TEMP_OUT_PKG="${WORK_DIR}/Hime-product.pkg"

mkdir -p "${STAGE_ROOT}" "${STAGE_SCRIPTS}" "${STAGE_RESOURCES}"

# Stage a clean payload root containing only Hime.app (preserving code signature and metadata).
ditto "${APP_BUNDLE}" "${STAGE_ROOT}/Hime.app"

# Stage maintainer scripts with explicit executable permissions.
cp "${PKG_DIR}/scripts/preinstall" "${STAGE_SCRIPTS}/preinstall"
cp "${PKG_DIR}/scripts/postinstall" "${STAGE_SCRIPTS}/postinstall"
chmod 0755 "${STAGE_SCRIPTS}/preinstall" "${STAGE_SCRIPTS}/postinstall"

# Build the component package targeting /Library/Input Methods/Hime.app.
pkgbuild \
    --root "${STAGE_ROOT}" \
    --component-plist "${PKG_DIR}/component.plist" \
    --scripts "${STAGE_SCRIPTS}" \
    --identifier "${BUNDLE_ID}" \
    --version "${PKG_VERSION}" \
    --install-location "/Library/Input Methods" \
    --ownership recommended \
    "${COMPONENT_PKG}"

# Stage localized installer resources and substitute version placeholders.
cp -R "${PKG_DIR}/resources/en.lproj" "${PKG_DIR}/resources/zh-Hans.lproj" "${STAGE_RESOURCES}/"
find "${STAGE_RESOURCES}" -name '.DS_Store' -delete
python3 - "${STAGE_RESOURCES}" "${PKG_VERSION}" <<'PY'
import html, pathlib, sys
root = pathlib.Path(sys.argv[1])
version = html.escape(sys.argv[2], quote=True)
for path in root.rglob("*.html"):
    text = path.read_text(encoding="utf-8")
    path.write_text(text.replace("__VERSION__", version), encoding="utf-8")
PY

# Generate the product Distribution XML with OS, architecture, and domain constraints.
python3 - "${DISTRIBUTION_XML}" "${BUNDLE_ID}" "${PKG_VERSION}" "${MIN_OS}" "${HOST_ARCHS}" <<'PY'
import pathlib, sys
from xml.sax.saxutils import quoteattr

dist_path, bundle_id, version, min_os, host_archs = sys.argv[1:6]
xml = f"""<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
    <title>HIME_INSTALLER_TITLE</title>
    <welcome file="welcome.html" mime-type="text/html"/>
    <conclusion file="conclusion.html" mime-type="text/html"/>
    <pkg-ref id={quoteattr(bundle_id)}/>
    <options customize="never" require-scripts="false" rootVolumeOnly="true" hostArchitectures={quoteattr(host_archs)}/>
    <domains enable_anywhere="false" enable_currentUserHome="false" enable_localSystem="true"/>
    <volume-check>
        <allowed-os-versions>
            <os-version min={quoteattr(min_os)}/>
        </allowed-os-versions>
    </volume-check>
    <choices-outline>
        <line choice="default">
            <line choice={quoteattr(bundle_id)}/>
        </line>
    </choices-outline>
    <choice id="default"/>
    <choice id={quoteattr(bundle_id)} visible="false">
        <pkg-ref id={quoteattr(bundle_id)}/>
    </choice>
    <pkg-ref id={quoteattr(bundle_id)} version={quoteattr(version)} onConclusion="none">Hime-component.pkg</pkg-ref>
</installer-gui-script>
"""
pathlib.Path(dist_path).write_text(xml, encoding="utf-8")
PY

PRODUCTBUILD_ARGS=(
    --distribution "${DISTRIBUTION_XML}"
    --resources "${STAGE_RESOURCES}"
    --package-path "${WORK_DIR}"
)
if [[ -n "${INSTALLER_SIGN_ID}" ]]; then
    echo "==> Signing installer package (identity: ${INSTALLER_SIGN_ID})"
    PRODUCTBUILD_ARGS+=(--sign "${INSTALLER_SIGN_ID}")
fi

productbuild "${PRODUCTBUILD_ARGS[@]}" "${TEMP_OUT_PKG}"
xar -t -f "${TEMP_OUT_PKG}" >/dev/null

mkdir -p "$(dirname "${OUT_PKG}")"
mv -f "${TEMP_OUT_PKG}" "${OUT_PKG}"
echo "==> Packaged ${OUT_PKG}"
