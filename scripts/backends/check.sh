#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
exec cargo nextest run --locked -p libacde --lib -E 'test(native_application_backend)' "$@"
