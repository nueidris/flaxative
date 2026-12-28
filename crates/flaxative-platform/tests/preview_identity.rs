//! The Flaxative Preview build (multi-instance spec §13, plan Task 0): with the `preview`
//! feature every identity value differs from the daily build's, so the two install and run
//! side by side and the Preview never reads or changes the daily build's folders, keyring
//! entries, lock, URL scheme or AppUserModelID.
//!
//! The preview tests are compiled only with the feature:
//! `cargo test -p flaxative-platform --features preview --test preview_identity` (`cargo xtask
//! ci` runs it). [`ui_and_platform_ids_agree`] runs under both variants.

#[cfg(feature = "preview")]
mod preview {
    use flaxative_platform::{
        APP_DISPLAY_NAME, APP_ID, APP_NAME, Paths, WINDOWS_APP_USER_MODEL_ID, desktop_entry,
        secrets, update,
    };

    /// The daily build's values, copied as literals: the feature must change every one.
    const STANDARD: [(&str, &str); 7] = [
        ("APP_NAME", "flaxative"),
        ("APP_DISPLAY_NAME", "Aurora"),
        ("APP_ID", "flaxative"),
        (
            "WINDOWS_APP_USER_MODEL_ID",
            "AuroraContributors.AuroraFluxer",
        ),
        ("secrets::SERVICE", "flaxative"),
        ("desktop_entry::OUR_SCHEME", "flaxative"),
        ("desktop_entry::DESKTOP_FILE", "flaxative.desktop"),
    ];

    fn preview_values() -> [(&'static str, &'static str); 7] {
        [
            ("APP_NAME", APP_NAME),
            ("APP_DISPLAY_NAME", APP_DISPLAY_NAME),
            ("APP_ID", APP_ID),
            ("WINDOWS_APP_USER_MODEL_ID", WINDOWS_APP_USER_MODEL_ID),
            ("secrets::SERVICE", secrets::SERVICE),
            ("desktop_entry::OUR_SCHEME", desktop_entry::OUR_SCHEME),
            ("desktop_entry::DESKTOP_FILE", desktop_entry::DESKTOP_FILE),
        ]
    }

    #[test]
    fn preview_identity_differs_in_every_constant() {
        for ((name, standard), (same_name, preview)) in STANDARD.iter().zip(preview_values()) {
            assert_eq!(*name, same_name);
            assert_ne!(*standard, preview, "{name} is the daily build's value");
        }
        // The values spec §13 and the plan name.
        assert_eq!(APP_NAME, "flaxative-preview");
        assert_eq!(APP_ID, "flaxative-preview");
        assert_eq!(APP_DISPLAY_NAME, "Aurora Preview");
        assert_eq!(
            WINDOWS_APP_USER_MODEL_ID,
            "AuroraContributors.AuroraFluxerPreview"
        );
        assert_eq!(secrets::SERVICE, "flaxative-preview");
        assert_eq!(desktop_entry::OUR_SCHEME, "flaxative-preview");
        assert_eq!(desktop_entry::DESKTOP_FILE, "flaxative-preview.desktop");
        assert_eq!(
            update::http::FEED_BASE,
            "http://127.0.0.1:0/updates-unconfigured"
        );
    }

    #[test]
    fn preview_paths_are_their_own() {
        let paths = Paths::new(APP_NAME);
        assert!(
            paths.config_dir.ends_with("flaxative-preview")
                || paths.config_dir.ends_with("flaxative-preview/config")
                || paths.config_dir.ends_with("flaxative-preview\\config"),
            "{}",
            paths.config_dir.display()
        );
        let daily = Paths::new("flaxative");
        for (preview, daily) in [
            (&paths.config_dir, &daily.config_dir),
            (&paths.data_dir, &daily.data_dir),
            (&paths.cache_dir, &daily.cache_dir),
            (&paths.log_dir, &daily.log_dir),
        ] {
            assert_ne!(preview, daily);
            assert!(!preview.starts_with(daily), "{}", preview.display());
        }
    }

    /// The Preview leaves the Electron client's `fluxer://` to the daily build, and never
    /// moves or deletes what the client stored under its old name.
    #[test]
    fn preview_claims_only_its_own_scheme() {
        assert_eq!(desktop_entry::CLAIMED_SCHEMES, [desktop_entry::OUR_SCHEME]);
    }
}

#[test]
fn ui_and_platform_ids_agree() {
    assert_eq!(flaxative_platform::APP_ID, flaxative_ui::app::APP_ID);
    assert_eq!(
        flaxative_platform::APP_DISPLAY_NAME,
        flaxative_ui::app::TITLE
    );
}

/// The tray and the system shortcuts' strings name the build that runs: "Flaxative
/// Preview" and `flaxative-preview` in the Preview, so its tray and shortcuts read apart
/// from the daily build's (#1319).
#[test]
fn tray_and_shortcut_names_are_the_builds() {
    use flaxative_core::shell::{system_shortcuts, tray};
    assert_eq!(tray::APP_NAME, flaxative_platform::APP_DISPLAY_NAME);
    assert_eq!(
        system_shortcuts::APP_NAME,
        flaxative_platform::APP_DISPLAY_NAME
    );
    assert_eq!(system_shortcuts::PORTAL_APP_ID, flaxative_platform::APP_ID);
    #[cfg(all(unix, not(target_os = "macos")))]
    assert_eq!(
        flaxative_platform::tray::linux::ITEM_ID,
        flaxative_platform::APP_ID
    );
}

/// Every scheme the build registers as its handler is one the client accepts: a click on
/// `flaxative-preview://…` must reach the Preview, not stop at the argument check
/// (`flaxative::config::is_link_argument`) or the link parser.
#[test]
fn claimed_schemes_are_accepted_links() {
    use flaxative_core::shell::links;
    for scheme in flaxative_platform::desktop_entry::CLAIMED_SCHEMES {
        assert!(
            links::SCHEMES.contains(&scheme),
            "{scheme} is not in links::SCHEMES"
        );
        let link = format!("{scheme}://channels/@me");
        assert!(links::parse(&link).is_ok(), "{link} was refused");
    }
}
