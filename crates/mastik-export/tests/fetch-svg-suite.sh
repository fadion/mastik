#!/bin/sh
# Fetches resvg's SVG test suite, at the commit `tests/all/svg_suite.rs` pins,
# into `target/svg-suite` (or the folder given), for that test to read:
#
#     sh crates/mastik-export/tests/fetch-svg-suite.sh
#     cargo test -p mastik-export --release --test all svg_suite -- --ignored
#
# Only the cases are checked out (about 20 MB): each an SVG and the PNG resvg
# draws of it. The suite is resvg's (MIT or Apache-2.0) and is not committed here.
set -eu

COMMIT=3a0fdba53ccf2d346b54cc53ba7adf0ee60d0707 # resvg v0.47.0
DEST="${1:-target/svg-suite}"

# The file, not the folder: with an empty `.git`, `git -C "$DEST"` would act on
# the repository around it, which is this one. The clone refuses such a folder.
if [ ! -f "$DEST/.git/HEAD" ]; then
    git clone --quiet --filter=blob:none --no-checkout \
        https://github.com/linebender/resvg "$DEST"
elif ! git -C "$DEST" cat-file -e "$COMMIT^{commit}" 2>/dev/null; then
    git -C "$DEST" fetch --quiet origin
fi
git -C "$DEST" sparse-checkout set crates/resvg/tests/tests
git -C "$DEST" checkout --quiet "$COMMIT"
echo "resvg's suite at $COMMIT is in $DEST/crates/resvg/tests/tests"
