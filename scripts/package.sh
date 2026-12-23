#!/bin/sh
# Builds what people download, in dist/: one small archive per chip, and the Homebrew formula.
set -eu
cd "$(dirname "$0")/.."
rm -rf dist && mkdir dist
# Leave the folders of whoever builds this out of the program.
CARGO_ENCODED_RUSTFLAGS=$(printf -- '--remap-path-prefix=%s=/build\037--remap-path-prefix=%s=/build/aheno' "$HOME" "$PWD")
export CARGO_ENCODED_RUSTFLAGS
for pair in arm64:aarch64 x86_64:x86_64; do
    chip=${pair%%:*} target=${pair##*:}-apple-darwin
    cargo build --release --locked --target "$target"
    mkdir "dist/$chip"
    cp "target/$target/release/aheno" LICENSE "dist/$chip/"
    codesign --force --sign - "dist/$chip/aheno"
    ! strings "dist/$chip/aheno" | grep "$HOME" || { echo "the program names your home folder"; exit 1; }
    tar czf "dist/aheno-$chip.tar.gz" -C "dist/$chip" aheno LICENSE
    (cd dist && shasum -a 256 "aheno-$chip.tar.gz" >"aheno-$chip.tar.gz.sha256" && rm -r "$chip")
done
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
from="https://github.com/farilyaz/Ahenobarbus/releases/download/v$version"
sum() { cut -d' ' -f1 "dist/aheno-$1.tar.gz.sha256"; }
cat >dist/aheno.rb <<RUBY
class Aheno < Formula
  desc "Load balancer for AI agents that keeps your Mac responsive"
  homepage "https://github.com/farilyaz/Ahenobarbus"
  version "$version"
  license "MIT"

  depends_on :macos

  on_macos do
    if Hardware::CPU.arm?
      url "$from/aheno-arm64.tar.gz"
      sha256 "$(sum arm64)"
    else
      url "$from/aheno-x86_64.tar.gz"
      sha256 "$(sum x86_64)"
    end
  end

  def install
    bin.install "aheno"
  end

  def caveats
    <<~EOS
      Turn protection on, now and after every login:
        aheno install
      Let your agents take turns too:
        aheno setup
      Before you uninstall, turn it off:
        aheno uninstall
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/aheno --version")
  end
end
RUBY
ls -l dist
