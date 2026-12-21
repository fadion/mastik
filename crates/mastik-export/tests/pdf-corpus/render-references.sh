#!/bin/sh
# Renders each PDF of this folder with poppler, a reader that shares nothing
# with Mastik, as the picture `tests/all/pdf_corpus.rs` holds the import to:
# `<name>.png`, the first page at one pixel per point. Needs `pdftocairo`
# (poppler-utils); on Windows, run it in WSL from the repository root:
#
#     wsl sh crates/mastik-export/tests/pdf-corpus/render-references.sh
set -eu
cd "$(dirname "$0")"
for pdf in *.pdf; do
    name="${pdf%.pdf}"
    pdftocairo -png -r 72 -singlefile -f 1 -l 1 "$pdf" "$name"
done
echo "rendered $(ls *.pdf | wc -l) references"
