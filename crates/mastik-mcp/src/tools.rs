//! The MCP tool names by phase (§8.4), held to the design by a test that
//! parses `docs/design/mcp.md`, and to the verb registry by two more.

/// Phase 1 — read/export, ship first (§8.4), in the order §8.4 gives it so a
/// reordering shows as a diff.
pub const PHASE_1: [&str; 35] = [
    "use_document",
    "get_document",
    "get_node",
    "get_tree",
    "list_children",
    "get_outline",
    "find_nodes",
    "find_like",
    "hit_test",
    "get_bounds",
    "get_selection",
    "get_view",
    "export_svg",
    "export_png",
    "run_exports",
    "export_code",
    "export_prototype",
    "export_flow_map",
    "get_prototype",
    "get_motion",
    "list_components",
    "list_variables",
    "list_styles",
    "list_tables",
    "get_table",
    "list_scripts",
    "export_tokens",
    "list_fonts",
    "check_contrast",
    "review_colours",
    "design_context",
    "check_layout",
    "review",
    "health",
    "describe_tools",
];

/// Phase 2 — write, 1:1 with operations/composites (§8.4).
///
/// `create_node`, `insert_subtree`, `duplicate` and `add_image` return the new
/// ids: the handler minted them, so it knows them.
pub const PHASE_2: [&str; 96] = [
    "create_node",
    "create_text",
    "insert_subtree",
    "import_svg",
    "delete_node",
    "reparent",
    "reorder",
    "arrange",
    "group",
    "frame",
    "ungroup",
    "convert_container",
    "boolean",
    "flatten",
    "outline_shape",
    "outline_stroke",
    "outline_text",
    "divide",
    "blend_shapes",
    "apply_brush",
    "warp",
    "duplicate",
    "join_paths",
    "repeat",
    "align",
    "distribute",
    "tidy_up",
    "slice",
    "set_transform",
    "set_pivot",
    "set_geometry",
    "set_point",
    "set_size",
    "fit_to_content",
    "pixel_fit",
    "set_name",
    "set_visible",
    "set_locked",
    "set_opacity",
    "set_blend",
    "set_clip",
    "set_mask",
    "set_element",
    "set_link",
    "set_text",
    "replace_text",
    "replace_font",
    "set_text_style",
    "set_text_spans",
    "set_paragraph_style",
    "set_block_style",
    "style_text",
    "style_paragraphs",
    "set_fills",
    "set_strokes",
    "set_effects",
    "merge_colours",
    "add_image",
    "replace_image",
    "trace_image",
    "fix_contrast",
    "clean_up",
    "fill_content",
    "set_display",
    "set_layout_item",
    "set_insets",
    "set_layout_grids",
    "insert_chart",
    "set_chart",
    "set_chart_data",
    "flatten_chart",
    "set_exports",
    "set_reactions",
    "copy_reactions",
    "set_play",
    "set_timeline",
    "set_track",
    "set_instance_motion",
    "add_page",
    "duplicate_page",
    "delete_page",
    "move_page",
    "set_page_draft",
    "set_canvas_colour",
    "set_flows",
    "set_page_play",
    "set_play_export",
    "set_guides",
    "undo",
    "redo",
    "set_selection",
    "batch",
    "group_steps",
    "set",
    "run_script",
    "call",
];

/// Phase 3 — components, variables and styles, through the verbs rather than
/// the raw ops (§8.4).
///
/// Verbs, because the ops alone are refused or wrong: a `Set*Vars` op writes the
/// binding and not the literal beside it, and removing a variable, mode or style
/// still in use is refused at the commit. `create_instance`, `add_variable`,
/// `add_mode`, `add_collection`, `duplicate_collection` and `add_style` return
/// the new ids.
pub const PHASE_3: [&str; 62] = [
    "make_component",
    "duplicate_as_component",
    "create_instance",
    "detach_instance",
    "swap_instance",
    "combine_as_variants",
    "add_variant",
    "set_variant_value",
    "add_variant_property",
    "rename_variant_property",
    "delete_variant_property",
    "add_variant_value",
    "rename_variant_value",
    "move_variant_value",
    "delete_variant_value",
    "tie_state",
    "switch_variant",
    "define_property",
    "edit_property",
    "delete_property",
    "show_nested_properties",
    "set_description",
    "set_doc_link",
    "set_instance_property",
    "reset_overrides",
    "push_to_main",
    "add_variable",
    "generate_scale",
    "remove_variable",
    "rename_variable",
    "set_variable_value",
    "add_mode",
    "remove_mode",
    "rename_mode",
    "set_frame_mode",
    "move_mode",
    "add_collection",
    "rename_collection",
    "duplicate_collection",
    "delete_collection",
    "set_by_width",
    "set_breakpoint",
    "set_width_query",
    "set_scope",
    "bind_variable",
    "add_style",
    "remove_style",
    "rename_style",
    "set_style_value",
    "apply_style",
    "add_script",
    "set_script",
    "remove_script",
    "add_table",
    "edit_table",
    "set_table",
    "rename_table",
    "delete_table",
    "unlink_table",
    "make_list",
    "set_list",
    "detach_list",
];

/// Phase 4 — kits and the library, the app's own actions (§8.4).
///
/// `make_kit`, `publish_kit` and `stop_sharing_kit` write the kit mark, which is
/// document metadata rather than an operation, so `undo` reverts none of them.
/// `insert_from_kit` returns the new instance's id and `create_document` the new
/// file's path. `save_version` pins a file, outside history too; `import_tokens`
/// is one undo step. `search_assets` and `place_asset` are the assets browser's,
/// answered only by the window.
pub const PHASE_4: [&str; 18] = [
    "list_documents",
    "create_document",
    "list_kits",
    "get_kit",
    "insert_from_kit",
    "list_kit_updates",
    "accept_kit_updates",
    "make_local",
    "map_kit_modes",
    "make_kit",
    "publish_kit",
    "stop_sharing_kit",
    "import_tokens",
    "list_versions",
    "compare_version",
    "save_version",
    "search_assets",
    "place_asset",
];

/// The assistant's own tools, outside the phases: listed only to a chat the
/// window granted a level that includes them. `propose_edit` checks a list of
/// verb calls and records it for the person to apply; the document never moves.
pub const ASSISTANT: [&str; 1] = ["propose_edit"];

/// The tools `tools/list` names by default (§8.4, *Core*): what nearly every
/// task uses. Every other tool still answers by name, through `call`, or listed
/// with `mastik mcp-proxy --tools all`; a short list is read on every turn.
pub const CORE: [&str; 42] = [
    "use_document",
    "list_documents",
    "get_selection",
    "get_view",
    "find_nodes",
    "get_outline",
    "get_node",
    "get_tree",
    "design_context",
    "check_layout",
    "review",
    "export_png",
    "list_components",
    "list_variables",
    "list_styles",
    "list_tables",
    "get_table",
    "list_fonts",
    "search_assets",
    "place_asset",
    "describe_tools",
    "insert_subtree",
    "create_text",
    "create_node",
    "set",
    "delete_node",
    "duplicate",
    "reparent",
    "group",
    "ungroup",
    "create_instance",
    "set_instance_property",
    "make_component",
    "apply_style",
    "bind_variable",
    "edit_table",
    "batch",
    "group_steps",
    "run_script",
    "call",
    "undo",
    "set_selection",
];

#[cfg(test)]
mod tests {
    use super::{CORE, PHASE_1, PHASE_2, PHASE_3, PHASE_4};

    /// `docs/design/mcp.md` (§8), embedded at compile time. `include_str!` rather
    /// than a runtime read, so cargo knows the test depends on the document and
    /// editing §8.4 rebuilds and re-runs it.
    const ARCHITECTURE: &str = include_str!("../../../docs/design/mcp.md");

    /// The tool names §8.4 lists under a paragraph starting with `prefix`.
    ///
    /// Parsed from the backticks, with any signature dropped at the `(`: §8.4
    /// writes `group(ids)` where this crate writes bare names. The paragraph ends
    /// at the first blank line, which keeps the *Selection* and *Notes* paragraphs
    /// below it, which also contain backticked names, out of the answer.
    fn listed(prefix: &str) -> Vec<String> {
        let section = ARCHITECTURE
            .split_once("\n### 8.4 Tools\n")
            .expect("§8.4 is in the document")
            .1;
        let para = section
            .split_once(prefix)
            .unwrap_or_else(|| panic!("§8.4 has a paragraph starting {prefix:?}"))
            .1
            .split_once("\n\n")
            .expect("the paragraph ends")
            .0;
        para.split('`')
            .skip(1)
            .step_by(2)
            .map(|name| name.split('(').next().unwrap_or(name).trim().to_string())
            .filter(|name| !name.is_empty())
            .collect()
    }

    /// The crate's tool list is §8.4's tool list, compared in order (§8.4 gives the
    /// order it wants shipped; a set comparison would hide a reordering). The
    /// parsed list is asserted non-empty first: a renamed heading or reflowed
    /// paragraph yields an empty list, and empty against empty is a green test
    /// about nothing.
    ///
    /// flip: renaming one entry (`set_name` → `set_name_TYPO`) → fails at the
    /// `assert_eq!`; rewording the heading (`ship first` → `shipped first`) →
    /// fails at `listed`'s panic, loudly rather than quietly.
    #[test]
    fn the_tool_list_here_is_the_one_the_design_specifies() {
        for (prefix, ours) in [
            ("Phase 1 — read/export (ship first):", &PHASE_1[..]),
            (
                "Phase 2 — write (1:1 with operations/composites):",
                &PHASE_2[..],
            ),
            (
                "Phase 3 — components, variables and styles (through the verbs, never the raw ops):",
                &PHASE_3[..],
            ),
            (
                "Phase 4 — kits and the library (the app's own actions, some outside undo):",
                &PHASE_4[..],
            ),
            ("Core — listed by default:", &CORE[..]),
        ] {
            let theirs = listed(prefix);
            assert!(
                !theirs.is_empty(),
                "§8.4's {prefix:?} paragraph parsed to nothing — the heading or \
                 the layout moved, and this gate is about to go quiet rather than \
                 red"
            );
            assert_eq!(
                theirs,
                ours.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                "this crate's list and §8.4's have drifted under {prefix:?}"
            );
        }
    }

    /// Each signature §8.4 writes for a verb of Phases 2 and 3 names the verb's
    /// parameters, as a set, each optional one marked `?`; one ending in `…`
    /// names only some of them.
    ///
    /// flip: dropping `x?` from §8.4's `repeat` → fails at `repeat`.
    #[test]
    fn each_written_signature_names_its_verbs_parameters() {
        use mastik_core::verbs;
        let section = ARCHITECTURE
            .split_once("\n### 8.4 Tools\n")
            .expect("§8.4 is in the document")
            .1;
        let mut compared = 0;
        let mut drift = Vec::new();
        for prefix in [
            "Phase 2 — write (1:1 with operations/composites):",
            "Phase 3 — components, variables and styles (through the verbs, never the raw ops):",
        ] {
            let para = section
                .split_once(prefix)
                .expect("the paragraph")
                .1
                .split_once("\n\n")
                .expect("the paragraph ends")
                .0;
            for sig in para.split('`').skip(1).step_by(2) {
                let Some((name, rest)) = sig.split_once('(') else {
                    continue;
                };
                let Some(verb) = verbs::find(name.trim()) else {
                    continue;
                };
                // `a | b` is one of either; a trailing `…` leaves the rest out.
                let list = rest.split(')').next().unwrap_or_default();
                let mut written: Vec<String> = list
                    .split([',', '|'])
                    .map(|p| p.trim().to_owned())
                    .filter(|p| !p.is_empty())
                    .collect();
                let partial = written.last().is_some_and(|p| p == "…");
                written.retain(|p| p != "…");
                let mut theirs: Vec<String> = verb
                    .params
                    .iter()
                    .map(|p| match p.required {
                        true => p.name.to_owned(),
                        false => format!("{}?", p.name),
                    })
                    .collect();
                written.sort();
                theirs.sort();
                compared += 1;
                let fits = match partial {
                    true => written.iter().all(|p| theirs.contains(p)),
                    false => written == theirs,
                };
                if !fits {
                    drift.push(format!("`{name}`: §8.4 {written:?}, the verb {theirs:?}"));
                }
            }
        }
        assert!(compared > 20, "§8.4's signatures parsed to {compared}");
        assert!(
            drift.is_empty(),
            "signatures drifted:\n{}",
            drift.join("\n")
        );
    }

    /// Phase 2 tools no verb answers: the session's, and `batch` and
    /// `run_script`, which run verbs.
    const SESSION: [&str; 8] = [
        "undo",
        "redo",
        "set_selection",
        "batch",
        "group_steps",
        "set",
        "run_script",
        "call",
    ];

    /// Every Phase 2 tool is a verb of `mastik_core::verbs` under the same name or a
    /// host's tool, never both.
    ///
    /// flip: renaming the registry's `set_fills` → fails at "neither a verb".
    #[test]
    fn every_write_tool_is_a_registry_verb() {
        use mastik_core::verbs;
        for tool in PHASE_2 {
            let verb = verbs::find(tool).is_some();
            let session = SESSION.contains(&tool);
            assert!(
                verb || session,
                "`{tool}` is neither a verb nor a session tool"
            );
            assert!(!(verb && session), "`{tool}` is a verb and a session tool");
        }
        for name in SESSION {
            assert!(PHASE_2.contains(&name), "`{name}` is no Phase 2 tool");
        }
    }

    /// Every core tool is a tool of some phase, listed once.
    ///
    /// flip: a typo in one `CORE` name → fails at "no phase's".
    #[test]
    fn every_core_tool_is_a_phase_tool() {
        let all: Vec<&str> = PHASE_1
            .iter()
            .chain(&PHASE_2)
            .chain(&PHASE_3)
            .chain(&PHASE_4)
            .copied()
            .collect();
        for (i, name) in CORE.iter().enumerate() {
            assert!(all.contains(name), "`{name}` is no phase's tool");
            assert!(!CORE[..i].contains(name), "`{name}` is listed twice");
        }
    }

    /// Every Phase 3 tool is a verb of `mastik_core::verbs` under the same name.
    ///
    /// flip: renaming the registry's `make_component` → fails at "is no verb".
    #[test]
    fn every_phase_3_tool_is_a_registry_verb() {
        for tool in PHASE_3 {
            assert!(
                mastik_core::verbs::find(tool).is_some(),
                "`{tool}` is no verb"
            );
        }
    }
}
