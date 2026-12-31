#!/bin/sh
# Prints the top of a release's notes: a download button for each system,
# then the other files.
#   scripts/release-notes.sh <version> <commit> <file name>…
# The buttons on the README open the latest release, so these are where the
# downloads are. The marks let publish-release.sh replace this part later.
set -eu
VERSION=$1 COMMIT=$2
shift 2
REPO=https://github.com/roflox/RofLoxBox
FILES=$REPO/releases/download/v$VERSION
IMAGES=https://raw.githubusercontent.com/roflox/RofLoxBox/$COMMIT/docs/buttons

WINDOWS="" MACOS="" LINUX="" OTHERS=""
button() { # picture, system, file name
    echo "<a href=\"$FILES/$3\"><img src=\"$IMAGES/$1.svg\" alt=\"Download for $2\" height=\"68\"></a>"
}
for name in "$@"; do
    case $name in
        "RofLoxBox-$VERSION-windows-x64-setup.exe") WINDOWS=$(button windows Windows "$name") ;;
        "RofLoxBox-$VERSION-macos.dmg") MACOS=$(button macos macOS "$name") ;;
        "RofLoxBox-$VERSION-linux-arm64.tar.gz") LINUX=$(button linux Linux "$name") ;;
        "RofLoxBox-$VERSION-"*) OTHERS="$OTHERS${OTHERS:+ · }[$name]($FILES/$name)" ;;
    esac
done

echo "<!-- downloads -->"
for one in "$WINDOWS" "$MACOS" "$LINUX"; do
    if [ -n "$one" ]; then echo "$one"; fi
done
echo
if [ -n "$OTHERS" ]; then printf 'Other files: %s\n\n' "$OTHERS"; fi
echo "<!-- /downloads -->"
