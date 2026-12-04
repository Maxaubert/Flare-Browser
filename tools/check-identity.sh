#!/usr/bin/env bash
# Fails when a Flare identity name is left in the tree (build rule 12, spec section 5): Flare
# Browser must never share Flare's mutex, pipe, AUMID, environment variables or data folders.
# docs/ is skipped (the spec and the plan name these strings on purpose), and so is this script.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
# Extended regexes, built in pieces so this file does not match itself in an editor search either.
# A Flare data folder in a path: `\Flare\` or `/Flare/`, or `\Flare` ending a name
# (`\Flare-Browser` and `\FlareBrowser` are ours and pass). `"Flare"` alone is a folder name literal
# (`.join("Flare")`), and `Flare.exe` is Flare's executable.
f=Flare
patterns=(
    "${f}\.Single"
    "${f}\.Handoff"
    "com\.flare\.terminal"
    "FLARE_"
    '\\'"${f}"'(\\|[^-_A-Za-z0-9]|$)'
    '/'"${f}"'(/|\\|"|$)'
    '"'"${f}"'"'
    '(^|[^-_A-Za-z0-9])[Ff]lare\.exe'
)
files=$(git ls-files --cached --others --exclude-standard | grep -v -e '^docs/' -e '^tools/check-identity.sh$' || true)
bad=0
for p in "${patterns[@]}"; do
    hits=$(printf '%s\n' "$files" | tr '\n' '\0' | xargs -0 grep -I -n -E -- "$p" || true)
    if [ -n "$hits" ]; then
        echo "Flare identity name '$p' found:"
        echo "$hits"
        bad=1
    fi
done
if [ "$bad" -ne 0 ]; then
    exit 1
fi
echo "identity: ok"
