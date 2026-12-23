#!/bin/sh
# Installs aheno: one small program, nothing else. No admin password needed.
# Everything runs from main at the end, so half a download does nothing.
set -eu

main() {
    [ "$(uname -s)" = Darwin ] || fail "this only works on a Mac."
    # The real chip, even in a terminal that runs through Rosetta.
    case "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" in
        1) chip=arm64 ;;
        *) chip=x86_64 ;;
    esac
    from="${AHENO_FROM:-https://github.com/farilyaz/Ahenobarbus/releases/latest/download}"
    file="aheno-$chip.tar.gz"
    temp=$(mktemp -d)
    trap 'rm -rf "$temp"' EXIT

    echo "Downloading aheno for $chip..."
    curl -fsSL "$from/$file" -o "$temp/$file" || fail "could not download $from/$file"
    curl -fsSL "$from/$file.sha256" -o "$temp/$file.sha256" || fail "could not download the checksum"
    (cd "$temp" && shasum -a 256 -c "$file.sha256" >/dev/null 2>&1) || fail "the download is damaged. Nothing was installed."
    tar xzf "$temp/$file" -C "$temp"
    "$temp/aheno" --version >/dev/null || fail "the program does not start on this Mac. Nothing was installed."

    folder=$(pick)
    mkdir -p "$folder"
    # Copy first and then rename, so a running guard is never left without its program.
    cp "$temp/aheno" "$folder/.aheno-new"
    mv -f "$folder/.aheno-new" "$folder/aheno"
    echo "Installed $("$folder/aheno" --version) in $folder"

    # After an update, let a guard that already runs use the new version.
    launchctl kickstart -k "gui/$(id -u)/io.github.farilyaz.ahenobarbus" >/dev/null 2>&1 &&
        echo "Protection is on and now uses this version."

    other=$(command -v aheno || true)
    if [ -z "$other" ]; then
        echo
        echo "Your terminal does not look in that folder yet. Run this once, then open a new window:"
        echo "  echo 'export PATH=\"$folder:\$PATH\"' >> ~/.zprofile"
        echo
        echo "Then choose what to turn on:  $folder/aheno setup"
        return
    fi
    [ "$other" = "$folder/aheno" ] || echo "Note: your terminal finds another copy first, in $other"
    echo "Next, choose what to turn on:  aheno setup"
}

fail() {
    echo "aheno: $1" >&2
    exit 1
}

# Where aheno already is, or a folder your terminal looks in, or your own.
pick() {
    if [ -n "${AHENO_DIR:-}" ]; then
        echo "$AHENO_DIR"
        return
    fi
    for d in "$HOME/.local/bin" "$HOME/.cargo/bin" /usr/local/bin /opt/homebrew/bin; do
        if [ -f "$d/aheno" ] && [ ! -L "$d/aheno" ] && [ -w "$d" ]; then
            echo "$d"
            return
        fi
    done
    for d in "$HOME/.local/bin" /usr/local/bin /opt/homebrew/bin; do
        case ":$PATH:" in
            *":$d:"*) if [ -w "$d" ]; then echo "$d"; return; fi ;;
        esac
    done
    echo "$HOME/.local/bin"
}

main
