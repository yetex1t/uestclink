#!/bin/bash
# Publish a universal macOS app or a DMG containing it.
set -euo pipefail

usage() {
    echo "Usage: bash build-macos.sh [--package]"
}
if (( $# > 1 )); then
    usage >&2
    exit 2
fi
case "${1-}" in
    "") package=false ;;
    --package) package=true ;;
    -h|--help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
esac

CDPATH= cd -P -- "$(dirname -- "$0")"
if [[ $(uname -s) != Darwin ]]; then
    echo "Run this script on macOS." >&2
    exit 1
fi

# Build both architectures for the minimum macOS version advertised by the app.
plist=packaging/macos/Info.plist
MACOSX_DEPLOYMENT_TARGET=$(/usr/libexec/PlistBuddy -c "Print :LSMinimumSystemVersion" "$plist")
export MACOSX_DEPLOYMENT_TARGET
plutil -lint "$plist" packaging/macos/*.lproj/InfoPlist.strings
xcrun --find lipo >/dev/null

# Only the final executable skips linker signing. Sign after assembling the bundle.
target_dir=${CARGO_TARGET_DIR:-"$PWD/target"}
arm=aarch64-apple-darwin
intel=x86_64-apple-darwin
for arch in "$arm" "$intel"; do
    cargo rustc --release --locked --bin uestclink --target-dir "$target_dir" \
        --target "$arch" -- -C link-arg=-Wl,-no_adhoc_codesign
done

dist="$PWD/dist/macos"
mkdir -p "$dist"
# Keep the staged app and its backup on the same volume for renames.
work=$(mktemp -d "$dist/.macos.XXXXXXXX")
dest="$dist/UESTCLink.app"
mounted=
cleanup() {
    # Never remove the staging directory while the image is mounted inside it.
    if [[ -n $mounted ]]; then
        hdiutil detach "$mounted" || return 1
    fi
    # Restore the last build if publishing the new app was interrupted.
    if [[ -d "$work/previous.app" && ! -e "$dest" && ! -L "$dest" ]]; then
        mv "$work/previous.app" "$dest" || return 1
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT
image="$work/image"
app="$image/UESTCLink.app"
contents="$app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources"
exe="$contents/MacOS/uestclink"
xcrun lipo -create "$target_dir/$arm/release/uestclink" \
    "$target_dir/$intel/release/uestclink" -output "$exe"
xcrun lipo "$exe" -verify_arch arm64 x86_64
chmod 755 "$exe"

# Use Cargo's release version for both the app and the DMG filename.
id=$(cargo pkgid --locked -p uestclink)
version=${id##*#}
version=${version##*@}
cp "$plist" "$contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $version" "$contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion ${BUILD_NUMBER:-1}" "$contents/Info.plist"
plutil -lint "$contents/Info.plist"
for locale in packaging/macos/*.lproj; do
    mkdir -p "$contents/Resources/${locale##*/}"
    cp "$locale/InfoPlist.strings" "$contents/Resources/${locale##*/}/"
done

icons="$work/UESTCLink.iconset"
mkdir -p "$icons"
for size in 16 32 128 256 512; do
    icon="$icons/icon_${size}x${size}"
    half=$((size / 2))
    # Reuse the previous @2x image when its pixel dimensions match.
    previous="$icons/icon_${half}x${half}@2x.png"
    if [[ -f "$previous" ]]; then
        cp "$previous" "$icon.png"
    else
        sips -z "$size" "$size" assets/icons/logo.png --out "$icon.png" >/dev/null
    fi
    retina=$((size * 2))
    sips -z "$retina" "$retina" assets/icons/logo.png --out "$icon@2x.png" >/dev/null
done
iconutil --convert icns "$icons" --output "$contents/Resources/UESTCLink.icns"

# The ad hoc signature covers both slices, Info.plist and the finished resources.
codesign --sign - "$app"
codesign --verify --strict --all-architectures "$app"

if [[ $package == true ]]; then
    name="UESTCLink-$version-macos-universal.dmg"
    output="$work/$name"
    if [[ -d "$dist/$name" || -L "$dist/$name" ]]; then
        echo "Unexpected DMG destination: $dist/$name" >&2
        exit 1
    fi
    ln -s /Applications "$image/Applications"
    # Store both pixel densities in one TIFF so Finder keeps the same icon layout.
    sips -s format png packaging/macos/dmg.svg --out "$work/bg@2x.png" >/dev/null
    sips -z 320 640 "$work/bg@2x.png" --out "$work/bg.png" >/dev/null
    tiffutil -cathidpicheck "$work/bg.png" "$work/bg@2x.png" -out "$image/.background.tiff"

    # The background bookmark needs the file ID assigned on the mounted image.
    writable="$work/writable.dmg"
    hdiutil create -volname UESTCLink -fs HFS+ -srcfolder "$image" -format UDRW -o "$writable"
    # Write Finder's layout without opening a window or requesting Automation access.
    hdiutil attach -nobrowse -mountpoint "$work/volume" "$writable" >/dev/null
    mounted="$work/volume"
    xcrun swift packaging/macos/dmg.swift "$mounted"
    hdiutil detach "$mounted"
    mounted=
    # Verify the compressed image before replacing the published DMG.
    hdiutil convert "$writable" -format UDZO -o "$output"
    hdiutil verify "$output"
    mv -f "$output" "$dist/$name"
    printf '%s\n' "$dist/$name"
    # Packaging leaves the standalone app in dist untouched.
    exit 0
fi

# Replace the entire bundle so files from previous builds cannot linger.
if [[ -L "$dest" || ( -e "$dest" && ! -f "$dest/Contents/MacOS/uestclink" ) ]]; then
    echo "Refusing to replace an unexpected file or directory: $dest" >&2
    exit 1
fi
if [[ -d "$dest" ]]; then
    mv "$dest" "$work/previous.app"
fi
mv "$app" "$dest"
printf '%s\n' "$dest"
