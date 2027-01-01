#!/bin/sh
# Prints what's new since the last release (crates/app/whats-new/en.toml), for
# the release's notes. Stops when there is nothing written since then, so
# that no release goes out without it.
#   scripts/whats-new.sh <version>                 as committed
#   scripts/whats-new.sh <version> --uncommitted   as in the working copy
#   --nothing-new (with either)                    nothing written is fine
set -eu
cd "$(dirname "$0")/.."
VERSION=$1
shift
FILE=crates/app/whats-new/en.toml
UNCOMMITTED="" NOTHING_NEW=""
for arg in "$@"; do
    case $arg in
        --uncommitted) UNCOMMITTED=1 ;;
        --nothing-new) NOTHING_NEW=1 ;;
        *) echo "Unknown option $arg" >&2; exit 1 ;;
    esac
done
TAGS=$(gh release list --exclude-drafts --exclude-pre-releases --limit 50 --json tagName --jq '.[].tagName')
# The newest release before this version: the <n> of v0.<n>.0.
THIS=$(echo "$VERSION" | cut -d. -f2)
LAST=$(echo "$TAGS" | sed -n 's/^v0\.\([0-9]*\)\.0$/\1/p' | awk -v this="$THIS" '$1 < this' | sort -n | tail -1)
NEW=$(if [ -n "$UNCOMMITTED" ]; then cat "$FILE"; else git show "HEAD:$FILE" 2>/dev/null; fi |
    awk -v last="${LAST:-0}" -v this="$THIS" '
        /^number = / { new = $3 > last && $3 <= this }
        new && /^    "/ { sub(/^    "/, ""); sub(/",?$/, ""); gsub(/\\"/, "\""); print "- " $0 }')
if [ -n "$NEW" ]; then
    printf "### What's new\n\n%s\n\n" "$NEW"
elif [ -z "$NOTHING_NEW" ]; then
    echo "Nothing in $FILE since 0.${LAST:-0}.0: write what's new (at most 5 short lines," >&2
    echo "see .claude/skills/whats-new/SKILL.md), or publish with --nothing-new" >&2
    exit 1
fi
