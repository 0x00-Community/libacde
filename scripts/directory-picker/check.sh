#!/usr/bin/env bash
set -euo pipefail

cd -- "$(dirname -- "$0")/../.."
mkdir -p logs
run_dir=$(mktemp -d logs/directory-picker.XXXXXX)
printf 'Directory picker artifacts: %s\n' "$run_dir"
bun scripts/directory-picker/check.ts "$run_dir" 2>&1 | tee "$run_dir/smoke.log"
