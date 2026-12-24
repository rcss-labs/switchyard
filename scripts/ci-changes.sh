#!/usr/bin/env bash
#
# Says which jobs of ci.yml have something to test in the last commit, compared with its first parent.
set -euo pipefail

if [[ ${1:-} == --help || $# -ne 1 ]]; then
    echo "Usage: scripts/ci-changes.sh EVENT    EVENT is the GitHub event: pull_request or push"
    echo "Prints rust=, kde=, gnome= and macos= with true or false."
    echo "Exit codes: 0 printed, 1 git failed, 2 usage error"
    [[ ${1:-} == --help ]] && exit 0
    exit 2
fi
event=$1
files="$(git diff --name-only HEAD^1 HEAD)"
echo "$files" >&2

say() { printf 'rust=%s\nkde=%s\ngnome=%s\nmacos=%s\n' "$@"; }
touched() { if grep -qE "^($1)" <<<"$files"; then echo true; else echo false; fi; }

# A new version number changes no result. A dependency's new version also changes its checksum line,
# so that is not taken for one.
if ! grep -qvE '^(docs/.*|(apps/gnome/)?Cargo\.(toml|lock))$' <<<"$files"; then
    lines="$(git diff --unified=0 HEAD^1 HEAD -- Cargo.toml Cargo.lock apps/gnome/Cargo.toml apps/gnome/Cargo.lock)"
    if ! grep -E '^[+-]' <<<"$lines" | grep -vE '^(\+\+\+|---) ' | grep -qvE '^[+-]version = "[^"]*"$'; then
        echo "only the version or documents changed" >&2
        say false false false false
        exit 0
    fi
fi

# main accepts only pull requests that were tested on top of it, so a merge has the same files again.
# It runs a job only to keep a new cache of what is built, which pull requests can take from main alone.
if [[ $event == push ]]; then
    say "$(touched '(crates/.*)?Cargo\.(toml|lock)$')" \
        "$(touched 'apps/kde/Dockerfile\.build$')" \
        "$(touched 'apps/gnome/Dockerfile\.build$')" \
        "$(touched 'apps/macos/scripts/(build-ghostty\.sh$|ghostty/)')"
    exit 0
fi

# A change of the checks themselves is tried with every job.
ci='\.github/workflows/ci\.yml$|scripts/ci-changes\.sh$'
say "$(touched "$ci|crates/|Cargo\.|scripts/test-critical\.sh$")" \
    "$(touched "$ci|apps/kde/|branding/")" \
    "$(touched "$ci|apps/gnome/|branding/|crates/|Cargo\.")" \
    "$(touched "$ci|apps/macos/|branding/|\.github/workflows/terminal\.yml$")"
