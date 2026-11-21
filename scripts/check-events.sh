#!/bin/sh
# Every event the UI listens for must be one the Rust backend sends. A
# listener with no sender is dead code that tests can still "pass" by
# playing the event themselves (that's how `meeting-blocked` went unnoticed
# after the backend stopped sending it).
set -eu
cd "$(dirname "$0")/.."
missing=0
for event in $(grep -rhoE 'listen(<[^>]*>)?\("[a-z0-9-]+"' src | sed -E 's/.*\("//; s/"$//' | sort -u); do
  if ! grep -rqF "\"$event\"" src-tauri/src; then
    echo "src/ listens for \"$event\", but nothing in src-tauri/src sends it" >&2
    missing=1
  fi
done
[ "$missing" -eq 0 ] && echo "events: every UI listener has a backend sender"
exit "$missing"
