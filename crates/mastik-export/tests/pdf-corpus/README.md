# PDF import corpus

PDFs written by other producers, each with the picture poppler draws of its first page
(`<name>.png`, one pixel per point). `tests/all/pdf_corpus.rs` imports each as the app does,
draws it with the CPU backend and grades it against that picture; `grades.txt` lists every file
that does not pass.

| Files | Producer |
| --- | --- |
| `chrome-*.pdf` | Chrome's print to PDF (Skia), from the pages in `sources/` |
| `cairo-*.pdf` | The Chrome files rewritten by `pdftocairo -pdf` (cairo) |
| `qpdf-*.pdf` | Chrome files restructured by `qpdf`: object streams, uncompressed, linearized |

## Adding a file

1. Put the PDF here. Keep it small and make it yourself: the repository is public.
2. Render its reference with poppler, on Linux or in WSL, from the repository root:

       sh crates/mastik-export/tests/pdf-corpus/render-references.sh

3. Run `MASTIK_UPDATE_GOLDENS=1 cargo test -p mastik-export --test all pdf_corpus::`, then
   read what `grades.txt` says about the new file.

To print a page in `sources/` again (Windows paths shown):

    chrome --headless --no-pdf-header-footer --allow-file-access-from-files \
      --print-to-pdf=chrome-<name>.pdf file:///<repo>/crates/mastik-export/tests/pdf-corpus/sources/<name>.html
