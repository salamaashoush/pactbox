#!/bin/sh
# PactBox one-shot installer (https://salamaashoush.github.io/pactbox/)
#
# Usage:
#   curl --proto '=https' --tlsv1.2 -sSf https://salamaashoush.github.io/pactbox/install.sh | sh
#   curl --proto '=https' --tlsv1.2 -sSf https://salamaashoush.github.io/pactbox/install.sh | sh -s -- -y
#   curl --proto '=https' --tlsv1.2 -sSf https://salamaashoush.github.io/pactbox/install.sh | sh -s -- -y --profile minimal
#
# Environment overrides:
#   PACTUP_REPO     GitHub owner/repo (default: salamaashoush/pactbox)
#   PACTUP_VERSION  Release version or tag (e.g. 0.1.0 or v0.1.0; default: latest)
#   PACTUP_DIR      Installation directory (default: $HOME/.pactup)
#   PACTUP_YES      Set to 1 to skip interactive prompts

set -eu

REPO="${PACTUP_REPO:-salamaashoush/pactbox}"

say() {
  printf 'pactbox-install: %s\n' "$1" >&2
}

err() {
  printf 'pactbox-install: error: %s\n' "$1" >&2
  exit 1
}

check_cmd() {
  command -v "$1" >/dev/null 2>&1
}

need_cmd() {
  if ! check_cmd "$1"; then
    err "required command '$1' was not found on PATH"
  fi
}

detect_target() {
  if [ -n "${PACTUP_TARGET:-}" ]; then
    printf '%s' "$PACTUP_TARGET"
    return
  fi

  _os="$(uname -s)"
  _arch="$(uname -m)"

  case "$_os" in
    Darwin)
      if [ "$_arch" = "x86_64" ] && check_cmd sysctl; then
        if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || printf '0')" = "1" ]; then
          _arch="arm64"
        fi
      fi
      case "$_arch" in
        arm64|aarch64) printf 'aarch64-apple-darwin' ;;
        x86_64|amd64)  printf 'x86_64-apple-darwin' ;;
        *) err "unsupported macOS architecture: $_arch" ;;
      esac
      ;;
    Linux)
      case "$_arch" in
        x86_64|amd64)  printf 'x86_64-unknown-linux-gnu' ;;
        arm64|aarch64) printf 'aarch64-unknown-linux-gnu' ;;
        *) err "unsupported Linux architecture: $_arch" ;;
      esac
      ;;
    MINGW*|MSYS*|CYGWIN*)
      err "Windows detected; run the PowerShell installer instead: irm https://salamaashoush.github.io/pactbox/install.ps1 | iex"
      ;;
    *)
      err "unsupported operating system: $_os"
      ;;
  esac
}

download() {
  _url="$1"
  _out="$2"
  if check_cmd curl; then
    curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location \
      -H "User-Agent: pactbox-install" \
      "$_url" -o "$_out"
  elif check_cmd wget; then
    wget -q --https-only --secure-protocol=TLSv1_2 -U "pactbox-install" "$_url" -O "$_out"
  else
    err "either 'curl' or 'wget' is required to download PactBox"
  fi
}

resolve_tag() {
  _ver="$1"
  if [ -n "$_ver" ] && [ "$_ver" != "latest" ]; then
    case "$_ver" in
      v*) printf '%s' "$_ver" ;;
      *)  printf 'v%s' "$_ver" ;;
    esac
    return
  fi

  _latest_url="https://github.com/${REPO}/releases/latest"
  _final=""
  if check_cmd curl; then
    _final="$(curl --proto '=https' --tlsv1.2 -sSfL -o /dev/null -w '%{url_effective}' \
      -H "User-Agent: pactbox-install" "$_latest_url" 2>/dev/null || true)"
  elif check_cmd wget; then
    _final="$(wget -q --https-only --secure-protocol=TLSv1_2 --server-response --spider \
      -U "pactbox-install" "$_latest_url" 2>&1 \
      | awk '/^  [Ll]ocation:/ { loc=$2 } END { gsub(/\r/, "", loc); print loc }' || true)"
  fi

  case "$_final" in
    */releases/tag/*)
      printf '%s' "${_final##*/releases/tag/}"
      ;;
    *)
      err "could not determine latest release tag for ${REPO} (no published release found?)"
      ;;
  esac
}

sha256_file() {
  if check_cmd sha256sum; then
    sha256sum "$1" | awk '{print tolower($1)}'
  elif check_cmd shasum; then
    shasum -a 256 "$1" | awk '{print tolower($1)}'
  elif check_cmd openssl; then
    openssl dgst -sha256 "$1" | awk '{print tolower($NF)}'
  else
    err "no SHA-256 verification tool found (expected sha256sum, shasum, or openssl)"
  fi
}

verify_checksum() {
  _sums_file="$1"
  _asset="$2"
  _archive="$3"

  _expected="$(awk -v name="$_asset" '
    {
      fname = $2
      sub(/^\*/, "", fname)
      sub(/^\.\//, "", fname)
      if (fname == name) {
        print tolower($1)
        exit
      }
    }
  ' "$_sums_file")"

  if [ -z "$_expected" ]; then
    err "SHA256SUMS does not contain an entry for ${_asset}"
  fi

  _actual="$(sha256_file "$_archive")"
  if [ "$_actual" != "$_expected" ]; then
    err "SHA-256 mismatch for ${_asset}: expected ${_expected}, got ${_actual}"
  fi
}

main() {
  need_cmd tar
  need_cmd mktemp
  need_cmd awk

  _want_yes="${PACTUP_YES:-0}"
  _req_version="${PACTUP_VERSION:-}"

  # Inspect forwarded arguments for -y/--yes and --version/--release without mutating "$@".
  _expect_ver=0
  for _arg in "$@"; do
    if [ "$_expect_ver" = "1" ]; then
      _req_version="$_arg"
      _expect_ver=0
      continue
    fi
    case "$_arg" in
      -y|--yes)
        _want_yes=1
        ;;
      --version|--release)
        _expect_ver=1
        ;;
      --version=*|--release=*)
        _req_version="${_arg#*=}"
        ;;
    esac
  done

  _target="$(detect_target)"
  _tag="$(resolve_tag "$_req_version")"
  _asset="pactup-${_target}.tar.gz"
  _base_url="https://github.com/${REPO}/releases/download/${_tag}"

  _tmpdir="$(mktemp -d 2>/dev/null || mktemp -d -t pactbox-install)"
  trap 'rm -rf "$_tmpdir"' EXIT INT TERM

  say "Downloading pactup ${_tag} (${_target})..."
  download "${_base_url}/SHA256SUMS" "${_tmpdir}/SHA256SUMS"
  download "${_base_url}/${_asset}" "${_tmpdir}/${_asset}"

  say "Verifying SHA-256 checksum..."
  verify_checksum "${_tmpdir}/SHA256SUMS" "$_asset" "${_tmpdir}/${_asset}"

  tar -xzf "${_tmpdir}/${_asset}" -C "$_tmpdir"
  if [ ! -f "${_tmpdir}/pactup" ]; then
    err "archive ${_asset} did not contain expected 'pactup' binary"
  fi
  chmod +x "${_tmpdir}/pactup"

  if [ "$_want_yes" = "1" ]; then
    "${_tmpdir}/pactup" init -y "$@"
  elif [ -t 0 ]; then
    "${_tmpdir}/pactup" init "$@"
  elif [ -r /dev/tty ]; then
    "${_tmpdir}/pactup" init "$@" < /dev/tty
  else
    "${_tmpdir}/pactup" init -y "$@"
  fi
}

main "$@"
