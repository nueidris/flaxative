# Changes against `cosmic-text` 0.15.0

The published package (`cosmic-text-0.15.0.crate`, sha256
`173852283a9a57a3cbe365d86e74dc428a09c50421477d5ad6fe9d9509e37737`, the checksum `Cargo.lock`
pinned; upstream [pop-os/cosmic-text](https://github.com/pop-os/cosmic-text)) with the changes
below. Line numbers name the published files. See `../README.md` for how to upgrade.

## Build: manifest, formatting

- `Cargo.toml`: the `[[test]]` and `[[bench]]` targets and the dev-dependencies `criterion`
  (benches) and `tiny-skia` (integration tests) are removed, so `cargo test --lib` builds the
  unit tests alone (`vendored-tests`). The files of those targets (`tests/`, `benches/`,
  `fonts/`, `sample/`, `screenshots/`) stay as published.
- `rustfmt.toml` (new): upstream's formatting, rustfmt's defaults for edition 2021, so
  formatting leaves the published sources alone.
- `.gitattributes` (workspace root): `sample/crlf.txt` and `fonts/Inter-LICENSE` are published
  with CRLF line endings and are kept byte for byte (`-text`).

## a. A line with bidi paragraphs of both directions is shaped, not asserted on (#1363)

`ShapeLine::build` (`src/shape.rs:949-960`) reads the line's bidi paragraphs with
`unicode_bidi::BidiInfo::new(line, None)`, takes the first one's direction as the line's and
asserts that every paragraph has it. `Buffer::set_text` (iced's `text`, `text_input` and
`text_editor`) splits lines on `\r` and `\n` only (`LineIter`), so a line can still hold the
other paragraph separators (bidi class B: U+001C to U+001E, U+0085, U+2029). Between
left-to-right and right-to-left text (`"Ada\u{2029}עדה"`) the second paragraph gets the other
direction and the assertion fails. In iced the panic happens while the global font system lock
is held, so the lock is poisoned and every later text draw of the process panics as well. A
Fluxer server lets nicknames carry these characters, and the client cannot assume any other
string (message content, topics, bios, embeds) is cleaner.

- `src/shape.rs:949`: when the paragraphs' directions differ, the line is analysed again with
  `BidiInfo::new(line, Some(first paragraph's level))`, which gives every paragraph that base
  level (`unicode-bidi` skips rule P2/P3 for a given level). The levels of the characters inside
  each paragraph are still resolved by the bidi algorithm, so right-to-left text keeps its
  order inside a left-to-right line and the other way round; only the base direction of the
  later paragraphs is the first one's, as a `dir` attribute on the whole line would make it.
  Lines whose paragraphs share a direction (the only ones 0.15.0 accepted) are not analysed
  again and are shaped exactly as published. The assertion is kept.
- `src/shape.rs` (end): `mod fluxer_tests` (`#[cfg(test)]`, file `src/fluxer_tests.rs`, new),
  a child of `shape` so it can compare with `ShapeLine::adjust_levels`. Each test but
  `one_direction_lines_are_shaped_as_published` panics at `shape.rs:960` with the published
  sources: the trigger strings with every separator, both orders and empty paragraphs, through
  `ShapeLine::new`, `Buffer::set_text`, `Buffer::set_rich_text` and `Editor`; the visual order
  of each run; and every line of up to four characters over an alphabet of strong, weak,
  neutral, separator and explicit-embedding classes. They shape with the fonts the package
  ships (`fonts/`), so they need no system font.

The client's own tests render the same strings through every path of the UI
(`crates/flaxative-ui/tests/bidi_paragraph_text.rs`).

## b. Families left out of the last-resort glyph fallback (#1484)

`FontFallbackIter::next_item` (`src/font/fallback/mod.rs:445-458` as published) ends with a
last-resort step that tries every face of the database for a glyph the text's font, the script
fallback families and the common fallback families all lack (`other_i`, minus the platform's
`forbidden_fallback`, empty on Unix). iced keeps one global `FontSystem` for every text, and
the client loads member name fonts into it (`iced::font::load`) for the member list only; in
that last step a name font could draw a character of any other text (a message, a mention, a
popout). The client already refuses name fonts whose family any fallback list names or that
are installed; the last step could not be closed from outside, because iced builds the font
system itself (no `Fallback` of the client's can be given).

- `src/font/fallback/mod.rs`: `exclude_from_last_resort_fallback(family)` and
  `last_resort_excluded()`, a process-wide list (a `std::sync::RwLock`, `std` feature only;
  without it the call does nothing), for every font system made before or after the call. The
  last-resort loop skips a face registered under one of those families, as it skips the
  forbidden ones, once the iterator has handed out a font (`FontFallbackIter::found_any`, new):
  a run whose own family is missing and for which no fallback list names a face may still get
  an excluded face as its first font, so `shape.rs`'s `expect("no default font found")` never
  fires because of an exclusion. Asked for by name (a text's own family, a fallback list), an
  excluded family is found as before. `src/font/mod.rs` re-exports both functions.
- `src/fluxer_tests.rs`: `excluded_families_are_left_out_of_the_last_resort_fallback` (fails
  with the published sources: Fira Mono, the shipped font, is the last resort for a Cyrillic
  letter in a Hebrew text until it is excluded).

The client calls it for every family name of a name font's face before handing the font to
iced (`flaxative-ui`'s `cosmetic_fonts::LoadedFonts::loaded`), and
`apps/flaxative/tests/member_cosmetics_acceptance.rs` (`a_name_font_draws_no_glyph_of_another_text`)
draws a message whose character only a loaded name font covers exactly as before the load.

## c. Optional grayscale coverage transfer for newly installed faces (#20)

`FontSystem::set_mask_transfer` associates a lookup table with a fresh fontdb face ID.
`swash_image` applies it to grayscale masks after rasterization, before the software
renderer or cryoglyph caches the result. Color glyphs and unregistered faces are unchanged.
The application removes registrations with the faces and installs new IDs when the theme
changes, since renderer atlas keys include the face ID but no theme or foreground color.
The DM Sans test in `flaxative-ui/src/theme/user_fonts.rs` covers the shared raster path.
