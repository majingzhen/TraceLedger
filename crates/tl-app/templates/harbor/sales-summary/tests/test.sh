#!/bin/bash
set -eu
cd /tests
score=$(python verify.py)
case "$score" in
    0|1) printf '%s\n' "$score" > /logs/verifier/reward.txt ;;
    *) exit 1 ;;
esac
