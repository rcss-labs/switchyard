#!/usr/bin/env bash
# Build and test in the container, printing only the useful lines.
set -uo pipefail
cd "$(dirname "$0")/.."
./scripts/in-container.sh ./scripts/container-test.sh 2>&1 | grep -E "^/src.*(error|Error)|FAIL|Loc:|Actual|Expected|tests passed|Totals|SEGV|Bus error|Exception|undefined reference|QWARN.*(QML|qml|TypeError|ReferenceError)|\.qml" | head -${LINES_MAX:-40}
