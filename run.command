#!/bin/sh
cd "$(dirname "$0")" || exit 1
command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
command -v cargo >/dev/null || { echo "Install Rust from https://rustup.rs first, then run this again."; exit 1; }
exec cargo run --release -- "$@"
