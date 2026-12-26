#!/bin/sh
# Builds and starts Win31 Native with the repository's partitions. Arguments are passed on.
cd "$(dirname "$0")/.." && exec cargo run --release -- "$@"
