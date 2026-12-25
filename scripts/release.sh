#!/bin/sh
# Publishes the version in Cargo.toml on GitHub: tests, builds, tries the installer, uploads.
# Runs on your own Mac, because GitHub often has no Mac free for hours.
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
stop() { echo "release: $1" >&2; exit 1; }
[ -z "$(git status --porcelain)" ] || stop "commit your changes first"
git fetch -q origin main
[ "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" ] || stop "push main first"
[ -z "$(git ls-remote --tags origin "v$version")" ] || stop "v$version is already published"
[ "$(sed -n 's/^## //p' CHANGELOG.md | head -1)" = "$version" ] || stop "CHANGELOG.md does not start with $version"
grep -q "\"version\": \"$version\"" .claude-plugin/marketplace.json || stop ".claude-plugin/marketplace.json has another version"
cargo test --locked
scripts/package.sh

temp=$(mktemp -d)
trap 'rm -rf "$temp"' EXIT
cp dist/*.tar.xz dist/*.sha256 "$temp/"
AHENO_FROM="file://$temp" AHENO_DIR="$temp/bin" sh install.sh </dev/null | cat
[ "$("$temp/bin/aheno" --version)" = "aheno $version" ] || stop "the installed program has another version"

awk '/^## /{n++} n==1 && !/^## /' CHANGELOG.md >"$temp/notes.md"
gh release create "v$version" dist/*.tar.xz dist/*.sha256 install.sh \
    --repo farilyaz/ahenobarbus --target "$(git rev-parse HEAD)" --title "v$version" --notes-file "$temp/notes.md"
# The website hands out the same files, which is faster. Its repository is next to this one.
site=${AHENO_SITE:-../site}
if [ -d "$site/dl" ]; then
    git -C "$site" pull -q --ff-only
    cp dist/*.tar.xz dist/*.sha256 "$site/dl/"
    cp install.sh "$site/install.sh"
    git -C "$site" add dl install.sh
    git -C "$site" commit -qm "aheno $version" -- dl install.sh
    git -C "$site" push -q
fi
echo "Next, copy dist/aheno.rb to Formula/ in farilyaz/homebrew-tap."
