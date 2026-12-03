#!/usr/bin/env bash
set -euo pipefail

cd -- "$(dirname -- "$0")/../.."
mkdir -p logs
run_dir=$(mktemp -d logs/media-stream.XXXXXX)
printf 'Media stream artifacts: %s\n' "$run_dir"
bun scripts/media-stream/check.ts "$run_dir" 2>&1 | tee "$run_dir/check.log"
