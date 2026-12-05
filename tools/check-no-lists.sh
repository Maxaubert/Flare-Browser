#!/usr/bin/env bash
# Fails when an ad-block filter list is in the repo, or in a build output folder given as an argument (build rule 7,
# spec section 9): EasyList, EasyPrivacy and the uBlock lists are GPLv3 or CC BY-SA, so the app fetches them at
# run time and they are never committed nor bundled. The tests use small fixture lists written in the e2e server's
# code, never a list file.
#
#   bash tools/check-no-lists.sh                   # the tracked and new files of the repo
#   bash tools/check-no-lists.sh target/release    # also the folder's list files, and its programs' bytes
set -euo pipefail
# Bytes, not characters: the programs are searched as they are.
export LC_ALL=C
cd "$(git rev-parse --show-toplevel)"
# A list's file name, or a list's own header at the start of a line. Built in pieces so this file does not match
# itself.
e=easy
names='(^|/)('"$e"'list|'"$e"'privacy|ublock|uassets|adblock-resources)[^/]*\.(txt|json)$|(^|/)(filters|privacy|unbreak|quick-fixes|badware|resources)\.txt$'
heads='^(\[Adblock Plus|! Title: ('"${e^}"'List|'"${e^}"'Privacy|uBlock|uBO)|! Homepage: https://('"$e"'list|github\.com/uBlockOrigin))'
bad=0
files=$(git ls-files --cached --others --exclude-standard | grep -v -e '^tools/check-no-lists.sh$' || true)
hits=$(printf '%s\n' "$files" | grep -i -E -- "$names" || true)
if [ -n "$hits" ]; then
    echo "a filter list file is in the repo:"
    echo "$hits"
    bad=1
fi
hits=$(printf '%s\n' "$files" | tr '\n' '\0' | xargs -0 grep -I -l -E -- "$heads" || true)
if [ -n "$hits" ]; then
    echo "a file in the repo holds a filter list's header:"
    echo "$hits"
    bad=1
fi
for dir in "$@"; do
    if [ ! -d "$dir" ]; then
        echo "no folder $dir"
        exit 2
    fi
    # Only the folder's own files and its first level (the exe, its resources), not the compiler's deps.
    found=$(find "$dir" -maxdepth 2 -type f \( -iname '*.txt' -o -iname '*.json' -o -iname '*.dat' \) | grep -i -E -- "$names|(^|/)engine-[^/]*\.dat$" || true)
    if [ -n "$found" ]; then
        echo "a filter list is in the build output $dir:"
        echo "$found"
        bad=1
    fi
    # A list built into a program (`include_str!`) has no file of its own: the programs are searched for a list's
    # header at the start of a line.
    while IFS= read -r -d '' exe; do
        n=$(grep -a -c -E -- "$heads" "$exe" || true)
        if [ "$n" != "0" ]; then
            echo "a filter list's header is built into $exe ($n lines)"
            bad=1
        fi
    done < <(find "$dir" -maxdepth 1 -type f \( -iname '*.exe' -o -iname '*.dll' \) -print0)
done
if [ "$bad" -ne 0 ]; then
    exit 1
fi
echo "no-lists: ok"
