# Bundled icons

The web app draws its icons with `@phosphor-icons/react` 2.1.10 (MIT, `LICENSE-PHOSPHOR.txt`).
Each file here is one icon in one weight, named `<icon>-<weight>.svg`: the path data of that
package's `dist/defs/<Icon>.es.js`, wrapped in an `<svg>` element on Phosphor's 256×256 grid
with `fill="currentColor"`. The weight is the one the web app uses for that icon (`fill` is its
default, set in `fluxer_app/src/app/App.tsx`).

To add an icon: write its SVG the same way and add a variant to `IconName` in
`src/theme/icons.rs`.

`phone-fill-mirrored.svg` is `phone-fill.svg` flipped left to right (a `transform` on its path),
as the original's missed call icon is drawn (`CallMessage.module.css` `.iconMissed`).

`fluxer-mark.svg` is not a Phosphor icon: it is the wave mark of the fork's application icon
(`fluxer_app/src/features/ui/components/icons/FluxerIconMark.tsx`, AGPL-3.0-or-later, as the
rest of the fork), without its disc, its 512×512 path scaled by half onto the 256×256 grid. Draw it on a
`--brand-primary` disc in `--brand-primary-fill`, as the original does.

The channel icons (`text-channel.svg`, `locked-text-channel.svg`, `mature-text-channel.svg`,
the `announcement-channel`, `voice-channel`, `link-channel` and `forum-channel` sets,
`no-connect-channel.svg`, `encrypted-voice-channel.svg`) are not Phosphor icons either: they
are the fork's custom channel icons (`fluxer_app/src/features/ui/components/icons/*ChannelIcon.tsx`,
AGPL-3.0-or-later, as the rest of the fork), the `<svg>` element of each component written out
as a file: JSX attribute names in their SVG spelling, `data-flx` and React props dropped, the
`useId()` mask ids of the locked/mature announcement and locked forum icons fixed to `m`. They
are on the same 256×256 grid in `currentColor`. `images-square-fill.svg` and
`note-pencil-fill.svg` are Phosphor's, as above.
`inbox.svg` is not a Phosphor icon either: it is the fork's own inbox glyph
(`fluxer_app/src/features/ui/components/icons/InboxIcon.tsx`, AGPL-3.0-or-later AND Apache-2.0,
from Google's Material icons), its path unchanged, scaled from its 24×24 grid onto the 256×256 one.
`bluesky.svg` is not a Phosphor icon either: it is the fork's Bluesky butterfly
(`fluxer_app/src/features/ui/components/icons/BlueskyIcon.tsx`, AGPL-3.0-or-later, as the rest of
the fork), its 600×530 path scaled by 256/600 and centred onto the 256×256 grid, in its own
colour (`#1185fe`, not `currentColor`): draw it without an svg colour style.
`poll.svg` is not a Phosphor icon either: it is a horizontal bar chart drawn for this client, in
the place of Phosphor's `ChartBarHorizontal`.
