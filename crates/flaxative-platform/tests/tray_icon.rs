//! Desktop shell 20: the tray's icons (`D/TrayIconImage.ts`), its fake, and the menu id table
//! both back ends use. No display, tray host or bus is needed.

use std::sync::{Arc, Mutex};

use flaxative_core::shell::{
    ActivationToken, TrayAction, TrayAppearance, TrayAvailability, TrayItem, TrayModel,
};
use flaxative_platform::tray::icon::{self, Appearance, DOT_RGB, SIZES};
use flaxative_platform::tray::{
    FakeTray, FlatKind, ROOT_ID, Tray, TrayError, TrayEvent, TraySink, UnsupportedTray,
    action_for_id, action_id, flatten,
};
use fluxer_proto::UserStatus;
use image::RgbaImage;

/// The dot's radius and the gap around it, as fractions of the size (`D/TrayIconImage.ts:14-15`).
const DOT_RADIUS: f32 = 0.22;
const DOT_GAP: f32 = 0.0625;

fn alpha(image: &RgbaImage, x: u32, y: u32) -> u8 {
    image.get_pixel(x, y).0[3]
}

fn rgb(image: &RgbaImage, x: u32, y: u32) -> [u8; 3] {
    let [r, g, b, _] = image.get_pixel(x, y).0;
    [r, g, b]
}

/// The pixel at `distance` from the dot's centre, on the diagonal towards the icon's centre.
fn towards_centre(size: u32, distance: f32) -> (u32, u32) {
    let size_f = size as f32;
    let radius = size_f * DOT_RADIUS;
    let (cx, cy) = (size_f - radius, radius);
    let step = distance / std::f32::consts::SQRT_2;
    ((cx - step).floor() as u32, (cy + step).floor() as u32)
}

#[test]
fn mono_is_single_colour_with_alpha() {
    for (appearance, colour) in [
        (Appearance::White, [0xff, 0xff, 0xff]),
        (Appearance::Black, [0x1c, 0x1c, 0x1c]),
    ] {
        for size in SIZES {
            let image = icon::render(appearance, false, size);
            let mut opaque = 0;
            let mut clear = 0;
            for (x, y, pixel) in image.enumerate_pixels() {
                let [r, g, b, a] = pixel.0;
                if a > 0 {
                    assert_eq!([r, g, b], colour, "{appearance:?} {size} at ({x}, {y})");
                }
                match a {
                    255 => opaque += 1,
                    0 => clear += 1,
                    _ => {}
                }
            }
            assert!(opaque > 0, "{appearance:?} {size}: nothing opaque");
            assert!(clear > 0, "{appearance:?} {size}: nothing clear");
        }
    }
}

/// The glyph's share of the pixmap (pixels at least half opaque), and how many see-through
/// areas lie inside it, not reached from the edge (the roll's core, the waves).
fn glyph_metrics(image: &RgbaImage) -> (f32, usize) {
    let (width, height) = image.dimensions();
    let clear = |x: u32, y: u32| image.get_pixel(x, y).0[3] < 128;
    let opaque = image.pixels().filter(|pixel| pixel.0[3] >= 128).count();
    let mut seen = vec![false; (width * height) as usize];
    let fill = |start: (u32, u32), seen: &mut Vec<bool>| {
        let mut stack = vec![start];
        while let Some((x, y)) = stack.pop() {
            let index = (y * width + x) as usize;
            if seen[index] || !clear(x, y) {
                continue;
            }
            seen[index] = true;
            if x > 0 {
                stack.push((x - 1, y));
            }
            if y > 0 {
                stack.push((x, y - 1));
            }
            if x + 1 < width {
                stack.push((x + 1, y));
            }
            if y + 1 < height {
                stack.push((x, y + 1));
            }
        }
    };
    for x in 0..width {
        fill((x, 0), &mut seen);
        fill((x, height - 1), &mut seen);
    }
    for y in 0..height {
        fill((0, y), &mut seen);
        fill((width - 1, y), &mut seen);
    }
    let mut holes = 0;
    for y in 0..height {
        for x in 0..width {
            if clear(x, y) && !seen[(y * width + x) as usize] {
                holes += 1;
                fill((x, y), &mut seen);
            }
        }
    }
    (opaque as f32 / (width * height) as f32, holes)
}

/// #1538: the monochrome icon is the roll's own shape in one colour (not the logo's disc with
/// the roll cut out of it), filling the pixmap, with the end of the roll apart from its body
/// at 16 px and the waves on the sheet from 22 px up.
#[test]
fn mono_glyph_is_the_roll_filling_the_pixmap_and_legible() {
    for appearance in [Appearance::White, Appearance::Black] {
        // The sizes of the pixmaps, and those a Linux panel's pixmaps draw it at (inside
        // their margin).
        for size in SIZES.into_iter().chain([14, 18, 20, 26]) {
            let image = icon::render(appearance, false, size);
            // Edge to edge along its longer side, centred along the other.
            let drawn: Vec<(u32, u32)> = image
                .enumerate_pixels()
                .filter(|(_, _, pixel)| pixel.0[3] > 0)
                .map(|(x, y, _)| (x, y))
                .collect();
            let (min_x, max_x) = (
                drawn.iter().map(|p| p.0).min().unwrap_or(0),
                drawn.iter().map(|p| p.0).max().unwrap_or(0),
            );
            let (min_y, max_y) = (
                drawn.iter().map(|p| p.1).min().unwrap_or(0),
                drawn.iter().map(|p| p.1).max().unwrap_or(0),
            );
            assert!(
                (min_y == 0 && max_y == size - 1) || (min_x == 0 && max_x == size - 1),
                "{appearance:?} {size}: drawn in ({min_x}, {min_y})-({max_x}, {max_y})"
            );
            assert!(
                min_x.abs_diff(size - 1 - max_x) <= 1 && min_y.abs_diff(size - 1 - max_y) <= 1,
                "{appearance:?} {size}: not centred, ({min_x}, {min_y})-({max_x}, {max_y})"
            );
            let (share, holes) = glyph_metrics(&image);
            // A solid mark: about half the pixmap, not a square block.
            assert!(
                (0.45..0.8).contains(&share),
                "{appearance:?} {size}: the glyph covers {share}"
            );
            // Not the logo's disc with the roll cut out of it (which left 60 % of the middle
            // covered): the middle is the roll itself.
            let middle = covered_middle(&image);
            assert!(
                middle >= 0.7,
                "{appearance:?} {size}: {middle} of the middle covered"
            );
            // The roll's end stays apart from its body, at 16 px too: across its left half,
            // a row in the middle third goes covered, clear, covered.
            assert!(
                (size / 3..size * 2 / 3).any(|y| covered_runs(&image, y, size / 2) >= 2),
                "{appearance:?} {size}: the roll's end merges with its body"
            );
            // From 22 px the two waves on the sheet are open.
            if size >= icon::MARK_DETAILED_FROM {
                assert!(holes >= 2, "{appearance:?} {size}: {holes} openings");
            }
        }
    }
}

/// The share of the pixels within three quarters of the radius of the centre that are at
/// least half opaque.
fn covered_middle(image: &RgbaImage) -> f32 {
    let centre = image.width() as f32 / 2.0;
    let (mut inside, mut covered) = (0, 0);
    for (x, y, pixel) in image.enumerate_pixels() {
        let (dx, dy) = (x as f32 + 0.5 - centre, y as f32 + 0.5 - centre);
        if (dx * dx + dy * dy).sqrt() < centre * 0.75 {
            inside += 1;
            if pixel.0[3] >= 128 {
                covered += 1;
            }
        }
    }
    covered as f32 / inside as f32
}

/// How many runs of at least half opaque pixels row `y` has left of `width`.
fn covered_runs(image: &RgbaImage, y: u32, width: u32) -> usize {
    let mut runs = 0;
    let mut previous = false;
    for x in 0..width {
        let covered = image.get_pixel(x, y).0[3] >= 128;
        if covered && !previous {
            runs += 1;
        }
        previous = covered;
    }
    runs
}

#[test]
fn colored_keeps_the_logo_colours() {
    let image = icon::render(Appearance::Colored, false, 64);
    let colours: std::collections::HashSet<[u8; 3]> = image
        .pixels()
        .filter(|pixel| pixel.0[3] == 255)
        .map(|pixel| [pixel.0[0], pixel.0[1], pixel.0[2]])
        .collect();
    assert!(colours.len() > 2, "{}", colours.len());
    // The chosen Veil ribbon's three exact colours (cyan, pink and white).
    // Its unread dot and monochrome fallback retain the shared rendering paths.
    for colour in [[0x5b, 0xce, 0xfa], [0xf5, 0xa9, 0xb8], [0xff, 0xff, 0xff]] {
        assert!(colours.contains(&colour), "missing {colour:?}");
    }
}

#[test]
fn dot_is_top_right_red_with_gap() {
    for appearance in [Appearance::Colored, Appearance::White, Appearance::Black] {
        for size in [32, 48, 64] {
            let with = icon::render(appearance, true, size);
            let without = icon::render(appearance, false, size);
            let radius = size as f32 * DOT_RADIUS;
            let gap = size as f32 * DOT_GAP;
            // The dot's centre is the original's red, opaque.
            let (cx, cy) = towards_centre(size, 0.0);
            assert_eq!(rgb(&with, cx, cy), DOT_RGB, "{appearance:?} {size}");
            assert_eq!(DOT_RGB, [0xdd, 0x00, 0x00]);
            assert_eq!(alpha(&with, cx, cy), 255, "{appearance:?} {size}");
            // In the gap the glyph is cut away: clear with the dot, where the coloured logo
            // without it is opaque (a monochrome glyph may be cut out there already).
            let (gx, gy) = towards_centre(size, radius + gap / 2.0);
            assert_eq!(alpha(&with, gx, gy), 0, "{appearance:?} {size}");
            if appearance == Appearance::Colored {
                assert_eq!(alpha(&without, gx, gy), 255, "{size}");
            }
            // Further in, the glyph is untouched.
            let (fx, fy) = towards_centre(size, radius + gap + 2.0);
            assert_eq!(
                with.get_pixel(fx, fy),
                without.get_pixel(fx, fy),
                "{appearance:?} {size}"
            );
            // The bottom-left quarter is untouched.
            for y in size / 2..size {
                for x in 0..size / 2 {
                    assert_eq!(with.get_pixel(x, y), without.get_pixel(x, y));
                }
            }
        }
    }
}

#[test]
fn no_dot_without_indicator() {
    for appearance in [Appearance::Colored, Appearance::White, Appearance::Black] {
        for size in SIZES {
            let image = icon::render(appearance, false, size);
            assert!(
                image.pixels().all(|pixel| [pixel.0[0], pixel.0[1], pixel.0[2]] != DOT_RGB
                    || pixel.0[3] == 0),
                "{appearance:?} {size}"
            );
        }
    }
}

#[test]
fn sizes_render() {
    assert_eq!(SIZES, [16, 22, 24, 32, 48, 64]);
    for appearance in [Appearance::Colored, Appearance::White, Appearance::Black] {
        for indicator in [false, true] {
            for size in SIZES.into_iter().chain([1, 2, 7, 256]) {
                let image = icon::render(appearance, indicator, size);
                assert_eq!(image.dimensions(), (size, size));
                assert!(image.pixels().any(|pixel| pixel.0[3] > 0), "{size}");
                // The logo is a disc: the corner opposite the dot is clear.
                if size >= 16 {
                    assert_eq!(alpha(&image, 0, size - 1), 0, "{appearance:?} {size}");
                }
            }
        }
    }
    // Nothing to draw is an empty image, not a panic.
    assert_eq!(
        icon::render(Appearance::White, true, 0).dimensions(),
        (0, 0)
    );
}

#[test]
fn appearance_follows_the_model_and_the_theme() {
    // `resolveTrayIconAppearance` (`D/TrayIconImage.ts:30-39`): black only for a light
    // system theme (Windows), white otherwise.
    assert_eq!(
        Appearance::resolve(TrayAppearance::Colored, true),
        Appearance::Colored
    );
    assert_eq!(
        Appearance::resolve(TrayAppearance::Colored, false),
        Appearance::Colored
    );
    assert_eq!(
        Appearance::resolve(TrayAppearance::Mono, true),
        Appearance::Black
    );
    assert_eq!(
        Appearance::resolve(TrayAppearance::Mono, false),
        Appearance::White
    );
}

fn recording_sink() -> (TraySink, Arc<Mutex<Vec<TrayEvent>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink_seen = Arc::clone(&seen);
    let sink: TraySink = Arc::new(move |event| sink_seen.lock().expect("lock").push(event));
    (sink, seen)
}

fn model(tooltip: &str) -> TrayModel {
    TrayModel {
        tooltip: tooltip.to_owned(),
        indicator: false,
        appearance: TrayAppearance::Mono,
        menu: vec![
            TrayItem::Action {
                label: "Show Flaxative".to_owned(),
                action: TrayAction::ToggleWindow,
                enabled: true,
            },
            TrayItem::Separator,
            TrayItem::Action {
                label: "Quit Flaxative".to_owned(),
                action: TrayAction::Quit,
                enabled: true,
            },
        ],
        accounts: Vec::new(),
    }
}

#[test]
fn fake_records_and_emits() {
    let (sink, seen) = recording_sink();
    let fake = FakeTray::new(sink);
    let handle = fake.clone();
    let mut tray: Box<dyn Tray> = Box::new(fake);

    assert!(handle.models().is_empty());
    assert!(!handle.shown());
    tray.set(&model("Flaxative")).expect("set");
    tray.set(&model("Flaxative - Unread messages"))
        .expect("set");
    assert_eq!(
        handle.models(),
        vec![model("Flaxative"), model("Flaxative - Unread messages")]
    );
    assert_eq!(handle.last(), Some(model("Flaxative - Unread messages")));
    assert!(handle.shown());

    tray.remove();
    assert_eq!(handle.removals(), 1);
    assert!(!handle.shown());

    handle.set_failing(true);
    assert!(matches!(
        tray.set(&model("Flaxative")),
        Err(TrayError::Failed(_))
    ));
    assert_eq!(handle.models().len(), 2);
    handle.set_failing(false);

    let events = [
        TrayEvent::Availability(TrayAvailability::Available),
        TrayEvent::Activate { token: None },
        TrayEvent::Activate {
            token: Some(ActivationToken::new("token-from-the-host")),
        },
        TrayEvent::ShowRequested,
        TrayEvent::Item(TrayAction::SetStatus(UserStatus::Dnd)),
    ];
    for event in events.clone() {
        handle.emit(event);
    }
    assert_eq!(*seen.lock().expect("lock"), events);
    // The token never reaches a log through `Debug`.
    let printed = format!("{:?}", events[2]);
    assert!(!printed.contains("token-from-the-host"), "{printed}");
}

#[test]
fn a_system_without_a_back_end_says_so() {
    // What `system_tray` returns where no back end exists (until Tasks 21 and 22).
    let (sink, seen) = recording_sink();
    let mut tray: Box<dyn Tray> = Box::new(UnsupportedTray::new(sink));
    assert_eq!(
        *seen.lock().expect("lock"),
        vec![TrayEvent::Availability(TrayAvailability::NoHost)]
    );
    assert!(matches!(
        tray.set(&model("Flaxative")),
        Err(TrayError::Unsupported)
    ));
    tray.remove();
}

fn status_menu() -> Vec<TrayItem> {
    let radio = |label: &str, status: UserStatus, checked: bool| TrayItem::Radio {
        label: label.to_owned(),
        action: TrayAction::SetStatus(status),
        checked,
    };
    vec![
        TrayItem::Action {
            label: "Hide Flaxative".to_owned(),
            action: TrayAction::HideWindow,
            enabled: true,
        },
        TrayItem::Action {
            label: "Open settings".to_owned(),
            action: TrayAction::OpenSettings,
            enabled: true,
        },
        TrayItem::Separator,
        TrayItem::Submenu {
            label: "Status".to_owned(),
            items: vec![
                radio("Online", UserStatus::Online, true),
                radio("Idle", UserStatus::Idle, false),
                radio("Do not disturb", UserStatus::Dnd, false),
                radio("Invisible", UserStatus::Invisible, false),
            ],
        },
        TrayItem::Separator,
        TrayItem::Action {
            label: "Check for updates".to_owned(),
            action: TrayAction::CheckForUpdates,
            enabled: false,
        },
        TrayItem::Separator,
        TrayItem::Action {
            label: "Quit Flaxative".to_owned(),
            action: TrayAction::Quit,
            enabled: true,
        },
    ]
}

#[test]
fn menu_flattening_keeps_order_and_ids() {
    // The id of an action is its place in `TrayAction::ALL` (append-only) plus one; 0 is
    // the root. Both back ends use this table.
    for (index, action) in TrayAction::ALL.iter().enumerate() {
        let id = action_id(action).expect("every listed action has an id");
        assert_eq!(id, i32::try_from(index).expect("small") + 1);
        assert_eq!(action_for_id(id).as_ref(), Some(action));
    }
    assert_eq!(action_id(&TrayAction::ToggleWindow), Some(1));
    assert_eq!(action_id(&TrayAction::Quit), Some(15));
    // Appended by #1545: "Hide Flaxative" is no longer the icon's toggle.
    assert_eq!(action_id(&TrayAction::HideWindow), Some(19));
    assert_eq!(action_id(&TrayAction::SetStatus(UserStatus::Offline)), None);
    assert_eq!(action_for_id(ROOT_ID), None);
    assert_eq!(action_for_id(-3), None);
    assert_eq!(action_for_id(10_000), None);

    let flat = flatten(&status_menu());
    let rows: Vec<(i32, i32, String)> = flat
        .items()
        .iter()
        .map(|item| {
            let what = match &item.kind {
                FlatKind::Action { label, enabled, .. } => format!("{label} {enabled}"),
                FlatKind::Radio { label, checked, .. } => format!("({label}) {checked}"),
                FlatKind::Submenu { label } => format!("{label} >"),
                FlatKind::Separator => "--".to_owned(),
            };
            (item.id, item.parent, what)
        })
        .collect();
    let submenu = rows[3].0;
    assert_eq!(
        rows,
        vec![
            (19, ROOT_ID, "Hide Flaxative true".to_owned()),
            (3, ROOT_ID, "Open settings true".to_owned()),
            (rows[2].0, ROOT_ID, "--".to_owned()),
            (submenu, ROOT_ID, "Status >".to_owned()),
            (4, submenu, "(Online) true".to_owned()),
            (5, submenu, "(Idle) false".to_owned()),
            (6, submenu, "(Do not disturb) false".to_owned()),
            (7, submenu, "(Invisible) false".to_owned()),
            (rows[8].0, ROOT_ID, "--".to_owned()),
            (12, ROOT_ID, "Check for updates false".to_owned()),
            (rows[10].0, ROOT_ID, "--".to_owned()),
            (15, ROOT_ID, "Quit Flaxative true".to_owned()),
        ]
    );
    // Rows without an action get ids of their own, above every action's.
    let mut ids: Vec<i32> = rows.iter().map(|row| row.0).collect();
    for structural in [rows[2].0, submenu, rows[8].0, rows[10].0] {
        assert!(structural > TrayAction::ALL.len() as i32, "{structural}");
    }
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), rows.len(), "ids are unique");
    // The same model flattens to the same ids.
    assert_eq!(flatten(&status_menu()), flat);

    // A click comes back as its action.
    assert_eq!(
        flat.action(5),
        Some(&TrayAction::SetStatus(UserStatus::Idle))
    );
    assert_eq!(flat.action(15), Some(&TrayAction::Quit));
    assert_eq!(flat.action(submenu), None);
    assert_eq!(flat.action(2), None, "not in this menu");
    assert_eq!(
        flat.children(submenu)
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        vec![4, 5, 6, 7]
    );
    assert_eq!(flat.children(ROOT_ID).count(), 8);

    // An action without an id, or one listed twice, still gets a unique id and maps back.
    let odd = flatten(&[
        TrayItem::Radio {
            label: "Offline".to_owned(),
            action: TrayAction::SetStatus(UserStatus::Offline),
            checked: false,
        },
        TrayItem::Action {
            label: "Quit".to_owned(),
            action: TrayAction::Quit,
            enabled: true,
        },
        TrayItem::Action {
            label: "Quit again".to_owned(),
            action: TrayAction::Quit,
            enabled: true,
        },
    ]);
    let odd_ids: Vec<i32> = odd.items().iter().map(|item| item.id).collect();
    assert_eq!(odd_ids[1], 15);
    assert!(odd_ids[0] > 15 && odd_ids[2] > 15 && odd_ids[0] != odd_ids[2]);
    assert_eq!(
        odd.action(odd_ids[0]),
        Some(&TrayAction::SetStatus(UserStatus::Offline))
    );
    assert_eq!(odd.action(odd_ids[2]), Some(&TrayAction::Quit));
}
