#!/usr/bin/env bash
# Host-only test: an available cc or the pinned .#kernel shell is sufficient.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../../.." && pwd)
scratch=${WEAVEROS_TORCH_TEST_DIR:-/mnt/data/agent-scratch/itel-torch-check}
mkdir -p "$scratch"
"${CC:-cc}" -std=c99 -O1 -g -Wall -Wextra -Werror \
  "$repo/os/phone/tests/torch_test.c" "$repo/os/phone/torch.c" \
  -o "$scratch/torch-test"
"$scratch/torch-test"
