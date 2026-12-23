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
    from="${AHENO_FROM:-https://github.com/farilyaz/ahenobarbus/releases/latest/download}"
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

    other=$(command -v aheno || true)
    aheno=aheno
    if [ -z "$other" ]; then
        aheno="$folder/aheno"
        echo
        echo "Your terminal does not look in that folder yet. Run this once, then open a new window:"
        echo "  echo 'export PATH=\"$folder:\$PATH\"' >> ~/.zprofile"
        echo
    elif [ "$other" != "$folder/aheno" ]; then
        echo "Note: your terminal finds another copy first, in $other"
    fi

    # Protection is the point, so it is on from the start. After an update, what you chose stays.
    if [ -f "$HOME/Library/LaunchAgents/io.github.farilyaz.ahenobarbus.plist" ]; then
        launchctl kickstart -k "gui/$(id -u)/io.github.farilyaz.ahenobarbus" >/dev/null 2>&1 || true
        echo "What you had turned on now uses this version."
    elif [ -t 1 ] && (: </dev/tty) 2>/dev/null; then
        "$folder/aheno" install </dev/tty || echo "Turn protection on with: $aheno install"
        echo "To only watch: $aheno install --watch. To turn it off: $aheno uninstall"
    else
        # Agents install without a terminal. What runs all the time is for a person to decide.
        echo "Protection is not on yet. Run this next: $aheno setup"
        echo "If an agent runs it, a window on this Mac asks the person for one click."
        return
    fi
    echo "Let your agents take turns too: $aheno setup"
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
