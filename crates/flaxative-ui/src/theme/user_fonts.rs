//! The fonts of the user's CSS theme, drawn wherever the client asks for its own.
//!
//! Every view names "Fluxer Sans" or "Fluxer Mono" ([`super::fonts`]), so a theme's font does
//! not reach the views: [`wear`] puts its faces under those two names in iced's font database
//! and sets the bundled ones aside, and [`take_off`] puts them back. The database is one for
//! the whole process, so the in-game overlay is written in the same fonts.
//!
//! User-chosen faces take priority; installed faces and bundled, openly licensed DM theme
//! families are available by their CSS family names. Nothing is downloaded at runtime.

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use flaxative_core::settings::local::AppFontKind;
use flaxative_core::voice::SoundBytes;
use iced::Font;
use iced::advanced::graphics::text::cosmic_text::FontSystem;
use iced::advanced::graphics::text::cosmic_text::fontdb::{
    Database, FaceInfo, ID, Source, Stretch, Style, Weight,
};
use iced::advanced::graphics::text::font_system;
use iced::font::Family;

use super::fonts::{self, FONT_MONO, FONT_SANS};

/// The most font files a theme keeps, and the most bytes of one.
pub const MAX_FILES: usize = 24;
pub const MAX_BYTES: usize = 8 * 1024 * 1024;

/// The weight a theme's own `font-weight` stands in for; the others are asked for by name.
const REGULAR: u16 = 400;
/// A CSS role explicitly at 400 does not inherit the theme's body weight.
const EXPLICIT_REGULAR: Font = Font::with_name("Fluxer Sans Explicit Regular");
/// The weights the client draws its fonts in.
const SANS_WEIGHTS: &[u16] = &[REGULAR, 500, 600, 700];
const MONO_WEIGHTS: &[u16] = &[REGULAR, 700];

/// The families in use instead of the bundled ones.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InUse {
    pub sans: Option<String>,
    pub mono: Option<String>,
    /// The font the theme asks for first, when the text has the client's own instead.
    pub missing: Option<String>,
}

/// What [`wear`] changed in the font database.
struct Swap {
    worn: Vec<ID>,
    aside: Vec<FaceInfo>,
}

static SWAP: Mutex<Swap> = Mutex::new(Swap {
    worn: Vec::new(),
    aside: Vec::new(),
});
static GENERATION: AtomicU64 = AtomicU64::new(0);
static HAS_EXPLICIT_REGULAR: AtomicBool = AtomicBool::new(false);

/// The sans face for roles whose canonical CSS sets a normal weight locally.
/// Plain inherited text still uses the theme's root weight.
#[must_use]
pub fn sans_explicit_regular() -> Font {
    if HAS_EXPLICIT_REGULAR.load(Ordering::Relaxed) {
        EXPLICIT_REGULAR
    } else {
        FONT_SANS
    }
}

/// Changes whenever the same [`Font`] starts to mean other faces. Whatever keeps shaped or
/// measured text keeps this with it.
#[must_use]
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

/// The faces of a TrueType or OpenType file; none when it is not one.
#[must_use]
pub fn faces(file: &SoundBytes) -> Vec<FaceInfo> {
    let mut database = Database::new();
    database.load_font_source(Source::Binary(Arc::new(file.clone())));
    database.faces().cloned().collect()
}

/// Draws the client's text with the theme's fonts: the family of `chosen` that `families`, the
/// theme's `font-family`, names, else the first one of `chosen`, else one installed on the
/// system. `weight` is the theme's weight for plain text. `light_on_dark` selects
/// coverage correction for DM Sans on a dark surface.
pub fn wear(
    chosen: &[FaceInfo],
    families: &[String],
    mono_families: &[String],
    weight: u16,
    light_on_dark: bool,
    app_font: AppFontKind,
) -> InUse {
    let mut system = font_system()
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    let mut swap = SWAP.lock().unwrap_or_else(PoisonError::into_inner);
    let changed = !swap.worn.is_empty();
    swap.undo(system.raw());
    let (in_use, slots) = choose(
        system.raw().db(),
        chosen,
        families,
        mono_families,
        weight,
        app_font,
    );
    HAS_EXPLICIT_REGULAR.store(
        in_use.sans.is_some() && weight != REGULAR,
        Ordering::Relaxed,
    );
    if !slots.is_empty() {
        // They have to be there to be set aside: at start iced has not loaded them yet. It
        // does not load the same static bytes twice.
        for font in fonts::load() {
            system.load_font(font);
        }
        let correct = light_on_dark
            && in_use
                .sans
                .as_deref()
                .is_some_and(|name| name.eq_ignore_ascii_case("DM Sans"));
        swap.apply(system.raw(), slots, correct);
    }
    if changed || !swap.worn.is_empty() {
        renew(&mut system);
    }
    in_use
}

/// Local OFL font assets for the shared theme. Parse once, only when a requested family needs them.
fn dm_faces() -> &'static [FaceInfo] {
    static FACES: OnceLock<Vec<FaceInfo>> = OnceLock::new();
    FACES.get_or_init(|| {
        let binaries: &[&[u8]] = &[
            include_bytes!("../../assets/fonts/dm-theme/DMSans-Light.ttf"),
            include_bytes!("../../assets/fonts/dm-theme/DMSans-Regular.ttf"),
            include_bytes!("../../assets/fonts/dm-theme/DMSans-Medium.ttf"),
            include_bytes!("../../assets/fonts/dm-theme/DMSans-SemiBold.ttf"),
            include_bytes!("../../assets/fonts/dm-theme/DMSans-Bold.ttf"),
            include_bytes!("../../assets/fonts/dm-theme/DMSans-LightItalic.ttf"),
            include_bytes!("../../assets/fonts/dm-theme/DMSans-RegularItalic.ttf"),
            include_bytes!("../../assets/fonts/dm-theme/DMSans-MediumItalic.ttf"),
            include_bytes!("../../assets/fonts/dm-theme/DMSans-SemiBoldItalic.ttf"),
            include_bytes!("../../assets/fonts/dm-theme/DMSans-BoldItalic.ttf"),
            include_bytes!("../../assets/fonts/dm-theme/DMMono-Regular.ttf"),
            include_bytes!("../../assets/fonts/dm-theme/DMMono-Italic.ttf"),
            include_bytes!("../../assets/fonts/dm-theme/DMMono-Medium.ttf"),
            include_bytes!("../../assets/fonts/dm-theme/DMMono-MediumItalic.ttf"),
        ];
        let mut db = Database::new();
        for bytes in binaries {
            db.load_font_source(Source::Binary(Arc::new(*bytes)));
        }
        db.faces().cloned().collect()
    })
}

fn requested_dm(families: &[String], name: &str) -> bool {
    families
        .iter()
        .take_while(|family| !is_own(family) && !is_generic(family))
        .any(|family| family.eq_ignore_ascii_case(name))
}

/// The families [`wear`] takes, and their faces as those of the client's fonts.
fn choose(
    database: &Database,
    chosen: &[FaceInfo],
    families: &[String],
    mono_families: &[String],
    weight: u16,
    app_font: AppFontKind,
) -> (InUse, Vec<FaceInfo>) {
    let (mut mono, mut sans): (Vec<&FaceInfo>, Vec<&FaceInfo>) =
        chosen.iter().partition(|face| face.monospaced);
    let family = if sans.is_empty() {
        sans = database
            .faces()
            .filter(|face| installed(face) && !face.monospaced)
            .collect();
        if requested_dm(families, "DM Sans") && !sans.iter().any(|face| is_of(face, "DM Sans")) {
            sans.extend(dm_faces().iter().filter(|face| !face.monospaced));
        }
        // The client's own font also stands for the generic ones.
        let own = families
            .iter()
            .position(|name| is_own(name) || is_generic(name));
        named(&sans, &families[..own.unwrap_or(families.len())]).or_else(|| {
            // A CSS family list (even 'Fluxer Sans' or a generic) keeps its existing semantics.
            // Only an absent family list inherits the device's preference.
            (families.is_empty() && app_font == AppFontKind::System)
                .then(|| system_family(&sans))
                .flatten()
        })
    } else {
        named(&sans, families).or_else(|| first_family(&sans))
    };

    let mut slots = Vec::new();
    if let Some(family) = &family {
        slots.extend(dress(&sans, family, FONT_SANS, SANS_WEIGHTS, weight));
        if weight != REGULAR {
            slots.extend(dress(&sans, family, EXPLICIT_REGULAR, &[REGULAR], REGULAR));
        }
    }
    let mono_family = if mono.is_empty() && !mono_families.is_empty() {
        mono = database
            .faces()
            .filter(|face| installed(face) && face.monospaced)
            .collect();
        if requested_dm(mono_families, "DM Mono") && !mono.iter().any(|face| is_of(face, "DM Mono"))
        {
            mono.extend(dm_faces().iter().filter(|face| face.monospaced));
        }
        let end = mono_families
            .iter()
            .position(|name| is_generic(name) || name.eq_ignore_ascii_case("Fluxer Mono"));
        named(&mono, &mono_families[..end.unwrap_or(mono_families.len())])
    } else {
        named(&mono, mono_families).or_else(|| first_family(&mono))
    };
    if let Some(family) = &mono_family {
        slots.extend(dress(&mono, family, FONT_MONO, MONO_WEIGHTS, weight));
    }
    let missing = families
        .first()
        .filter(|name| family.is_none() && !is_own(name) && !is_generic(name));
    let in_use = InUse {
        missing: missing.cloned(),
        sans: family,
        mono: mono_family,
    };
    (in_use, slots)
}

/// Gives the client its own fonts back.
pub fn take_off() {
    let mut system = font_system()
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    let mut swap = SWAP.lock().unwrap_or_else(PoisonError::into_inner);
    if swap.worn.is_empty() {
        return;
    }
    swap.undo(system.raw());
    HAS_EXPLICIT_REGULAR.store(false, Ordering::Relaxed);
    renew(&mut system);
}

/// Makes iced and the client's own caches shape every text again.
fn renew(system: &mut iced::advanced::graphics::text::FontSystem) {
    // iced has no call for this: loading anything, even no font at all, changes its version.
    system.load_font(Cow::Owned(Vec::new()));
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

// iced's web-colors blends in display space. Approximate linear-light blending
// for light text on a dark surface by encoding coverage once on atlas insertion.
// Only the mask changes, never the outline, metrics or the CSS weight.
static LIGHT_INK: std::sync::LazyLock<[u8; 256]> = std::sync::LazyLock::new(|| {
    std::array::from_fn(|i| ((i as f32 / 255.0).powf(1.0 / 2.2) * 255.0).round() as u8)
});

impl Swap {
    /// Puts `slots` in the place of the faces with the same name, weight and slant.
    fn apply(&mut self, system: &mut FontSystem, slots: Vec<FaceInfo>, correct: bool) {
        let database = system.db_mut();
        let replaced: Vec<FaceInfo> = database
            .faces()
            .filter(|face| slots.iter().any(|slot| same_slot(slot, face)))
            .cloned()
            .collect();
        for face in &replaced {
            database.remove_face(face.id);
        }
        self.aside = replaced;
        for slot in slots {
            let transfer = correct && !slot.monospaced;
            let id = system.db_mut().push_face_info(slot);
            if transfer {
                system.set_mask_transfer(id, Some(&LIGHT_INK));
            }
            self.worn.push(id);
        }
    }

    fn undo(&mut self, system: &mut FontSystem) {
        for id in self.worn.drain(..) {
            system.set_mask_transfer(id, None);
            system.db_mut().remove_face(id);
        }
        for face in self.aside.drain(..) {
            system.db_mut().push_face_info(face);
        }
    }
}

/// The faces of `family` as those of the client's `font`, one for each of `weights` and slant.
/// A slant the family does not have is left to the bundled font, or emphasis would not show.
fn dress(
    faces: &[&FaceInfo],
    family: &str,
    font: Font,
    weights: &[u16],
    regular: u16,
) -> Vec<FaceInfo> {
    let Family::Name(name) = font.family else {
        return Vec::new();
    };
    let mut slots = Vec::new();
    for style in [Style::Normal, Style::Italic] {
        for &weight in weights {
            let wanted = if weight == REGULAR { regular } else { weight };
            let of_family = faces.iter().filter(|face| {
                is_of(face, family) && (face.style == Style::Normal) == (style == Style::Normal)
            });
            let Some(face) = of_family.min_by_key(|face| distance(face, wanted)) else {
                continue;
            };
            let mut slot = FaceInfo::clone(face);
            slot.families.truncate(1);
            for (own, _) in &mut slot.families {
                name.clone_into(own);
            }
            slot.weight = Weight(weight);
            slot.stretch = Stretch::Normal;
            slot.style = style;
            slots.push(slot);
        }
    }
    slots
}

/// How far `face` is from normal width and from `weight`. Of two as far, CSS takes the lighter
/// for text and the heavier for bold.
fn distance(face: &FaceInfo, weight: u16) -> (u16, u16, u16) {
    let own = face.weight.0;
    (
        face.stretch
            .to_number()
            .abs_diff(Stretch::Normal.to_number()),
        own.abs_diff(weight),
        if weight <= 500 { own } else { u16::MAX - own },
    )
}

fn same_slot(slot: &FaceInfo, face: &FaceInfo) -> bool {
    let name = slot.families.first();
    slot.weight == face.weight
        && slot.style == face.style
        && face
            .families
            .iter()
            .any(|(family, _)| name.is_some_and(|(name, _)| name == family))
}

fn is_of(face: &FaceInfo, family: &str) -> bool {
    let mut families = face.families.iter();
    families.any(|(name, _)| name.eq_ignore_ascii_case(family))
}

/// The first of `families` that `faces` have.
fn named(faces: &[&FaceInfo], families: &[String]) -> Option<String> {
    let mut families = families.iter();
    families
        .find(|name| faces.iter().any(|face| is_of(face, name)))
        .cloned()
}

/// A controlled local interface-font fallback, not a new font download. On Windows the
/// static Segoe UI has the real weights and italics the existing alias system requires.
fn system_family(faces: &[&FaceInfo]) -> Option<String> {
    let candidates: &[&str] = if cfg!(windows) {
        &["Segoe UI"]
    } else if cfg!(target_os = "macos") {
        &["SF Pro Text", "SF Pro", "Helvetica Neue"]
    } else {
        &["Cantarell", "Ubuntu", "Noto Sans", "DejaVu Sans"]
    };
    candidates
        .iter()
        .find(|name| {
            faces
                .iter()
                .any(|face| is_of(face, name) && face.style == Style::Normal)
        })
        .map(|name| (*name).to_owned())
}

fn first_family(faces: &[&FaceInfo]) -> Option<String> {
    let (name, _) = faces.first()?.families.first()?;
    Some(name.clone())
}

/// Whether `family` is the client's own text font.
fn is_own(family: &str) -> bool {
    matches!(FONT_SANS.family, Family::Name(name) if name.eq_ignore_ascii_case(family))
}

/// Whether `family` is a CSS keyword for a kind of font.
fn is_generic(family: &str) -> bool {
    const KEYWORDS: [&str; 10] = [
        "serif",
        "sans-serif",
        "monospace",
        "cursive",
        "fantasy",
        "system-ui",
        "ui-serif",
        "ui-sans-serif",
        "ui-monospace",
        "ui-rounded",
    ];
    KEYWORDS
        .iter()
        .any(|keyword| keyword.eq_ignore_ascii_case(family))
}

/// Whether the system has `face`: what comes from memory is the client's or a member's name
/// font.
const fn installed(face: &FaceInfo) -> bool {
    !matches!(face.source, Source::Binary(_))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(weight: u16, style: Style) -> FaceInfo {
        let file = include_bytes!("../../../../fixtures/fonts/cosmetics-sans.ttf");
        let mut face = faces(&file.to_vec().into()).remove(0);
        face.weight = Weight(weight);
        face.style = style;
        face
    }

    /// The weights that end up in the slots of `family`, by the marks of the faces.
    fn dressed(own: &[(u16, Style)], regular: u16) -> Vec<(u16, Style, String)> {
        let faces: Vec<FaceInfo> = own
            .iter()
            .map(|&(weight, style)| FaceInfo {
                post_script_name: weight.to_string(),
                ..face(weight, style)
            })
            .collect();
        let faces: Vec<&FaceInfo> = faces.iter().collect();
        dress(&faces, "cosmetics sans", FONT_SANS, SANS_WEIGHTS, regular)
            .into_iter()
            .map(|slot| {
                assert_eq!(slot.families.len(), 1);
                assert_eq!(slot.families[0].0, "Fluxer Sans");
                (slot.weight.0, slot.style, slot.post_script_name)
            })
            .collect()
    }

    #[test]
    fn system_is_an_installed_fallback_not_a_css_override() {
        use std::path::PathBuf;
        let family = if cfg!(windows) {
            "Segoe UI"
        } else if cfg!(target_os = "macos") {
            "Helvetica Neue"
        } else {
            "Noto Sans"
        };
        let mut db = Database::new();
        let mut installed = face(400, Style::Normal);
        installed.source = Source::File(PathBuf::from("synthetic-system-face.ttf"));
        installed.families[0].0 = family.to_owned();
        db.push_face_info(installed);
        let (in_use, slots) = choose(&db, &[], &[], &[], 400, AppFontKind::System);
        assert_eq!(in_use.sans.as_deref(), Some(family));
        assert!(!slots.is_empty());
        assert!(
            choose(&db, &[], &[], &[], 400, AppFontKind::FluxerSans)
                .1
                .is_empty()
        );
        let (in_use, _) = choose(
            &db,
            &[],
            &["DM Sans".to_owned()],
            &[],
            300,
            AppFontKind::System,
        );
        assert_eq!(in_use.sans.as_deref(), Some("DM Sans"));
        let chosen = face(400, Style::Normal);
        let (in_use, _) = choose(&db, &[chosen], &[], &[], 400, AppFontKind::System);
        assert_eq!(in_use.sans.as_deref(), Some("Cosmetics Sans"));
        assert!(
            choose(&Database::new(), &[], &[], &[], 400, AppFontKind::System)
                .1
                .is_empty()
        );
        assert!(
            choose(
                &db,
                &[],
                &["Fluxer Sans".to_owned()],
                &[],
                400,
                AppFontKind::System
            )
            .1
            .is_empty()
        );
    }

    #[test]
    fn each_weight_takes_the_nearest_face() {
        let slot = |weight: u16, own: &str| (weight, Style::Normal, own.to_owned());
        let normal = |weights: &[u16]| {
            let faces = weights.iter().map(|&weight| (weight, Style::Normal));
            faces.collect::<Vec<_>>()
        };
        assert_eq!(
            dressed(&normal(&[300, 400, 500, 700]), 300),
            [
                slot(400, "300"),
                slot(500, "500"),
                slot(600, "700"),
                slot(700, "700"),
            ]
        );
        assert_eq!(
            dressed(&normal(&[300, 500]), 400),
            [
                slot(400, "300"),
                slot(500, "500"),
                slot(600, "500"),
                slot(700, "500"),
            ]
        );
    }

    #[test]
    fn a_family_without_italics_leaves_them_to_the_bundled_font() {
        let slots = dressed(&[(400, Style::Normal)], 400);
        assert_eq!(slots.len(), SANS_WEIGHTS.len());
        let slots = dressed(&[(400, Style::Normal), (400, Style::Oblique)], 400);
        let italic = |slot: &&(u16, Style, String)| slot.1 == Style::Italic;
        assert_eq!(slots.iter().filter(italic).count(), SANS_WEIGHTS.len());
    }

    #[test]
    fn chosen_files_come_before_installed_fonts() {
        let of = |family: &str, monospaced: bool, source: Source| {
            let mut face = face(400, Style::Normal);
            family.clone_into(&mut face.families[0].0);
            FaceInfo {
                monospaced,
                source,
                ..face
            }
        };
        let file = || Source::Binary(Arc::new([0_u8; 0]));
        let on_disk = || Source::File("installed.ttf".into());
        let mut system = Database::new();
        system.push_face_info(of("Arial", false, on_disk()));
        system.push_face_info(of("Member's Name", false, file()));
        let files = [of("Mine", false, file()), of("Mine Mono", true, file())];

        let choice = |chosen: &[FaceInfo], families: &[&str]| {
            let families: Vec<String> = families.iter().map(|&name| name.to_owned()).collect();
            let (in_use, slots) = choose(
                &system,
                chosen,
                &families,
                &[],
                400,
                AppFontKind::FluxerSans,
            );
            let worn = in_use.sans.is_some() || in_use.mono.is_some();
            assert_eq!(slots.is_empty(), !worn);
            [in_use.sans, in_use.mono, in_use.missing].map(Option::unwrap_or_default)
        };
        assert_eq!(choice(&files, &["Arial"]), ["Mine", "Mine Mono", ""]);
        assert_eq!(choice(&files[1..], &["arial"]), ["arial", "Mine Mono", ""]);
        assert_eq!(choice(&[], &["Other", "Arial"]), ["Arial", "", ""]);
        assert_eq!(choice(&[], &["Other", "serif", "Arial"]), ["", "", "Other"]);
        assert_eq!(choice(&[], &["Fluxer Sans", "Arial"]), ["", "", ""]);
        let member = "Member's Name";
        assert_eq!(choice(&[], &[member]), ["", "", member]);
        assert_eq!(choice(&[], &[]), ["", "", ""]);
    }

    #[test]
    fn actual_dm_theme_families_work_without_system_fonts_or_chosen_files() {
        let db = Database::new();
        let sans = ["DM Sans".to_owned(), "sans-serif".to_owned()];
        let mono = ["DM Mono".to_owned(), "monospace".to_owned()];
        let (in_use, slots) = choose(&db, &[], &sans, &mono, 400, AppFontKind::FluxerSans);
        assert_eq!(in_use.sans.as_deref(), Some("DM Sans"));
        assert_eq!(in_use.mono.as_deref(), Some("DM Mono"));
        assert!(in_use.missing.is_none());
        assert_eq!(slots.len(), 2 * (SANS_WEIGHTS.len() + MONO_WEIGHTS.len()));
        assert!(
            choose(&db, &[], &[], &[], 400, AppFontKind::FluxerSans)
                .1
                .is_empty()
        );
    }

    #[test]
    fn deliberate_normal_weight_keeps_the_actual_regular_face_in_a_light_theme() {
        let db = Database::new();
        let (_, slots) = choose(
            &db,
            &[],
            &["DM Sans".to_owned()],
            &[],
            300,
            AppFontKind::FluxerSans,
        );
        let face_at = |font: Font| {
            let Family::Name(name) = font.family else {
                panic!("named font")
            };
            slots
                .iter()
                .find(|face| {
                    is_of(face, name) && face.style == Style::Normal && face.weight.0 == REGULAR
                })
                .expect("a normal slot")
        };
        let inherited = face_at(FONT_SANS);
        let explicit = face_at(EXPLICIT_REGULAR);
        assert_eq!(
            inherited.post_script_name,
            dm_faces()
                .iter()
                .find(|face| {
                    face.weight.0 == 300 && face.style == Style::Normal && !face.monospaced
                })
                .unwrap()
                .post_script_name
        );
        assert_eq!(
            explicit.post_script_name,
            dm_faces()
                .iter()
                .find(|face| {
                    face.weight.0 == 400 && face.style == Style::Normal && !face.monospaced
                })
                .unwrap()
                .post_script_name
        );
        assert_ne!(inherited.post_script_name, explicit.post_script_name);
    }

    #[test]
    fn dark_dm_sans_changes_only_edge_coverage_through_the_atlas_rasterizer() {
        use iced::advanced::graphics::text::cosmic_text::{
            Attrs, Buffer, Family, Metrics, Shaping, SwashCache, SwashContent,
        };

        let mut system = FontSystem::new_with_locale_and_db("en-US".into(), Database::new());
        let mut swap = Swap {
            worn: Vec::new(),
            aside: Vec::new(),
        };
        let mut raster = |correct| {
            swap.undo(&mut system);
            let (_, slots) = choose(
                system.db(),
                &[],
                &["DM Sans".to_owned()],
                &[],
                300,
                AppFontKind::FluxerSans,
            );
            swap.apply(&mut system, slots, correct);
            let mut buffer = Buffer::new(&mut system, Metrics::new(16.0, 24.0));
            let attrs = Attrs::new().family(Family::Name("Fluxer Sans"));
            buffer.set_text(&mut system, "Poético", &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(&mut system, false);
            let mut cache = SwashCache::new();
            let mut layout = Vec::new();
            let mut pixels = Vec::new();
            for glyph in buffer.layout_runs().flat_map(|run| run.glyphs.iter()) {
                let key = glyph.physical((0.0, 0.0), 1.0).cache_key;
                let image = cache.get_image_uncached(&mut system, key).unwrap();
                assert!(matches!(image.content, SwashContent::Mask));
                let p = image.placement;
                layout.push((glyph.x, glyph.w, p.left, p.top, p.width, p.height));
                pixels.extend(image.data);
            }
            (layout, pixels)
        };
        let original = raster(false);
        let corrected = raster(true);
        assert_eq!(original.0, corrected.0);
        assert_eq!(original.1.len(), corrected.1.len());
        assert_eq!((LIGHT_INK[0], LIGHT_INK[255]), (0, 255));
        assert_ne!(original.1, corrected.1);
        for (&before, &after) in original.1.iter().zip(&corrected.1) {
            assert_eq!(after, LIGHT_INK[usize::from(before)]);
        }
        assert_eq!(raster(false), original);
    }

    #[test]
    fn a_file_that_is_not_a_font_has_no_faces() {
        assert!(faces(&b"wOF2 not read".to_vec().into()).is_empty());
    }
}
