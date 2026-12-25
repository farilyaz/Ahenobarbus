#!/bin/sh
# Installs aheno: one small program, nothing else. No admin password needed.
# Everything runs from main at the end, so half a download does nothing.
set -eu

main() {
    [ "$(uname -s)" = Darwin ] || fail "this only works on a Mac."
    # The real chip, even in a terminal that runs through Rosetta.
    case "$(/usr/sbin/sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" in
        1) chip=arm64 ;;
        *) chip=x86_64 ;;
    esac
    temp=$(mktemp -d)
    trap 'rm -rf "$temp"' EXIT

    echo "Downloading aheno for $chip..."
    file="aheno-$chip.tar.xz"
    # Our own site is faster. GitHub has the same files, in case the site does not answer.
    if [ -n "${AHENO_FROM:-}" ]; then
        get "$AHENO_FROM"
    else
        get https://www.aheno.xyz/dl 2>/dev/null || get https://github.com/farilyaz/ahenobarbus/releases/latest/download
    fi || fail "could not download it. Nothing was installed."
    (cd "$temp" && shasum -a 256 -c "$file.sha256" >/dev/null 2>&1) || fail "the download is damaged. Nothing was installed."
    tar xf "$temp/$file" -C "$temp"
    "$temp/aheno" --version >/dev/null || fail "the program does not start on this Mac. Nothing was installed."

    folder=$(pick)
    mkdir -p "$folder"
    before=$("$folder/aheno" --version 2>/dev/null || true)
    # Copy first and then rename, so a running guard is never left without its program.
    cp "$temp/aheno" "$folder/.aheno-new"
    mv -f "$folder/.aheno-new" "$folder/aheno"
    echo "Installed $("$folder/aheno" --version) in $folder"

    other=$(command -v aheno || true)
    aheno=aheno
    if [ -z "$other" ]; then
        aheno="$folder/aheno"
        if [ -z "${AHENO_DIR:-}" ] && add_path; then
            echo "Added that folder to your PATH in $profile. New terminal windows know the command aheno."
        else
            echo "Your terminal does not look in that folder. Add it to your PATH: $folder"
        fi
    elif [ "$other" != "$folder/aheno" ]; then
        echo "Note: your terminal finds another copy first, in $other"
    fi

    # Protection is the point, so it is on from the start. After an update, what you chose stays.
    if [ -f "$HOME/Library/LaunchAgents/io.github.farilyaz.ahenobarbus.plist" ]; then
        # The guard notices a new version by itself, and keeps paused jobs paused meanwhile.
        # Only the oldest ones have to be started again.
        case "$before" in
            "aheno 0.1."* | "aheno 0.2."*)
                launchctl kickstart -k "gui/$(id -u)/io.github.farilyaz.ahenobarbus" >/dev/null 2>&1 || true ;;
        esac
        echo "What you had turned on stays on, and uses this version within a minute."
    elif [ -t 1 ] && (: </dev/tty) 2>/dev/null; then
        "$folder/aheno" setup </dev/tty || echo "Turn it on with: $aheno setup"
    else
        # Agents install without a terminal. What runs all the time is for a person to decide.
        echo "Protection is not on yet. Run this next: $aheno setup"
        echo "If an agent runs it, a window on this Mac asks the person for one click."
    fi
}

# Both files over one connection, and again if the network drops for a moment.
# A server that does not answer costs two seconds, and then curl tries the next one.
get() {
    curl -fsSL --fail-early --retry 3 --connect-timeout 4 \
        "$1/$file" -o "$temp/$file" "$1/$file.sha256" -o "$temp/$file.sha256"
}

# Adds one line to the file that your shell reads when a window opens.
add_path() {
    line="export PATH=\"$folder:\$PATH\" # added by aheno"
    case "${SHELL:-}" in
        */zsh) profile="${ZDOTDIR:-$HOME}/.zprofile" ;;
        */bash)
            # bash reads only the first of these that exists.
            for profile in "$HOME/.bash_profile" "$HOME/.bash_login" "$HOME/.profile" "$HOME/.bash_profile"; do
                [ ! -f "$profile" ] || break
            done ;;
        */fish)
            profile="$HOME/.config/fish/conf.d/aheno.fish"
            line="fish_add_path \"$folder\" # added by aheno"
            mkdir -p "$HOME/.config/fish/conf.d" 2>/dev/null || return 1 ;;
        *) return 1 ;;
    esac
    grep -qsF "$line" "$profile" && return
    # Starts on a line of its own, also if the file does not end with one.
    if [ -n "$(tail -c 1 "$profile" 2>/dev/null)" ]; then line="
$line"; fi
    (echo "$line" >>"$profile") 2>/dev/null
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
