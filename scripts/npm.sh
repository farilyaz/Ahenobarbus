#!/bin/sh
# Builds the npm package in target/npm, for Apple silicon and Intel.
# Then publish it with: npm publish ./target/npm
# npm does not accept the name "aheno": too similar to "hono".
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# Keep the folder names of this computer out of the program.
CARGO_ENCODED_RUSTFLAGS=$(printf -- '--remap-path-prefix=%s=/build\037--remap-path-prefix=%s=/build/aheno' "$HOME" "$PWD")
export CARGO_ENCODED_RUSTFLAGS
rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null 2>&1
cargo build --release --locked --target aarch64-apple-darwin --target x86_64-apple-darwin
# Start empty, or old files would be published too.
rm -rf target/npm
mkdir -p target/npm/bin
lipo -create -output target/npm/bin/aheno target/aarch64-apple-darwin/release/aheno target/x86_64-apple-darwin/release/aheno
codesign --force --sign - target/npm/bin/aheno
cp LICENSE target/npm/
sed 's#(assets/#(https://raw.githubusercontent.com/farilyaz/ahenobarbus/main/assets/#; s#src="assets/#src="https://raw.githubusercontent.com/farilyaz/ahenobarbus/main/assets/#; s#(docs/#(https://github.com/farilyaz/ahenobarbus/blob/main/docs/#g; s#(CHANGELOG.md)#(https://github.com/farilyaz/ahenobarbus/blob/main/CHANGELOG.md)#; s#(LICENSE)#(https://github.com/farilyaz/ahenobarbus/blob/main/LICENSE)#g' README.md > target/npm/README.md
cat > target/npm/package.json <<JSON
{
  "name": "ahenobarbus",
  "version": "$version",
  "description": "Run many AI agents without freezing your Mac",
  "keywords": ["macos", "ai-agents", "claude-code", "codex", "cpu", "memory", "cli"],
  "homepage": "https://github.com/farilyaz/ahenobarbus",
  "repository": { "type": "git", "url": "git+https://github.com/farilyaz/ahenobarbus.git" },
  "bugs": "https://github.com/farilyaz/ahenobarbus/issues",
  "license": "MIT",
  "author": "farilyaz",
  "os": ["darwin"],
  "cpu": ["arm64", "x64"],
  "bin": { "aheno": "bin/aheno", "ahenobarbus": "bin/aheno" },
  "files": ["bin"]
}
JSON
echo "Ready: target/npm (ahenobarbus $version)"
