#!/bin/sh
set -eu

fail() { printf 'cx: %s\n' "$*" >&2; exit 1; }

install_cx() {
    os=$(uname -s)
    arch=$(uname -m)
    case "$os/$arch" in
        Darwin/arm64)  target=aarch64-apple-darwin ;;
        Darwin/x86_64) target=x86_64-apple-darwin ;;
        Linux/aarch64|Linux/arm64) target=aarch64-unknown-linux-musl ;;
        Linux/x86_64)  target=x86_64-unknown-linux-musl ;;
        *) fail "no binary for $os/$arch" ;;
    esac

    dest=${CX_INSTALL_DIR:-"${HOME:?set HOME or CX_INSTALL_DIR}/.local/bin"}
    mkdir -p "$dest"
    [ ! -d "$dest/cx" ] || fail "$dest/cx is a directory"
    work=$(mktemp -d "$dest/.cx-install.XXXXXX")
    trap 'rm -rf "$work"' EXIT
    trap 'exit 1' HUP INT TERM

    releases=https://github.com/theiskaa/cx/releases/latest/download
    asset=cx-$target
    printf 'Downloading %s…\n' "$asset"
    curl --proto '=https' -fsSL "$releases/$asset" -o "$work/cx"
    curl --proto '=https' -fsSL "$releases/SHA256SUMS" -o "$work/SHA256SUMS"
    expected=$(awk -v asset="$asset" '$2 == asset { print $1 }' "$work/SHA256SUMS")
    if command -v sha256sum >/dev/null 2>&1; then
        hash=$(sha256sum < "$work/cx")
    else
        hash=$(shasum -a 256 < "$work/cx")
    fi
    [ "${hash%% *}" = "$expected" ] || fail "checksum mismatch for $asset"

    chmod 755 "$work/cx"
    mv -f "$work/cx" "$dest/cx"
    printf 'Installed %s/cx\n' "$dest"
    case ":${PATH:-}:" in
        *":$dest:"*) ;;
        *) printf 'Add %s to your PATH to run cx.\n' "$dest" ;;
    esac
}

install_cx
