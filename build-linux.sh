#!/bin/sh
# Publish the Linux executable or packages for all three distributions.
set -eu

usage() {
    echo "Usage: sh build-linux.sh [--package]"
}

if [ "$#" -gt 1 ]; then
    usage >&2
    exit 2
fi
case "${1-}" in
    "") package=false ;;
    --package) package=true ;;
    -h|--help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
esac

# Ignore CDPATH so relative paths resolve from the caller's directory.
CDPATH= cd -P -- "$(dirname -- "$0")"
# Standalone builds can run without nFPM.
if [ "$package" = true ] && ! command -v nfpm >/dev/null 2>&1; then
    echo "Install nFPM first: https://github.com/goreleaser/nfpm/releases" >&2
    exit 1
fi

# Cargo adds the target triple to the output path for explicit targets.
target=${CARGO_TARGET_DIR:-target}
cargo build --locked --release --bin uestclink --target-dir "$target"
if [ -n "${CARGO_BUILD_TARGET:-}" ]; then
    target="$target/$CARGO_BUILD_TARGET"
fi
binary="$target/release/uestclink"
if [ ! -s "$binary" ]; then
    echo "Missing build output: $binary" >&2
    exit 1
fi

dist="$PWD/dist/linux"
mkdir -p "$dist"
# Stage on the destination filesystem so each rename is atomic.
stage=$(mktemp -d "$dist/.build.XXXXXXXX")
trap 'rm -f -- "$stage"/*; rmdir -- "$stage"' EXIT

# Check the entire set before replacing any previous build.
publish() {
    for name do
        if [ ! -s "$stage/$name" ] || [ -d "$dist/$name" ]; then
            echo "Cannot publish $name: check the build output and destination." >&2
            exit 1
        fi
    done
    for name do
        # Treat the destination as a file even if a directory appeared after validation.
        mv -fT -- "$stage/$name" "$dist/$name"
        printf '%s/%s\n' "$dist" "$name"
    done
}

if [ "$package" = false ]; then
    install -m755 -- "$binary" "$stage/uestclink"
    publish uestclink
    exit 0
fi

# Scan binary data byte by byte regardless of the user's locale.
export LC_ALL=C
export PKG_BINARY="$binary"
# Cargo's package ID can end in either #version or #name@version.
id=$(cargo pkgid --locked -p uestclink)
version=${id##*#}
export PKG_VERSION=${version##*@}
export PKG_MAINTAINER="${PKG_MAINTAINER:-UESTCLink <noreply@example.invalid>}"
export PKG_LICENSE="${PKG_LICENSE:-MIT}"

# Read the ELF machine type so cross-builds use the target architecture.
machine=$(od -An -tx1 -j18 -N2 "$binary" | tr -d ' \n')
case "$machine" in
    3e00) export PKG_ARCH=amd64 ;;
    b700) export PKG_ARCH=arm64 ;;
    *) echo "Unsupported Linux executable: $binary" >&2; exit 1 ;;
esac

# A native build may require a newer glibc than a cross-compiled release.
# Use the highest symbol version as the minimum for all three packages.
PKG_GLIBC=$(grep -aoE 'GLIBC_[0-9]+(\.[0-9]+)+' "$binary" | sort -Vu | tail -n1)
: "${PKG_GLIBC:?Cannot determine the required glibc version}"
export PKG_GLIBC=${PKG_GLIBC#GLIBC_}

# nFPM does not expand the license or Arch packager fields. Quote them as YAML strings.
awk '
    function quote(value) {
        if (value ~ /[\r\n]/) exit 1
        gsub(/\047/, "\047\047", value)
        return "\047" value "\047"
    }
    /^license:/ { print "license: " quote(ENVIRON["PKG_LICENSE"]); next }
    /^      packager:/ { print "      packager: " quote(ENVIRON["PKG_MAINTAINER"]); next }
    { print }
' packaging/linux/nfpm.yaml > "$stage/nfpm.yaml"

base="UESTCLink-$PKG_VERSION-linux-$PKG_ARCH"
make_package() {
    nfpm package --config "$stage/nfpm.yaml" --packager "$1" --target "$stage/$base.$2"
}
make_package deb deb
make_package rpm rpm
make_package archlinux pkg.tar.zst
publish "$base.deb" "$base.rpm" "$base.pkg.tar.zst"
