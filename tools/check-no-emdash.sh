#!/usr/bin/env bash
# Fails when a tracked text file holds an em-dash (U+2014). Build rule 10: no em-dashes in code,
# comments or docs. Also fails on a control byte other than tab, CR and LF (a shell can turn a written
# backslash and letter into one, such as a BEL for a backslash and `a`). Run from anywhere inside the repo.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
dash=$(printf '\xe2\x80\x94')
bad=0
# -I skips binary files; the list is every tracked file (and new ones not yet ignored).
hits=$(git ls-files -z --cached --others --exclude-standard | xargs -0 grep -I -n -F -- "$dash" || true)
if [ -n "$hits" ]; then
    echo "Em-dashes found (use an en-dash, a comma, or rephrase):"
    echo "$hits"
    bad=1
fi
hits=$(git ls-files -z --cached --others --exclude-standard | xargs -0 grep -I -n -P -- '[\x00-\x08\x0B\x0C\x0E-\x1F\x7F]' || true)
if [ -n "$hits" ]; then
    echo "Control bytes found (other than tab, CR and LF):"
    echo "$hits" | cat -v
    bad=1
fi
if [ "$bad" -ne 0 ]; then
    exit 1
fi
echo "no-emdash: ok"
