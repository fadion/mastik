# Figma import corpus

Figma files as the REST API sends them, each with Figma's own picture of every top-level
frame. `tests/all/figma_corpus.rs` reads each file as the app does, draws each frame with the
CPU backend on the box Figma drew it on, and grades it against Figma's picture; `grades.txt`
lists every frame that does not pass.

A case folder holds `file.json` (`GET /v1/files/:key?geometry=paths`, its thumbnail link
dropped), `images/<ref>` for each picture a layer fills with, `renders/<n>.png` and
`renders.json`, which names the page, name and box of the frame each picture shows.

| Case | Made by |
| --- | --- |
| `mastik-test-file` | The maintainer, from a prototype of their own; its portraits are published with both people's consent. |

## Adding a case

Make a small file of your own: the repository is public. Set its text in Inter, the only family
the core lays out with, or every frame with text grades as noted. Then, with a personal access
token that can read file content:

    FIGMA_TOKEN=… FIGMA_CAPTURE=<file link> [FIGMA_CAPTURE_NAME=<case>] \
      cargo test -p mastik-app --bin mastik capture_figma -- --ignored --nocapture

A community file must be copied to your drafts first; give the copy's link. A recapture
replaces its case folder whole. Look at every picture under `images/` before committing, since
the capture keeps any picture a layer fills with, hidden or off-frame layers included. Then run
`MASTIK_UPDATE_GOLDENS=1 cargo test -p mastik-export --test all figma_corpus::` and read what
`grades.txt` says.
