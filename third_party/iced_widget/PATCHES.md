# Changes against `iced_widget` 0.14.2

The published package (`iced_widget-0.14.2.crate`, sha256
`b1596afa0d3109c2618e8bc12bae6c11d3064df8f95c42dfce570397dbe957ab`, the checksum `Cargo.lock`
pinned; upstream [iced-rs/iced](https://github.com/iced-rs/iced) at `54abf81d`, path `widget/`)
with the changes below. Line numbers name the published files. See `../README.md` for how to
upgrade.

## Build: formatting, licence

- `rustfmt.toml` (new): the iced repository's formatting (`max_width = 80`, edition 2024),
  which the package does not ship, so formatting leaves the published sources alone.
- `LICENSE` (new): the MIT licence the manifest declares, as the `iced` 0.14.0 package ships it
  (the widget package ships none).
- `Cargo.toml` is as published: it has no test, bench or example targets and no
  dev-dependencies.

## a. The clipboard keys of PC keyboards: Shift+Insert, Ctrl+Insert, Shift+Delete

GTK, Qt and Windows text boxes take Shift+Insert (paste), Ctrl+Insert (copy) and Shift+Delete
(cut) besides Ctrl+V, Ctrl+C and Ctrl+X; on Linux the paste is the CLIPBOARD selection, as with
Ctrl+V. iced 0.14's text input (`src/text_input.rs:913-997`) and the text editor's default
bindings (`Binding::from_key_press`, `src/text_editor.rs:1191-1198`) know the Ctrl (Cmd)
letters only, so Shift+Insert did nothing in every text box of the client (reported by
Charles). The text input has no hook for its keys, and every single-line field of the client
(the forms' `text_input::input` and `synced`, the settings search, the pickers' searches, the
popups' fields drawn as overlays) is an iced text input, so the change is made here, once, in
the code that handles Ctrl+C/X/V, rather than in a wrapper around each field.

- `src/pc_clipboard_keys.rs` (new), `src/lib.rs:14` (`mod pc_clipboard_keys;` after
  `mod mouse_area;`): which chord a key press is. Shift+Insert is paste, Ctrl+Insert copy,
  Shift+Delete cut; with Alt or the logo key, or Ctrl and Shift together, a press is none of
  them.
- `src/text_input.rs:913`: the chord stands for the letter of its Ctrl chord (`v`, `c`, and `x`
  only when text is selected) and goes through the same arm, so Shift+Insert pastes exactly as
  Ctrl+V does (the CLIPBOARD selection, control characters dropped, `on_paste` when set, the
  repeat of a held key), and a secure (password) input copies and cuts nothing, as with Ctrl+C
  and Ctrl+X. Shift+Delete without a selection is not turned into Ctrl+X (which deletes the
  next character too, but copies nothing anyway) and reaches the `Delete` arm as before; in a
  secure input with a selection it deletes the selection without copying it.
- `src/text_editor.rs:1191`: `Binding::from_key_press` returns `Paste` for Shift+Insert, `Copy`
  for Ctrl+Insert and `Sequence([Copy, Delete])` for Shift+Delete: the selection is copied and
  deleted (a cut), and without a selection `Copy` copies nothing and `Delete` deletes the next
  character, as GTK does. An editor with its own `key_binding` that falls back to
  `from_key_press` (the client's composer) gets them too.

Ctrl+C/X/V, a plain Insert (nothing) and a plain Delete are handled as published.

Covered by `crates/flaxative-ui/tests/pc_clipboard_keys.rs` (the widgets driven headless with a
clipboard of the test's own: the settings search, a synced settings field, a plain and a
password input, the multi-line field and the composer) and the `pc_clipboard_keys` test of
`crates/flaxative-ui/tests/composer.rs` (the composer's bindings, on every runner). The package
is not in `VENDORED_CRATES`: its own unit tests do not touch the patch, and building it alone
would compile iced's renderer a second time for nothing.

## b. Native wheel glide shared with virtual chat (#19)

`src/scrollable/wheel.rs` is the common 180 ms, distance-based wheel controller and input
classification (60 logical pixels per line; known whole-pixel detents glide, fine/diagonal pixels
remain direct). `Scrollable::update` steps each axis only during requested frames, propagates at
exhausted edges, and cancels on explicit/drag/touch manipulation. Existing scrollbar geometry,
viewport callbacks, touch and middle-button autoscroll stay native. Flaxative selects the effective smooth-wheel policy (the device preference and reduced motion)
once per app view; its virtual message list uses the same controller but retains
virtual row anchors and history loading. Covered by `ordinary_scroll_glide` and `message_list_glide`.
