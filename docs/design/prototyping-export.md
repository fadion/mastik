# Prototyping: the HTML export

How a prototype becomes one HTML file a client opens with a double-click: the browser build of
the player, the trim to the chosen flows, the fonts, the packing, and the page playing. The app's export
card is `prototyping-player.md`.
Code: `crates/mastik-web` (the page's player), `mastik-export/src/prototype/mod.rs` (the packer and
the page's script), `mastik export --prototype` (the CLI), `export_prototype` (the MCP tool).

## The browser build

The page runs `mastik-core`, `mastik-play` and `mastik-render` compiled to
`wasm32-unknown-unknown`, drawing
with vello on WebGPU, else with `vello_cpu` into a 2D canvas. Both are the canvas's own
renderer, so the page draws what the editor draws.

- **The page unwinds.** `mastik-core` refuses `panic = "abort"`, because `catch_unwind` round
  `flo_curves` and `i_overlay` is what keeps degenerate geometry from taking the process down,
  and a page is no different. Stable Rust's wasm32 std is built for abort and will not link a
  crate built to unwind, so the player is built on a pinned nightly with `-Zbuild-std` and
  `-C panic=unwind -C target-feature=+exception-handling,+reference-types,+simd128` (wasm
  exception handling and reference types, which current Chrome, Edge, Firefox and Safari run,
  and SIMD128, from Safari 16.4, Chrome 91 and Firefox 89). SIMD128 is for the CPU renderer,
  which a phone gets over the LAN's plain HTTP (no secure context, so no WebGPU): `vello_cpu`'s
  pinned level is the target's baseline, which is SIMD128 once the feature is on, so the pin
  still holds and a native export's pixels never move. A
  `catch_unwind` round a panic returns there as on the desktop; on stable, the same crate
  fails to link against std. wasm-bindgen catches a JavaScript exception in such a module
  through an externref table, which it sets up only when the module's `target_features`
  section names `reference-types`; so the release profile strips debug info alone and
  `build.sh` has wasm-bindgen drop the names, since a fully stripped module loses that
  section and wasm-bindgen refuses it.
- **`crates/mastik-web` is its own workspace**, excluded from the root one, with its own
  `rust-toolchain.toml` (the nightly), `.cargo/config.toml` (target, flags, `build-std`, a
  target dir under `target/web`) and `Cargo.lock`. Cargo reads those only when run in that
  folder, so the nightly never reaches the app's build, and `cargo test --workspace` neither
  builds nor checks it. `build.sh` there builds it, and `build.sh --check` checks that both
  players compile; CI's `player` job runs that on every push, so a change to a crate the page
  calls fails before a tag rather than in the Release workflow.
- **wasm-bindgen is pinned at 0.2.127**, the oldest wgpu 30 takes (with `js-sys`/`web-sys`
  0.3.104 and `wasm-bindgen-futures` 0.4.77, which move with it); `wasm-bindgen-cli` must be
  that exact version. Under `panic=unwind` it wants everything that crosses to JavaScript
  unwind safe. wgpu's WebGPU backend hands it closures that are not, so the player builds a
  vendored wgpu with those four closures asserted safe (`crates/mastik-web/vendor/README.md`).
  `Player` is asserted `RefUnwindSafe` for its exported methods, and `mastik_web::start` awaits
  the GPU setup, asserted safe, before it holds a `Resolved`.
- **Two players: one without scripts, one with.** `build.sh` writes `player/`, and with
  `WASI_SDK` naming an unpacked wasi-sdk it also writes `player-scripts/`, built with the
  crate's `scripts` feature (`mastik-play`'s, so `mastik-vm` and Luau). An export packs the
  scripts player only when the document has a *Run script* (`export::prototype::player_folders`
  tries each folder's `-scripts` sibling first); without it, or for any other file, the plain
  player plays and *Run script* is skipped with a notice. The scripts player costs about
  2.6 MB more gzipped (6.9 against 4.3 MB). Luau's C++ is 0.35 MB of that; the rest is the
  verb layer a script reaches the document through (`Host::verb` → `verbs::call` by name, a
  table of every verb that linking cannot thin).
- **How Luau builds for the page.** wasi-sdk's clang compiles Luau's C++ against its wasip1
  sysroot, and the player links that sysroot's exception-handling libc++, libc++abi and
  libunwind. Each `build.sh` setting answers one wall:
  - `-include stdlib.h`: Luau's parser reaches `strtod` through a header wasi's libc++ does
    not pull in.
  - `CXXSTDLIB=c++` and a `libstdc++.a` link to libc++: `luau0-src` asks for `stdc++`.
  - `-mllvm -wasm-use-legacy-eh=false`: that clang emits the legacy exception encoding, while
    Rust's nightly and wasi's libc++abi emit the new one, and a module may not mix them.
  - `libunwind` and the emulated process clocks: the throw path and Luau's `os.clock`.
  - `--allow-multiple-definition`: Rust's unwinder and wasi's both define the same
    `__cpp_exception` tag.

  A Luau error then comes back to Rust as an `Err`, and a Rust panic still unwinds to its
  `catch_unwind` beside it.
- **The scripts player imports nothing more.** `src/wasi.rs` defines the eight
  `__imported_wasi_snapshot_preview1_*` calls wasi-libc makes, so the linker never imports
  them: no environment, no files, a clock at zero, nothing to exit to. With no clock, a
  script's step budget alone bounds its run there (`mastik-vm`'s run clock reads no time
  passing on `wasm32-unknown-unknown`).
- **`mlua` 0.11.6 is vendored** under `crates/mastik-web/vendor/mlua`, for this workspace
  only, with its Luau heap dump left out on `wasm32-unknown-unknown`, where `libc` declares no
  stdio (`vendor/README.md`). 0.12.2 has the same calls.
- **What the player's code may not use**, because the page has none of it: threads
  (`std::thread::spawn` fails; `available_parallelism` errs, which the CPU effects' banding
  already reads as one), `std::time::Instant`/`SystemTime` (they panic; time comes from
  JavaScript), the file system, and blocking waits (`pollster`, a GPU `poll(wait)`): the page
  is one thread that must return to the browser.
- **WebGPU or not is decided before the canvas is claimed**: `navigator.gpu`, an adapter and a
  device are asked for first, and the canvas gets a WebGPU context only once all three
  answered, since a canvas that has one can never get a 2D one. `?cpu` in the page's address
  forces the CPU renderer.
- vello draws into an `Rgba8Unorm` storage texture, copied onto the canvas with wgpu's
  `TextureBlitter`: a canvas texture cannot be a storage target. The canvas takes a format
  that is not `-srgb`, since vello's output is already sRGB-encoded. The device asks for the
  adapter's own limits, and each frame's draw scale is lowered (`shell::draw_scale`) so neither
  side passes the device's largest texture, and on the CPU renderer neither side passes 32,767
  pixels and the area stays within Mobile Safari's 16.7 M: past either limit the canvas draws
  nothing, and a lower scale costs only sharpness.
- **Only the part of the screen that shows is drawn** (`shell::window`): the room grown by a
  quarter of itself each way (`OVERSCAN`), centred on what shows, held to the screen, one size
  on whole device pixels wherever it sits. The window is kept while what shows stays inside it
  with half the overscan to spare, so a scroll moves it in steps of about an eighth of the room.
  On the CPU a step that only moves the window shifts the canvas's own pixels by as many device
  rows (a `copy` draw of the canvas onto itself) and draws only the strip they uncover
  (`Player::draw_shifted`, through a second `PlayRaster`'s `render_rows`), the same pixels a
  whole draw gives: the strip's effect buffers are limited and budgeted by the whole window, so
  a shadow or blur crossing its edge is not cut there. A scroll costs its distance, so it never stalls a frame long enough for the finger to jump.
  While the scene moves (`Player::scene_moves`: a transition or a timeline) every frame is
  drawn anyway, so the window is what shows with a sixteenth of the room each way
  (`MOVING_OVERSCAN`): a fling moves the stage after the frame read it, and that lag must not
  show bare stage at the leading edge. The hints' flash and a waiting timer change no pixels of
  the canvas, so they keep the resting window. The canvas is placed over the window alone, rounded only where it meets the screen's own corners,
  while the hints canvas spans the whole screen and the pointer is read from its corner. A tall
  *Fill width* or *Actual size* screen so costs the room's pixels a frame, not the screen's,
  which matters most on a phone: a LAN address over HTTP is no secure context, so a phone gets
  no WebGPU and draws on the CPU. A screen that fits the room is drawn whole.
- **A frame that changes nothing is not drawn**: the scene, the pixel size, the window and the
  pictures' generation are compared with the last drawn, the scene without its hints' flash,
  which the hints canvas draws. The CPU renderer keeps its context, resources and pixmap from
  frame to frame (`mastik_render::PlayRaster`) and straightens the pixels in place.
- **Typing.** A canvas raises no on-screen keyboard, so while a text field has play's focus
  (`Player::focused`) the page holds the browser's focus in a hidden `<textarea>`, focused
  inside the tap that focused the field. Characters arrive as its `beforeinput`, and a
  composition (an IME, a phone keyboard that composes) whole at `compositionend`
  (`Player::type_text`); named keys go to `Player::key`, and the textarea stays empty.

### What holds

Measured on Windows with Chrome and Edge (the in-app browser pane, and the two headless over
the DevTools protocol):

- The sample file renders the opening frame through WebGPU and through `?cpu`, over HTTP and
  opened from `file://`; a `file://` page is a secure context, so WebGPU is offered there.
  Both match `mastik export --png` of the same page.
- A panic caught by `catch_unwind` in a module built this way returns its fallback value
  (run under Node).
- A face the CLI found installed (Georgia) is embedded and drawn in the page.
- A file of two frames, a scrolling list, a push, an overlay and *Back* plays in the in-app
  pane through WebGPU and through `?cpu` over HTTP: the wheel scrolls the list, the push draws
  both frames mid-way, the overlay opens and closes, hints show, and no animation frame is
  asked for while play is still.
- A frame filled by a video plays in the in-app pane (Chromium on macOS) through WebGPU and
  through `?cpu` over HTTP, its frames following the file's. A 1920 × 1080 video at 30 fps is
  copied 30 times a second, each `getImageData` about 3 ms, the whole animation frame about
  2 ms on average.
- The wasm is about 12.9 MB, 4.3 MB gzipped; it carries the bundled Inter, which the page
  never has to embed again.

## What goes in

`prototype::prune` trims the document to the flows the export takes:

- **The flows**: `PlayExport::flows` where they still exist, every flow when it names none
  that does (`chosen_flows`): deleting a flow leaves the list as it was, and the export card
  ticks and counts only the flows it names that exist. The file opens on `PlayExport::opens` when it is among them, else the
  first. With no flow at all there is nothing to export.
- **The pages, whole** (`reached_pages`): each flow's page and its start's page, then every
  page a layer on a reached page navigates to, opens or swaps an overlay from, scrolls to or
  switches a state to (each target read through `resolve_target`, so an instance's reaction
  reaches its own layers), and every page holding the main of an instance on a reached page.
  Pages go in whole because everything on a reached page is reachable by the person playing
  it.
- **Everything document-wide stays**: styles, variables, scripts, the vault's vendored mains.
  They are small, and a variable or style is reached through bindings the trim would have to
  re-derive.
- **Tables stay only when something kept names them** (`io::unread_data_sets`: a list, a
  chart, a reaction or an expression holding the table's id). A document holding a script keeps
  every table, since Luau finds tables by name. The file is handed to other people, and a table
  can hold 10,000 rows of someone's data.
- **Nothing of this machine stays**: the kept tables' and charts' links lose their paths, a
  linked picture keeps its entry with an empty path (it draws as missing, as it would in the
  page anyway), the tokens link goes, and the meta keeps the document's name alone
  (`for_sharing`). The page reads no file.
- **A kit's published copy goes**: it holds every main the kit last published, from every page,
  with their pictures, and the page plays the document's own pages, never the copy.
- **Pictures** go with the pages that showed them, unless a kept table's rows name them: a list
  refilled in play draws its rows' pictures. *Downscale to 2×* repoints the tables too, and
  removes the original only once nothing names it. It leaves a moving picture as it is, since a
  re-encode keeps one frame.
- **A video goes with its first frame**: the page's player decodes no H.264, so `Parts::pack`
  keeps each video and adds a PNG of its first frame beside it under
  `mastik_render::video::still_id` (`<id>-still`), named by no layer (`prototype::still_videos`).
  The page draws the still until the browser brings a frame, and for good where it cannot play
  the file (*The player in the page*). A video that will not decode gets no still and draws as
  missing. A phone's mirror packs the same way.
- Each kept page keeps only its chosen flows, and `PlayExport` names the chosen flows and the
  one the file opens on, so the page needs nothing else to start.

The trim runs through `take::take`, the door an import's trim uses (*Delete page* per page,
detaching instances of a main on a page that goes), so the pruned document passes the loader.

## Fonts

Every font file the pruned document's text was laid out in goes in whole, whatever its licence,
as the file the canvas drew from: the runs' faces, read off the resolved layouts, fallbacks
included. A text whose family or weight a variable binds is laid out again in each mode of that
variable's collection, every top-level frame set to it, and those faces go in too, since a *Set
mode* can switch to any of them in play; a family a *Set variable* writes is not followed. A
face registered under another family's name (`text::register_fonts_as`) carries that name, and
the page registers it under it again. The bundled Inter is left out; the player carries it.
Whole files, not subsets, because a viewer types into text fields.

The fonts are those registered with the exporting thread's shaping engine. The CLI registers
the installed faces of the families the document names first (`SystemFonts::register_for`),
as `serve` does.

## The file

- **One gzip stream** holds a container: `MSTKPLAY`, a `u32` version (1), then per entry a
  kind byte (1 the wasm, 2 the document, 3 a font whose name is its alias, 4 a layer's CSS
  named by its id, 5 a file of a layer's export settings named by its id, a newline and its
  path), the name and the data, each behind a little-endian `u32` length. The packer writes it and the page's own
  script reads it; nothing else does.
- The stream is **base64'd once** into a `<script type="application/octet-stream">`, decoded
  in the page, unpacked with `DecompressionStream("gzip")`, and the wasm is instantiated from
  those bytes, never fetched: the file runs from `file://`.
- The player's `wasm-bindgen --target no-modules` loader is inlined as a classic script, any
  `</script` in it written `<\/script`.
- The page leaves its outcome on `<body>`: `data-backend` (`webgpu` or `cpu`) or
  `data-error`, and shows the error in place of the prototype.
- **The size before writing** is `Parts::estimate`: the parts packed at gzip's fastest level,
  base64'd, plus the page; the file is packed at the best level, so the estimate is a little
  over, never under. `Parts::breakdown` splits it into `Breakdown`'s player (with the page round
  it), fonts, images, video, document and inspect (the layers' CSS and the files their export
  settings write, `Parts::css` and `Parts::files`, which the card's meter shows as *Inspect*):
  each part weighed by its own size gzipped at the fast level (a picture or an inspect file by
  its bytes, which gzip does not shrink; the document less its pictures), and the estimate
  shared out by those weights, so the six sum to it. Video is the
  videos' MP4s (`Parts::videos`); a video's still is a PNG, so it counts among the images.
- **What holds the export** (`holds`): on the pages the chosen flows reach, each layer with an
  action naming a layer or table that is gone, or with an expression that does not read
  (`Expr::check`, over every expression an action holds, a row action's cells included),
  once per layer and kind. The app's card and `export_prototype` refuse to write while any is
  listed; the CLI does not ask.

## The player in the page

`mastik_web::start(canvas, document, cpu, frame)` loads the document and starts `mastik-play`'s
`Player` where `shell::opening` says: on `frame` (a mirrored page's frame id) when the document
holds that frame, else on the flow the export opens on (`PlayExport::opens`), else the first
flow, else the first page's first frame. The page plays on what it loaded: there is no original to protect,
and the engine is the in-app player's, so the two behave the same. The shell keeps only the
canvas, the drawing and the page around them.

- **Each animation frame** `Player::frame(ms, room, dpr)` ticks the engine by the time since
  the last frame, places the screen, and draws `scene()` through `mastik_render::play` — on
  either backend, the canvas's backing store sized to the scene at the placement's scale times
  the device pixel ratio. A frame whose scene, dirty nodes and pixel size are unchanged is not
  drawn. The page asks for the next frame only while `is_moving()`, which is also true while a
  moving picture is on show (`ImageStore::next_frame_in`); an input or a resize asks for one, the
  first ticking by 0. Moving pictures read the wall clock from the page's opening
  (`js_sys::Date::now`), since the engine's clock stands still while nothing in the prototype
  moves, and a frame is drawn when the store's `generation` moves.
- **Videos play through the browser** (`src/video.rs`). The store is lent a `Codec` that decodes
  nothing: each feed passes on the frames the page's script brings, paced at 30 fps with a
  nominal 3,600 s loop, since the browser loops the file itself, and its `still` answers none.
  `start` adopts each video's still as its first frame before the first `prepare`, and
  `rebase` (a mirrored edit) adopts the still of each video the store does not hold yet; each
  `frame` prepares again while the document holds a video, so brought frames land. The script
  makes a hidden, muted, looping, inline `<video>` per video (`videos()`, `video_bytes(id)` as
  a Blob URL) at load, and one for a video first asked for later, appended to the page, since
  some browsers decode nothing off it. A video plays only while on show: it starts when the
  store first asks a frame of it and pauses once the store has asked none for 500 ms (the store
  asks at its own pace, not every refresh), and every video pauses when the frame loop stops,
  since it stops only once nothing on show moves and no later frame would find one at rest
  (`restVideos`). A `play()` the browser refuses before the visitor
  has acted is tried again on the next `pointerdown` or `keydown`. After a `rebase`, a video
  whose id left `videos()` has its element removed and its Blob URL revoked.
  Before each `player.frame` the script copies the current frame of each video the store asked a frame of
  (`wanted_videos()`, the ones on show) through a 2D canvas's `getImageData` into
  `video_frame(id, w, h, rgba)`, only when the video has decoded a frame since the last copy
  (`requestVideoFrameCallback`): `currentTime` moves on every display refresh, so read alone it
  copies and redraws at the screen's rate rather than the video's. A browser without the callback
  falls back to `currentTime`. A video thus plays on the browser's clock from when it came on
  show, not exactly the store's.
- **Placing** (`shell::place`): the scaling is `PlayExport::scaling`, else the screen's page's
  own. A page's device always sets the screen's size, turned when turned, and with none
  *Responsive* lays it out at the window's size, so a resize lays it out again; other scalings
  without a device play it as drawn (`PagePlay::play_size` into `set_play_size`, each frame).
  The scaling then fits that screen to the room: *Fit* scales the whole device to the room, up
  or down; *Actual size* is one CSS pixel a unit; *Fill width* fits the width; *Responsive*
  places as *Fit*. A device turns by the page's own turn or the bar's *Turn* button for the run,
  shown while the page shown has a device; it lays out on its side. A
  screen larger than the room grows the stage, which
  scrolls. The device frame, when the export shows it and the page names a device, is a dark
  bezel 14 units wide round the screen, 24 CSS pixels from the window's edges under *Fit*;
  a screen under 600 units on its short side wears a phone's corners (40), else a tablet's (18).
- **On a phone** (a coarse pointer on a screen under 600 CSS pixels on its short side, told to
  the player by `set_on_phone`): the device frame is never drawn, since the phone is the device.
  Under *Responsive* with `PlayExport::on_phone` at *Follow its turn* the page plays with no
  device, so it lays out at the phone's size and again when it turns, and the *Turn* button
  hides; at *Keep the page's* it keeps the page's device and orientation, fitted.
- **Input** goes to the engine in screen space, mapped back by the placement's scale: the
  canvas's pointer down, move, up, leave and cancel (captured during a press), the wheel
  (deltas in lines or pages made pixels; the page scrolls when no frame used it), and the
  window's keys without Ctrl, Alt or Meta. The canvas takes every touch (`touch-action: none`),
  so a finger's drag that nothing in the prototype takes (`Player::drag_left`: no swipe, drag
  reaction, following layer or scrolling frame) scrolls the stage by the finger's travel, and
  one lifted while moving flings it on, decaying, as a page does. A key is named as a key trigger records it (egui's
  `Key::name`: `Left`, `Space`, `Comma`); while an input is focused a printable key is text.
- **Reduced motion**: `start` gives the engine `Input::ReduceMotion` from the browser's
  `prefers-reduced-motion`, and `play_flow` carries it to the flow it starts. `reduce_motion`,
  `set_reduce_motion` and `has_timelines` let the page read and change it.
- **Addresses** play asks to open (`take_requests`) open in a new tab from inside the input
  handler that caused them, while the browser still counts the act the viewer's. Notices go to
  the console; `ScriptsOff` (a plain player meeting a *Run script*) is shown to the viewer
  once.
- **The player bar**, when the export shows it, runs along the foot: the flow's name (a list
  of the file's flows when it holds several, switching plays that flow from its start),
  *Restart*, *Hotspots* when the export shows hotspot hints, *Reduce motion* (`#motion-switch`,
  shown only when the file has timelines, `aria-pressed` while every timeline is held at its
  design, starting from the browser's `prefers-reduced-motion`), *Inspect*, and *Fullscreen* when
  the browser allows it (`document.fullscreenEnabled`), pressed while the page fills the screen.
- **While it opens**, the page shows its title over a loading bar: unpacking fills most of it,
  counted over the compressed stream as it is read, then the player, the fonts and the start.
- **Fallen back to the CPU** unasked (no `?cpu`, not a mirrored page), the page says *Drawn
  without the GPU; motion may be slower* in a corner, fading after 4 s.
- **Hotspot hints** are drawn on a 2D canvas over the screen: `hotspots()` as rectangles in the
  selection blue, held while *Hotspots* is on, else at `Scene::hint_flash`'s strength after a click
  on nothing. The pointer is a hand over a hotspot.
- **Inspect mode**, the bar's *Inspect* switch, stops interactions (the pointer leaves the
  prototype; keys go nowhere but Escape, which drops the pick) and opens a panel beside the
  stage. A click picks the topmost visible layer under it in the frame on top, by box
  (`Player::layer_at`); the picked layer is outlined, the hovered one dashed, and the distances
  between them — or to the picked layer's parent while nothing else is hovered — are drawn as
  the canvas's `Alt` measure quotes them (`mastik_core::measure::between`, its labels and
  colours). The panel shows the layer's name, its annotation (`Node::note`, under an
  *Annotation* head, its line breaks kept; none when it has none), its CSS as *Copy as CSS* writes it with a *Copy*
  button, and the files its export settings write, to download. The page has no exporter, so
  both are made when the file is: `prototype::inspect_css` for every layer (a layer whose CSS
  is over 32 KB is packed empty, and the panel says to copy it from Mastik; a layer the file
  holds no CSS for, having none or made in play like a list's row, says to inspect it in
  Mastik) and
  `prototype::inspect_files`, rendered through `plan`. A *One file per row* setting gives one
  file, the layer as it stands (`PlanOptions::rows_unfilled`): a file or page per row would
  render the whole table into the page, and again on every measure of the export card. Boxes
  are read off the played copy's layout, moved by scroll offsets; a sticky or fixed child is boxed where it would scroll to.
- The page's arithmetic (`shell.rs`: placing, the draw scale, the pointer's and wheel's
  mapping, key names, where play opens, notices' words, and inspect mode's pick and measures)
  builds on the desktop too, and `mastik-export`'s `tests/all/web_shell.rs`
  includes and tests it; `tests/all/prototype.rs` checks the page's script calls only what the
  player exports, with as many arguments as each takes, and reads `frame`'s answer by the slots
  `frame` fills.

## The flow map

The prototype's other file is the flow map (`mastik_export::flow_map`; the export card's *Flow
map*, `mastik export --flow-map`, the MCP's `export_flow_map`): a PDF giving each flow (`flow_map_of` and `plans_of` take the
flows picked, every flow when none is) a page of its frames as they sit on
the canvas, drawn by the PDF export's path, with an arrow from each layer that moves the screen
and a numbered badge for each reaction at its layer's corner (one that would cover an earlier
badge, a layer's second reaction or a layer at its frame's corner, steps right past it), then
pages writing those reactions out in words (`flow_map::describe`, which `get_prototype` answers
too), for review and sign-off. An overlay's words name its settings only where not the default
(centred, no backdrop, closed by a click outside): its place (*at the bottom centre*, or *at x, y
from the layer opening it* for *Manual*), *over a #rrggbbaa backdrop*, *kept open by a click
outside*. A flow with no frame on its
page, its start gone or on another page, gets its words pages alone; it never costs the other
flows their pages. The file fails only when there is no flow or the converter refuses a page,
and the app and the CLI say which.

The map's own words (the title, the frame labels, the words pages) are set in Inter, and a run
of characters Inter lacks names the first face that has them among the faces the document's text
drew in and the faces the export thread's engine holds, which include the script fallbacks the
app loaded (`Faces`): usvg's glyph fallback never leaves a run's family. A character no face has
is drawn as a missing glyph and named in the export's `approximated`, which the app counts as
*drawn differently* and the CLI prints.

## The mirrored page

The page a phone loads under *Play on a phone* (`prototyping-player.md`) is this page in mirror
mode: `Parts::mirror` packs `prune_mirror`'s trim (the flow the app plays, or its frame through
`start`'s frame argument, with no bar or device frame, no device unless *On a phone* keeps the
page's, and no inspect data), and
`Parts::mirror_html` sets `window.MASTIK_MIRROR` (`frame`, `version`) before the boot script, at
gzip's fast level. A file never carries it. In mirror mode the page listens on
`events?id=…&page=<version>`, fetches each newer version from `doc` and plays it where it is
(`Player::rebase`), loads again on `reload`, reports `screen_name` to `status` as it changes,
and on `stop`, a dead token or ten failed reconnects in front dims the stage under *Mastik
stopped sharing*. All three paths are relative to the page.

## Where the CLI finds the player

`mastik export doc.mastik --prototype -o out.html` reads `mastik_web_bg.wasm` and
`mastik_web.js` from `MASTIK_PLAYER_DIR`, else `player/` beside the executable or one folder up
(`target/player`, where `build.sh` writes them), else `../share/mastik/player` or
`../Resources/player` from the executable's folder.

The release ships it on every platform: the Release workflow's `player` job runs `build.sh`
once on the pinned nightly and hands the folder to each leg, which puts it in `player/` beside
the executable (the Windows zip and installer, the Linux archive and AppImage), in
`Contents/Resources/player` in the macOS bundle, and in `/usr/share/mastik/player` in the .deb
and .rpm (`packaging/linux/stage-payload.sh`, from `MASTIK_PLAYER_DIR` or `target/player`).
