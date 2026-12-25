#!/usr/bin/env bash
set -euo pipefail

repo="ayoolaowoilu/a-lex"
system="$(uname -s)"
machine="$(uname -m)"

case "$system:$machine" in
  Linux:x86_64|Linux:amd64)
    asset="alex-linux-x86_64"
    ;;
  Darwin:arm64|Darwin:aarch64)
    asset="alex-macos-arm64"
    ;;
  Darwin:x86_64)
    printf '%s\n' "Intel macOS is not currently a published release target." >&2
    exit 1
    ;;
  *)
    printf 'Unsupported platform: %s %s\n' "$system" "$machine" >&2
    exit 1
    ;;
esac

command -v curl >/dev/null 2>&1 || {
  printf '%s\n' "curl is required to install A-LEX." >&2
  exit 1
}

install_dir="${ALEX_INSTALL_DIR:-$HOME/.local/bin}"
mkdir -p "$install_dir"
temp_dir="$(mktemp -d)"
trap 'rm -rf "$temp_dir"' EXIT

release_url="https://github.com/$repo/releases/latest/download"
curl --fail --silent --show-error --location "$release_url/$asset" -o "$temp_dir/alex"
curl --fail --silent --show-error --location "$release_url/SHA256SUMS.txt" -o "$temp_dir/SHA256SUMS.txt"

expected="$(awk -v asset="$asset" '$2 == asset || $2 == "*" asset { print $1; exit }' "$temp_dir/SHA256SUMS.txt")"
if [ -z "$expected" ]; then
  printf 'No checksum found for release asset %s.\n' "$asset" >&2
  exit 1
fi

if command -v sha256sum >/dev/null 2>&1; then
  actual="$(sha256sum "$temp_dir/alex" | awk '{ print $1 }')"
elif command -v shasum >/dev/null 2>&1; then
  actual="$(shasum -a 256 "$temp_dir/alex" | awk '{ print $1 }')"
else
  printf '%s\n' "sha256sum or shasum is required to verify the download." >&2
  exit 1
fi

if [ "$actual" != "$expected" ]; then
  printf '%s\n' "A-LEX download checksum verification failed." >&2
  exit 1
fi

chmod 0755 "$temp_dir/alex"
mv "$temp_dir/alex" "$install_dir/alex"

printf 'Installed A-LEX CLI to %s/alex\n' "$install_dir"
case ":$PATH:" in
  *":$install_dir:"*) ;;
  *)
    printf 'Add it to your PATH with:\n  export PATH="%s:$PATH"\n' "$install_dir"
    ;;
esac
"$install_dir/alex" --version
