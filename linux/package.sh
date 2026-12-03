#!/bin/sh
# Packs a built Linux binary into the release download:
#   linux/package.sh <temino binary> <arm64|x86_64>
#     -> dist/temino-<version>-linux-<cpu>.tar.gz
# The tarball holds one folder with temino, install.sh, temino.desktop,
# icon.png, README.md and LICENSE. The updater picks it by the end of its
# name (src/update.rs), so keep the name. Runs on Linux or macOS.
set -e
[ $# -eq 2 ] || { echo "usage: $0 <temino binary> <arm64|x86_64>" >&2; exit 2; }
bin=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
[ -f "$bin" ] || { echo "$0: no binary at $1" >&2; exit 1; }
case $2 in
arm64 | aarch64) cpu=arm64 ;;
x86_64 | amd64) cpu=x86_64 ;;
*) echo "$0: unknown CPU $2 (arm64 or x86_64)" >&2; exit 2 ;;
esac
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
name=temino-$version-linux-$cpu
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/$name" dist
cp "$bin" "$stage/$name/temino"
cp linux/install.sh linux/temino.desktop README.md LICENSE "$stage/$name/"
cp docs/icon.png "$stage/$name/icon.png"
chmod 755 "$stage/$name/temino" "$stage/$name/install.sh"
# COPYFILE_DISABLE keeps macOS tar from adding ._ files.
COPYFILE_DISABLE=1 tar -czf "dist/$name.tar.gz" -C "$stage" "$name"
echo "built dist/$name.tar.gz"
