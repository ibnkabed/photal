#!/bin/bash
# Builds dist/Photal.app and dist/Photal-Mac.dmg for Macs with Apple silicon.
#   bash packaging/macos/build.sh
# Needs Rust and the Xcode command line tools. The app is signed ad hoc, not notarized.
set -euo pipefail
cd "$(dirname "$0")/../.."
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
[ -n "$version" ] || { echo "no version in Cargo.toml"; exit 1; }
export MACOSX_DEPLOYMENT_TARGET=${MACOSX_DEPLOYMENT_TARGET:-14.0}
triple=aarch64-apple-darwin
# Fonts for the languages the interface's own fonts lack, built into the program (ATTRIBUTION.md, craft-fonts).
fonts=$PWD/target/craft-fonts
if [ ! -f "$fonts/fonts/manifest.txt" ]; then
  git init -q "$fonts"
  git -C "$fonts" fetch -q --depth 1 https://github.com/storytold/craft-fonts "$(cat packaging/craft-fonts.commit)"
  git -C "$fonts" checkout -q FETCH_HEAD
fi
export CRAFT_FONTS_DIR=$fonts CRAFT_FONTS_REQUIRED=1
# ONNX Runtime asks for the system's version through clang's own runtime library, which rustc does not link.
runtime=$(xcrun clang --print-resource-dir)/lib/darwin/libclang_rt.osx.a
test -f "$runtime"
export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=$runtime"
# The commit and the date that About and --version show.
PHOTAL_BUILD_SHA=$(git rev-parse HEAD) PHOTAL_BUILD_DATE=$(date +%F)
export PHOTAL_BUILD_SHA PHOTAL_BUILD_DATE
cargo build --release --locked --target $triple -p photal -p photal-cli

app=dist/Photal.app
rm -rf dist && mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/licenses"
out=${CARGO_TARGET_DIR:-target}/$triple/release
cp "$out/photal" "$out/photal-cli" "$app/Contents/MacOS/"
sed -e "s/@VERSION@/$version/" -e "s/@MINIMUM@/$MACOSX_DEPLOYMENT_TARGET/" packaging/macos/Info.plist.in > "$app/Contents/Info.plist"
python3 ci/version_guard.py number "$app/Contents/Info.plist"
# `number` hands APP_BUILD to the next workflow steps only; the check below runs in this one.
APP_BUILD=$(/usr/libexec/PlistBuddy -c "Print :CFBundleVersion" "$app/Contents/Info.plist")
export APP_BUILD
cp -R free-fonts library "$app/Contents/Resources/"
mkdir -p "$app/Contents/Resources/assets"
cp -R assets/templates assets/textures "$app/Contents/Resources/assets/"
cp LICENSE-MIT LICENSE-APACHE NOTICE ATTRIBUTION.md assets/fonts/OFL-*.txt assets/icons/LICENSE-*.txt assets/dict/LICENSE-*.txt \
  crates/algo/data/LICENSE-*.txt crates/ui-egui/src/i18n/LICENSE-translations.txt "$app/Contents/Resources/licenses/"
for f in "$fonts"/fonts/*/OFL.txt; do cp "$f" "$app/Contents/Resources/licenses/OFL-$(basename "$(dirname "$f")").txt"; done

set=dist/photal.iconset
mkdir "$set"
for s in 16 32 128 256 512; do
  sips -z $s $s assets/app-icon/photal-1024.png --out "$set/icon_${s}x$s.png" > /dev/null
  sips -z $((s * 2)) $((s * 2)) assets/app-icon/photal-1024.png --out "$set/icon_${s}x$s@2x.png" > /dev/null
done
iconutil -c icns "$set" -o "$app/Contents/Resources/photal.icns"
rm -r "$set"

codesign --force --sign - "$app/Contents/MacOS/photal-cli"
codesign --force --deep --sign - "$app"
codesign --verify --deep --strict "$app"
python3 ci/version_guard.py verify "$app/Contents/Info.plist" Mac

stage=$(mktemp -d)
ditto "$app" "$stage/Photal.app"
ln -s /Applications "$stage/Applications"
hdiutil create -quiet -volname Photal -srcfolder "$stage" -ov -format UDZO dist/Photal-Mac.dmg
rm -r "$stage"
(cd dist && shasum -a 256 Photal-Mac.dmg | tee Photal-Mac.dmg.sha256)
