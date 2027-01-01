#!/bin/sh
# Puts the Linux download of a release into `dist`. It only runs on systems that are as new as this one.
set -eu
cd "$(dirname "$0")/.."
# Without the names of the folders it was built in.
export RUSTFLAGS="--remap-path-prefix=$HOME=/build --remap-path-prefix=$PWD=/amboso"
export CARGO_PROFILE_RELEASE_STRIP=true
cargo build --locked --release -j "${JOBS:-$(nproc)}"
folder=$(mktemp -d)
mkdir -p "$folder/amboso/licences" dist
cp target/release/amboso LICENSE assets/app.svg "$folder/amboso"
cp assets/fonts/*-OFL.txt assets/icons/LICENSE-octicons "$folder/amboso/licences"
cp scripts/install-download.sh "$folder/amboso/install.sh"
tar -C "$folder" --owner=0 --group=0 -czf dist/amboso-linux-x86_64.tar.gz amboso
rm -r "$folder"
ls -lh dist/amboso-linux-x86_64.tar.gz
