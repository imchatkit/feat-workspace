#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

cargo build --release --bin feat --bin feat-gui
mkdir -p bin
cp target/release/feat bin/feat
cp target/release/feat-gui bin/feat-gui
echo "Built bin/feat and bin/feat-gui"

