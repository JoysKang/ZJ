# vendor/

Patched copies of GPUI crates: two that only build on macOS, and GPUI Kit's `gpui-base`. The root `Cargo.toml` points
crates.io at them with `[patch.crates-io]`. They are not workspace members, so this project's
fmt / clippy settings don't apply to them.

| Directory | Upstream | Source |
| --- | --- | --- |
| `gpui-pre-apple/` | `gpui-pre-apple 0.3.8` (GPUI Kit 0.7.1) | Metal renderer and sprite atlas |
| `gpui-pre-macos/` | `gpui-pre-macos 0.3.8` (GPUI Kit 0.7.1) | NSWindow / NSView, frame pacing |
| `gpui-base/` | `gpui-base 0.7.1` (GPUI Kit) | Input / editor engine (steady cursor) |

The first commit, "build(gpui): 原样引入 …", copies the crates.io sources as they are (without
`Cargo.lock` and `.cargo_vcs_info.json`). Every later change is marked with a `ZJ patch` comment;
`git diff <that commit> -- vendor` shows all of them. Why we patch, what it saves and how to
measure it are in [docs/决策/0005-渲染内存.md](../docs/决策/0005-渲染内存.md).

The 0.7.1 upgrade rebases the ZJ changes onto the published crates.io sources. Input
viewport intents coexist with upstream's horizontal alignment and textarea scroll clamps;
the macOS frame callback keeps upstream's signal timing and source while honoring surface
restoration and idle frame suspension. The renderer keeps upstream's shared-storage policy
and its debug-only screenshot configuration alongside ZJ's shared atlas and drawable limit.

## Our diff

`gpui-pre-apple`:

- `src/zj_low_memory.rs` (new): the policy, written without Metal types so it can be tested
  anywhere. The app crate includes it in its tests (`crates/app/src/main.rs`). It covers:
  - the `ZJ_GPU_LOWMEM` env toggle;
  - the drawable count;
  - when the path textures need (re)allocating and when they have been idle long enough to free;
  - what to release when a window is hidden, and when an occluded window's last presented frame
    goes (one one-shot check after `OCCLUSION_CONTENTS_IDLE`, with a token that a visibility
    change invalidates).
- `src/zj_key_latency.rs` (new): bounded, per-renderer timestamps, enabled only by
  `ZJ_LATENCY_LOG=1`. The macOS window records deduplicated native keyDown before IME / GPUI
  dispatch. Both on-screen Metal paths drain them immediately after `commit()` returns,
  before any scheduling wait. Failed / skipped draws keep them pending; another window's
  frame cannot drain them. The queue holds at most 256 keys; overflow logs a dropped sample
  and invalidates the benchmark. Disabled timing reads no clock and allocates no queue storage.
  `event=key_cpu_submit` measures CPU submission, **not** GPU completion or screen scan-out.
  Coalesced keys share a submission timestamp; keys need not change pixels. No forced frames,
  timers, input content, or GPU waits are added. Tests run through the app crate.
- `src/metal_renderer.rs`:
  - `maximumDrawableCount` is 2 instead of 3.
  - The path intermediate texture and its MSAA texture are allocated by the first frame that
    draws a path, at that frame's size, instead of on every resize. They are freed after 10 s
    without paths.
  - `zj_release_surfaces` / `zj_restore_surfaces`: while the window can't be seen, the layer is
    shrunk to 1 × 1, which drops the pooled drawables, and the path textures are freed. When the
    window is minimized or the app is hidden, `zj_replace_layer` builds a fresh 1 × 1 layer that
    the window installs on its view; the old layer and its window-sized contents go with it.
    (Clearing `contents` instead leaves this macOS unable to present later drawables — the
    restored window stays black.) A window that stays merely occluded keeps its last frame for
    30 s; after that the same layer replacement drops it. Nothing is drawn while released.
  - `zj_trim_idle`: a visible window that has not drawn for 3 s resizes its layer away and
    back, which empties the drawable pool (the presented frame stays in the layer's contents),
    and frees the path textures (their own 10 s check only runs when a frame is drawn).
    The macOS window calls it on every display-link tick.
  - One sprite atlas is shared by all window renderers on the same device. It is held weakly,
    so it is freed with the last window.
  - Headless renderers keep upstream behaviour.
  - The shader library is compiled once per process. GPUI Kit always enables
    `runtime_shaders`, so upstream compiles the Metal source again for every window.
- `src/metal_atlas.rs`: polychrome atlas textures start at 512² (1 MiB) instead of 1024²
  (4 MiB). They only ever hold the welcome logo (320 × 300 device pixels) and small file
  icons; anything bigger still gets a texture of its own size. Monochrome (glyphs and SVG
  icons) keeps 1024².
- `src/gpui_apple.rs`: `pub mod zj_low_memory;`.
- `Cargo.toml`: `[lints.rust] warnings = "allow"`. Path dependencies don't get `--cap-lints`, and
  upstream prints about 1200 deprecation warnings.

`gpui-base` (GPUI Kit 0.7.1, the input and editor engine):

- `src/input/editor/mod.rs` and `src/input/base/{layout,element,state,movement,touch}.rs`:
  fixed-height `BeforeLineWidget` slots precede logical source lines. Only visible controls
  are instantiated. A height projection keeps `LineLayout`'s text coordinates unchanged;
  cursor, gutter, blame, selection, mouse and IME geometry use the projected positions.
  Folded slots occupy no space; a source byte and its screen y keep the viewport stable
  through slot changes, edits and folds. Explicit scroll/reveal takes priority. Inputs and
  textareas have no slots or additional timers. ZJ uses this for merge conflict actions.

- `src/input/base/state.rs`: ZJ exposes all UTF-8 selection ranges with direction
  (active first), retains extra cursors, and applies disjoint byte edits plus selections
  as one undo/redo transaction. Invalid byte ranges, IME composition, masked inputs,
  read-only inputs and inline tokens refuse the edit atomically. Application line commands
  group overlapping/adjacent selected lines once; Cmd-D adds the next unselected occurrence.
  No new dependency or timer. Regression tests are in `workbench/edit_commands_ui_tests.rs`
  and `workbench/multi_edit.rs`.

- `src/input/base/state.rs`: `insert_text_at_preserving_selections` adds settings
  fields as one undoable insertion while keeping every cursor, selection direction,
  and line-end affinity. It refuses incomplete IME input and insertion points that
  would replace an inline token. Ordinary typing and replacement keep upstream behavior.

- `src/input/base/element.rs`: current-line backgrounds extend through the editor
  frame's right padding beneath the overlay scrollbar. The existing background quad
  uses the fixed viewport width plus right padding; the gutter covers the left side.

- `src/text/style.rs`, `src/text/node.rs`: opt-in `with_code_block_header(true)`
  pins custom code-block actions to the full-width top edge. The default preserves
  upstream's top-right action slot; callers reserve body padding for the header.
  Markdown parsing, selection and highlighting stay unchanged.

- `src/input/editor/mod.rs`, `src/input/base/kind.rs`, `src/input/base/element.rs`,
  `src/input/mod.rs`: one optional application-owned line-end annotation. It is
  positioned in prepaint using that frame's shaped logical line, after its last
  wrapped segment. Its measured width extends horizontal scrolling even when the
  endpoint is to the right of the viewport; vertically offscreen or folded lines
  are omitted. It does not enter the text, wrapping or selections. ZJ uses it for
  current-line blame; the application supplies the gap, style and width cap.
- `src/input/editor/mod.rs`, `src/input/base/state.rs`, `src/input/base/element.rs`:
  reviewed source positions use a one-shot cursor/viewport intent consumed by the
  first layout, with fresh wrapped-line geometry. Native frame callbacks run before
  drawing and cannot safely read the returned source's previous caret geometry.
  It replaces the ordinary deferred reveal before choosing the visible slice and
  clamps the painted offset to the current frame's scroll range at file boundaries.
  Later cursor movement, text revision, blur or explicit scrolling cancels the intent.
- `src/input/base/blink_cursor.rs`: the cursor is steady. `start` shows it without a timer and
  `pause` (every keystroke) only repaints when it was hidden; `stop` (blur) hides it as before.
  Upstream blinks every 500 ms, and each blink repaints the whole window: an idle focused
  editor then costs about 3% CPU, and the renderer never goes 3 s without a frame, so it keeps
  its spare drawable and path textures (about 190 MB instead of 67 MB, one window). There is
  no switch for it in Kit. The blink loop, its constants and its tests are removed (the
  file's own tests now describe the steady cursor; vendor crates are not workspace members,
  so they do not run in CI). `crates/app`'s `idle_ui_tests` checks that an idle focused
  editor leaves no timer.
- `src/resizable/{mod,panel}.rs`: a panel created with an explicit `.size()` is pinned. When
  the container resizes, pinned panels keep that size and the flexible panels absorb the
  change, instead of every panel scaling proportionally. ZJ's sidebar and terminal keep the
  width / height the user chose; the editor takes the difference. The preference is the value
  the caller passes on the latest render: a restored sidebar too wide for the window clamps
  until there is room again, and a terminal first opened in a short window returns to its
  normal height when the window grows. A drag replaces the preference. Regression:
  `workbench/welcome_ui_tests.rs`, `workbench/terminal_ui_tests.rs` and
  `workbench/restore_ui_tests.rs`.
- `src/input/editor/lsp/definitions.rs`: a ⌘-click with no definition found for that spot
  yet asks the definition provider right away and follows the answer (as F12 does), instead of
  being ignored. Upstream only follows a definition a ⌘-hover has already fetched, so a click
  without moving the pointer under ⌘, or before a slow answer (ZJ's symbol index still being
  built), did nothing. The click still places the cursor; the jump is dropped if the text
  changed or the editor lost the focus meanwhile.
- `Cargo.toml`: the same lint override.

`gpui-pre-macos`:

- `src/window.rs`:
  - `windowDidChangeOcclusionState` calls `zj_release_surfaces` when the window stops being
    visible. It passes `Hidden::Gone` when the window is miniaturized or `NSApp.isHidden`, and
    `Occluded` otherwise. For an occluded window it also arms one `dispatch_after` on the main
    queue for `OCCLUSION_CONTENTS_IDLE` (30 s); if the window is still occluded then, the last
    frame is dropped through the same layer replacement. Every visibility change bumps a
    generation, so a check armed before a visible→hidden flip does nothing, and the handler runs
    only once per occluded period.
  - `step` (the display-link tick) calls `zj_trim_idle` after the frame callback, and once the
    window is idle (its spare drawable given back, no forced present pending) stops the display
    link.
  - `frame_waker` (GPUI calls it when an idle window has something to draw: a notify, an input,
    a next-frame callback) starts the link again. It uses `try_lock`; when the window state is
    held by one of its own callbacks, the wake runs on the main queue next.
  - When the window is visible again, it calls `zj_restore_surfaces` and sets `zj_force_present`.
  - `prompt`: upstream moves the keyboard focus (and therefore Space) onto the last
    non-cancel button so the middle button of "Save / Don't Save / Cancel" is reachable.
    Prompts whose first button is Cancel are irreversible confirmations that must be picked
    deliberately, so they now keep the focus on the default (Cancel); the action stays
    reachable by click or Tab instead of Space. Cancel also carries the Escape equivalent,
    which replaces the Return equivalent it would hold in first position, so Return cannot
    run the action either.
    The next display-link `step` then passes `require_presentation: true`, so GPUI presents the
    last scene again even if nothing changed.
- `Cargo.toml`: the same lint override.

- `src/system_notifications.rs`: native notifications use the default notification sound,
  including while ZJ is frontmost. Submission waits for notification authorization; only the
  latest request for a tag can leave an authorization callback, and dismissal also cancels
  pending authorization requests. No requests are retained once the callbacks complete.

`ZJ_GPU_LOWMEM=0` switches all of this off at startup, for A/B measurements. `ZJ_FRAME_LOG=1` logs
every presented frame and every display-link stop / wake (`event=frame`, `event=display_link`),
plus each surface release / restore and the late occlusion drop (`event=surfaces`,
`event=occlusion`), to find what wakes an idle window.

## Checking on Linux

The crates only compile for macOS, and their build script only compiles the shaders on a Mac
host. To type-check them from Linux:

```sh
rustup target add aarch64-apple-darwin
cargo check --target aarch64-apple-darwin -p gpui-pre-macos   # fails: missing shader outputs
for d in target/aarch64-apple-darwin/debug/build/gpui-pre-apple-*/out; do
  touch "$d/stitched_shaders.metal" "$d/shaders.metallib"     # placeholders, check only
done
cargo check --target aarch64-apple-darwin -p gpui-pre-macos
```

For clippy, run the same check with `RUSTC_WRAPPER=$(rustup which clippy-driver)` and
`CLIPPY_ARGS=-Wclippy::all__CLIPPY_HACKERY__-Wwarnings__CLIPPY_HACKERY__` (the second flag
undoes the lint override above), and compare the warnings with the unpatched commit. The patch adds only `cocoa` deprecation warnings of the kind upstream already has.

## Upgrading GPUI

1. Copy the new crates.io sources over these directories.
2. Re-apply the `ZJ patch` hunks from `git diff`.
3. Update the version in this file and in the `[patch.crates-io]` comment.
4. If upstream has fixed the same problem, delete the directory and its `[patch]` entry.
5. Check that the low-memory behaviour survived, because a lost hunk still builds:
   - `cargo test -p workspace-editor idle_ui` passes (no timer left in an idle window; it
     fails with Kit's original blinking caret);
   - on a Mac, `ZJ_FRAME_LOG=1 target/dist/workspace-editor <folder>` prints
     `event=display_link state=paused` about 3 s after the last frame, and nothing more until
     you touch the window;
   - `python3 tools/measure_budget.py --breakdown` reports 0 frames and 0 wakes while idle,
     and footprints within the budget in CLAUDE.md.
