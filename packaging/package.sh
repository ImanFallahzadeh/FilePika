#!/bin/sh
# Package a native release built by Cargo. Run from the workspace root.
set -eu
binary=${2:-target/release/filepika}
if [ ! -f "$binary" ]; then
    echo "Missing $binary. Run cargo build --release --locked -p filepika first." >&2
    exit 1
fi

case "${1:-}" in
    macos)
        bundle=target/release/FilePika.app
        contents="$bundle/Contents"
        version=$(sed -n 's/^version = "\([0-9.]*\)".*/\1/p' crates/filepika/Cargo.toml)
        test -n "$version"
        mkdir -p "$contents/MacOS" "$contents/Resources"
        install -m 755 "$binary" "$contents/MacOS/filepika"
        install -m 644 packaging/macos/FilePika.icns "$contents/Resources/FilePika.icns"
        sed "s/@VERSION@/$version/g" packaging/macos/Info.plist > "$contents/Info.plist"
        if [ "$(uname -s)" = Darwin ]; then
            plutil -lint "$contents/Info.plist"
            codesign --force --sign - "$bundle"
            codesign --verify "$bundle"
        fi
        echo "Created $bundle"
        ;;
    linux)
        id=space.filepika.FilePika
        data=${XDG_DATA_HOME:-"$HOME/.local/share"}
        exe="$HOME/.local/bin/filepika"
        mkdir -p "$HOME/.local/bin" "$data/applications"
        install -m 755 "$binary" "$exe"
        for size in 16 24 32 48 64 128 256 512; do
            icons="$data/icons/hicolor/${size}x${size}/apps"
            mkdir -p "$icons"
            install -m 644 "packaging/linux/$size.png" "$icons/$id.png"
        done
        desktop="$data/applications/$id.desktop"
        # Escape the quoted Exec argument, then the desktop entry's string escapes.
        escaped=$(printf '%s' "$exe" | sed 's/["$`\\]/\\&/g; s/\\/\\\\/g; s/%/%%/g')
        sed '/^Exec=/d' "packaging/linux/$id.desktop" > "$desktop"
        printf 'Exec="%s"\n' "$escaped" >> "$desktop"
        touch "$data/icons/hicolor"
        echo "Installed $desktop"
        ;;
    *)
        echo "Usage: sh packaging/package.sh macos|linux [binary]" >&2
        exit 1
        ;;
esac
