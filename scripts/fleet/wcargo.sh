#!/usr/bin/env bash
# Runs cargo for this worktree with the fleet's env, holding a lock across the touch
# and the whole cargo command, so another worktree can't slip its artifacts in between
# (touch-workspace.sh alone lost that race during concurrent builds on 4 Nov).
# Waiting here is normal. Usage: scripts/fleet/wcargo.sh test -p surimono-dom
set -euo pipefail
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-/home/claude/target}"
export CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0
# 16 Nov: /dev/null on the fleet machine turned into a regular file. Cargo's rustc probe reads
# it as stdin, can fail on whatever was last written there, and caches that failure. While it
# isn't a device, keep the probe uncached so a retry works. (Repairing it needs Kay.)
[ -c /dev/null ] || export CARGO_CACHE_RUSTC_INFO=0
# 2 Dec: it broke again (the CLI's `-o /dev/null` renames a file over the node as root, P2-PKG-15),
# and other processes' output lands in the file while cargo's probes read it. Giving the build an
# empty file as its own stdin got a full run through for one agent on 2 Dec; a failed probe is
# still a retry.
stdin=/dev/null
if [ ! -c /dev/null ]; then stdin="$CARGO_TARGET_DIR/.fleet-empty-stdin"; fi
export PATH="$(cd "$(dirname "$0")" && pwd)/strip-bin:$PATH"   # disk: see strip-bin/cc
mkdir -p "$CARGO_TARGET_DIR"
exec 9>"$CARGO_TARGET_DIR/.fleet-build-lock"
flock 9
"$(dirname "$0")/touch-workspace.sh"
if [ "$stdin" != /dev/null ]; then : > "$stdin"; fi
cargo "$@" < "$stdin"
