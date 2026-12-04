#!/usr/bin/env bash
# Fails when a tracked text file holds an em-dash (U+2014). Build rule 10: no em-dashes in code,
# comments or docs. Run from anywhere inside the repo.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
dash=$(printf '\xe2\x80\x94')
# -I skips binary files; the list is every tracked file (and new ones not yet ignored).
hits=$(git ls-files -z --cached --others --exclude-standard | xargs -0 grep -I -n -F -- "$dash" || true)
if [ -n "$hits" ]; then
    echo "Em-dashes found (use an en-dash, a comma, or rephrase):"
    echo "$hits"
    exit 1
fi
echo "no-emdash: ok"
