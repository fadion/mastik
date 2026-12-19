# Rejected findings

Findings the loop judged and declined, one line each: the finding, then why it does not hold. A
run that reports one of these again does not count it as meaningful. A rejection that is a design
decision belongs in `docs/non-goals.md` or `docs/decisions.md` instead.

- **A script given a short id cannot split it on `:`.** Short ids in a script's source are
  expanded to full ids (`"<actor>:<seq>"`) before it runs; a script that joins an id to another
  value with `:` and splits it again gets the actor alone. The script's own parsing, not the tools.
- **Scripts lack `pcall`, and reading a group's mixed `fills` fails.** Command Mode leaves out
  `pcall` by design (`command-mode.md`), and `sel:shared(name)` is the read that answers nil for
  layers that differ.
- **`place_asset` as a `batch` step, or with an `index`.** It waits on the network, which a
  batch's one undo step cannot hold; a `reparent` with `index` after it places the icon first.
- **Every bad path of a model value in one refusal.** A value is read whole and refused at the
  first place serde stops, with that place's form; a second error behind it may not exist once
  the first is put right.
- **Photo thumbnails not labelled with their asset.** Each thumbnail follows a text naming its
  asset id, and `said` says where thumbnails stop at the answer's 64 KB.
- **A boolean of a stroked path cuts with its stroke.** Booleans combine fill geometry, as every
  design tool's do; `outline_stroke` turns a stroke into a shape a boolean cuts with.
- **A rate-limited photo download retried.** The service's limit is the person's; the refusal
  says the source answered HTTP 429, and another photo is the way on.
- **An instance root following its main's layout item.** An instance root's placement is its
  own (`SetLayoutItem` among it, `components.md`), as its transform is.
- **`fill` as a layout item's width or height.** It has no one meaning: on the main axis it is
  `grow`, across it a stretch (`align_self`), and neither is a size.
- **`id` for the checks' `ids`.** The refusal names the parameters the tool takes; a second name
  for the same list is one more thing every agent reads.
- **A seam where two frames meet in a page drawn below 1×.** Two antialiased edges on one
  fractional pixel each cover it partly, as in any rasteriser; a region export at 2× shows the page
  as it is.
- **A DTCG `lineHeight` written as `"64px"`.** The DTCG format defines a typography token's
  `lineHeight` as a number, the multiplier; the refusal says so.
- **Resetting an instance root resets only that root.** Resetting an instance puts the whole
  instance back as its main has it, as the menu's *Reset all* does; a layer inside it is reset
  by naming that layer.
- **A frame stretched across its flex line by `align_self`.** A frame's `Auto` size is its
  stored size, which a stretch never changes, as CSS stretches only an `auto` cross size; a
  frame fills by `{"Percent": 100}`, which the refusal of a `Fill` width now names.
- **A 1px flex gap drawn crisp at every row.** A gap at a fractional offset covers two pixels
  partly, as in any rasteriser, as the seam rejected above.
- **A tree copy's children matched by name rather than by `copy_of`.** A copy written without
  children takes its main's whole; one giving children names each one's source, since two of a
  main's layers may share a name.
- **`@@` collapsed anywhere in a batch string.** Only a string starting with `@` is a reference,
  and the batch's `steps` says to double that leading `@`; a mid-string `@@` stays as written.
- **A text layer showing an expression such as `{Tasks.opened.Title}`.** The opened row is
  shown by a list whose rows are `opened`, filling a component's text properties
  (`lists.md`); braces in a text are its content, which a person may well write.
- **`_G`, `getfenv` or `pcall` in a script.** The Luau sandbox leaves them out on purpose
  (`command-mode.md`); `describe_tools` answers `Script` with the names a script has, and an
  unknown name's refusal points there.
- **A `vars` global for `run_script` outside play.** A played script reads and sets variables
  through `play.vars`; a run outside play has no play values to read.
- **A "self" target for *Change to* across several layers.** `set_reactions` writes the same
  reactions to every layer it names; layers whose targets differ take a call each.
- **A script's colour write keeping the variable it equals.** A written value replaces its
  binding, as the inspector's does; a matching colour is not a binding.
- **`get_outline` naming an instance's kind as `instance`.** The outline's `kind` is the
  layer's kind, which agents compare against; `get_node` and `list_components` give the role.
- **`combine_as_variants` merging properties defined on each main before it.** A main owns
  its properties until it joins a set; define them on the set after combining.
- **A batch holding reads.** A batch is one undo step of writes; a read between writes is its
  own call, and a write's answer names what it made.
- **A variant property rename naming the property it clashes with.** The clash is the name the
  call gave, which the refusal is about.
- **`print` showing a Luau table's contents.** Luau prints a table as its address; that is
  the language's, not a tool's.
- **An export written to disk, or a whole screen's code past the answer budget.** The tools
  write nothing to disk by design, and an answer past 100 KB is refused naming `ids`, which
  export one part at a time.
- **A gradient stop's colour track played by code export.** The export says it leaves that
  track out where the stop is not drawn as a CSS gradient's colour; a stated limit, not a slip.
- **A view- or scroll-driven clock for a section of a screen.** In view is a main's only by
  design (`motion.md`, *Scroll-driven timelines*): a reveal is a component, each use its own
  subject; a screen's timeline follows time or one scroller.
- **A per-use delay on a view- or scroll-driven timeline.** Under such a drive the clock is
  not read (`motion.md`, *Play*): each use's own way through the view is its time, which
  staggers uses at different heights by itself; the motion read says when a clock does nothing.
- **Making a component that leaves an instance in its place.** A main is made where the layer
  sits, as the editor's *Create component* does; an instance placed after it is the way to keep
  one on the page.
- **Keys on a fill bound to a variable.** A bound field is the variable's, so it is not keyable
  until detached, as in the editor; the refusal says so.
- **A main exported on its own playing its loop, or an animated SVG padded past its frame.**
  A main's timeline plays through its instances on a screen (`motion::scope`), and a frame
  clips what moves inside it as it clips anything else.
- **`d` for a path's field, or `{"Group": {}}` for a group's kind.** The refusal names the field
  and the form with an example; a second spelling is one more thing every agent reads.
- **The nearest installed families in the missing-font note.** `list_fonts` answers what the host
  has; which family stands in is a design choice, not a font distance.
- **Ids on every layer a tree read gives.** It reads the shape `insert_subtree` takes, so an id
  stays only where the tree refers to a layer; the outline read answers every layer's id.
- **Decorative overlaps passed over by review.** An overlap is reported as likely unintended and
  the agent judges which are meant; an opacity threshold would hide real collisions too.
- **A photo search moved to another service on its own when one is rate-limited.** Which
  service's licence and credit a page takes is the agent's choice; the refusal names the others
  switched on.
- **Several assets placed in one call.** Each placement waits on its own download and is refused
  on its own; a call each keeps every answer whole, as the batch rejection above says.
- **A photo's credit placed on the page by the placing tool.** Where a credit shows, if at all,
  is the design's; the answer gives the sentence to place, and *Credits…* lists it.
- **A still of the page at a time, or a motion read composing every instance's clock.** There
  is no play tool by design; the motion read samples each timeline on its own time and lists
  each instance's delay and speed beside it, which is the arithmetic a stagger needs.
- **A reaction with several triggers, or a mode adding one reaction to a layer's list.** A
  reaction is one trigger and its actions by the model (`prototyping-model.md`), and a write
  sets the list as given; the same actions under another trigger are a second reaction, and a
  script reads and writes a layer's `reactions`.
- **A list filter's value reading a table's row (`{Products.opened.Name}`).** A filter's value
  reads variables only (`play.md`, *Expressions*); the refusal says to copy the cell into a
  variable by the act that opens the row.
- **An image property on a layer with a flat fill.** An image property drives the layer's
  image fill (`components.md` §5.3d), so a layer with none has nothing to drive; the refusal
  says so.
- **A photo search falling back to another service by itself.** A search asks one service
  (`mcp.md`, *The assets browser*); a refusal names the other services switched on to try.
- **Clearing a table, or a named group of actions, from a reaction.** *Delete row* names one
  row (`prototyping-model.md`); a document script's `set_table` empties one, and a reaction's
  actions are its own list.
- **A layer squeezed when a list grows beside it in a flex column.** Flex shrink, as CSS does
  it; a fixed size that must hold sets `shrink: 0`.
- **A photo placed straight into a table's cell.** A placed photo's answer names its `image`
  id, which an `edit_table` writes into an image column; a cell carries no credit to keep.
- **`create_node` taking a kind word and a size.** Its refusal writes the kind's form with
  its size; `insert_subtree` and `set` are the short routes.
- **A layer looping on its own inside a screen timeline that plays once.** A timeline is a
  screen's or a main's, with one repeat (`motion.md`, *Owners and timelines*); a loop that
  outlives an entrance is a component's, as a loader is, placed as an instance.
- **`node` for a tool that takes `nodes`.** The refusal names the parameter; a second name
  for it is one more thing every agent reads, as `id` for the checks' `ids` above.
- **An animated SVG from the still SVG export's own call.** The still export draws one frame
  for any reader; its answer names the export setting that plays, which `run_exports` runs, as
  every other saved export runs.
- **The no-timeline refusal naming `make_component`.** It says a layer needs a top-level frame
  or a main, and is the editor's tooltip too; the agent that met it recovered in one call.
- **A main's own timeline playing on the canvas or in an export with no instance.** A main's
  timeline plays through its instances (`motion::scope`), as the export rejection above says;
  the motion read notes a main that moves with none.
- **The HTML export refusing for want of a browser player.** A release ships the player beside
  the executable; a dogfood build has none until `crates/mastik-web/build.sh` has written
  `target/player` (Phase 0 of `SKILL.md`).
