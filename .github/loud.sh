#!/bin/bash
# Runs a command. If it fails, the end of what it wrote becomes an annotation, which can be read
# without signing in.
set -o pipefail
log=$(mktemp)
"$@" 2>&1 | tee "$log" && exit 0
code=$?
text=$(tail -c 16000 "$log" | tr -d '\r' | sed 's/%/%25/g' | awk '{printf "%s%%0A", $0}')
echo "::error title=$(basename "$1")::$text"
exit $code
