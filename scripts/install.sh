#!/bin/sh
set -eu

REPO="mhdztr/smelt"
VERSION="${SMELT_VERSION:-latest}"
INSTALL_DIR="${SMELT_INSTALL_DIR:-$HOME/.local/bin}"

os="$(uname -s)"
arch="$(uname -m)"

case "$os" in
  Linux)
    case "$arch" in
      x86_64|amd64) target="x86_64-unknown-linux-musl" ;;
      aarch64|arm64) target="aarch64-unknown-linux-musl" ;;
      *) echo "smelt installer: unsupported Linux architecture: $arch" >&2; exit 1 ;;
    esac
    ;;
  Darwin)
    case "$arch" in
      arm64|aarch64) target="aarch64-apple-darwin" ;;
      x86_64|amd64) target="x86_64-apple-darwin" ;;
      *) echo "smelt installer: unsupported macOS architecture: $arch" >&2; exit 1 ;;
    esac
    ;;
  *)
    echo "smelt installer: unsupported OS: $os (on Windows, use install.ps1)" >&2
    exit 1
    ;;
esac

archive="smelt-${target}.tar.gz"
if [ "$VERSION" = "latest" ]; then
  base_url="https://github.com/${REPO}/releases/latest/download"
else
  base_url="https://github.com/${REPO}/releases/download/${VERSION}"
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT INT TERM

echo "Downloading ${archive} (${VERSION})..."
curl -fsSL "${base_url}/${archive}" -o "${tmp}/${archive}"
curl -fsSL "${base_url}/checksums.sha256" -o "${tmp}/checksums.sha256"

expected="$(awk -v f="$archive" '$2 == f || $2 == "./" f { print $1; exit }' "${tmp}/checksums.sha256")"
if [ -z "$expected" ]; then
  echo "smelt installer: checksum entry missing for ${archive}" >&2
  exit 1
fi

if command -v sha256sum >/dev/null 2>&1; then
  actual="$(sha256sum "${tmp}/${archive}" | awk '{ print $1 }')"
elif command -v shasum >/dev/null 2>&1; then
  actual="$(shasum -a 256 "${tmp}/${archive}" | awk '{ print $1 }')"
else
  echo "smelt installer: need sha256sum or shasum to verify download" >&2
  exit 1
fi

if [ "$actual" != "$expected" ]; then
  echo "smelt installer: checksum mismatch for ${archive}" >&2
  exit 1
fi

tar -xzf "${tmp}/${archive}" -C "${tmp}"
mkdir -p "${INSTALL_DIR}"
install -m 755 "${tmp}/smelt" "${INSTALL_DIR}/smelt"

echo "Installed $("${INSTALL_DIR}/smelt" --version) to ${INSTALL_DIR}/smelt"
case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *)
    echo "Add ${INSTALL_DIR} to your PATH to run 'smelt' from any terminal:"
    echo "  export PATH=\"${INSTALL_DIR}:\$PATH\""
    ;;
esac
