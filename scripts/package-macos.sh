#!/bin/sh
# Builds the macOS app bundle:
#
#   src-tauri/target/release/bundle/macos/Agent Plugins.app
#
# The bundle is signed ad hoc, which is what lets macOS ask for Local Network
# access under the app's own name. It is not notarized.

set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
crate="$root/src-tauri"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$crate/Cargo.toml" | head -n 1)

# gpui compiles its shaders with the Metal toolchain, a separate Xcode
# download that the Command Line Tools alone do not have. Without it, compile
# the shaders when the app starts.
features=""
if ! xcrun metal --version >/dev/null 2>&1; then
  features="--features runtime-shaders"
fi

# shellcheck disable=SC2086 # $features is empty or two words
cargo build --release --manifest-path "$crate/Cargo.toml" --bin agent-plugins $features

app="$crate/target/release/bundle/macos/Agent Plugins.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$crate/target/release/agent-plugins" "$app/Contents/MacOS/agent-plugins"
cp "$crate/icons/icon.icns" "$app/Contents/Resources/icon.icns"
sed "s/VERSION/$version/g" "$crate/macos/Info.plist" > "$app/Contents/Info.plist"
codesign --force --sign - "$app"

echo "Built $app"
