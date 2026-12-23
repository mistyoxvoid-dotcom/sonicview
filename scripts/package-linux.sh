#!/usr/bin/env bash
# Builds a release tarball for one Linux target (adapted from Magpie's):
#   ./scripts/package-linux.sh x86_64-unknown-linux-gnu
set -euo pipefail
cd "$(dirname "$0")/.."
TARGET="${1:-$(rustc -vV | sed -n 's/host: //p')}"
cargo build --release --locked --target "$TARGET" -p sonicview
NAME="sonicview-$TARGET"
STAGE="dist/$NAME"
rm -rf "$STAGE" && mkdir -p "$STAGE"
cp "target/$TARGET/release/sonicview" "$STAGE/"
cp packaging/linux/sonicview.desktop "$STAGE/"
cp packaging/linux/sonicview.svg packaging/linux/sonicview-16.svg packaging/linux/sonicview-24.svg "$STAGE/"
cp LICENSE README.md THIRD-PARTY-LICENSES.txt "$STAGE/"
tar -C dist -czf "dist/$NAME.tar.gz" "$NAME"
rm -rf "$STAGE"
echo "Built dist/$NAME.tar.gz"
