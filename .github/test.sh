#!/bin/bash
# Runs the tests. Failures are repeated as annotations, which can be read without signing in.
set -o pipefail
cargo test --release --locked 2>&1 | tee test.log && exit 0
awk '
  /^---- .* stdout ----$/ { if (text) print text; text = "::error title=" $2 "::"; next }
  /^failures:$/ { lists++ }
  text && lists < 2 { gsub(/%/, "%25"); gsub(/\r/, ""); if (length(text) < 30000) text = text $0 "%0A" }
  END { if (text) print text }
' test.log
exit 1
