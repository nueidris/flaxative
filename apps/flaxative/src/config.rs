//! [`Config`]: what the command line and the environment ask for.

use std::ffi::OsString;
use std::path::PathBuf;

use clap::{CommandFactory, FromArgMatches, Parser};
use flaxative_core::shell::window::Launch;
use flaxative_core::shell::{ActivationToken, InputHookMode, InstanceMessage, ShellTask};
use url::Url;

/// Environment variable naming the instance (`--instance` wins over it).
pub const ENV_INSTANCE: &str = "FLUXER_INSTANCE";
/// Environment variable holding the log filter, in `tracing_subscriber::EnvFilter` syntax
/// (`debug`, `fluxer_gateway=trace,info`, …).
pub const ENV_LOG: &str = "FLUXER_LOG";
/// Environment variable pointing the updater at another feed base (`<base>/<channel>.json`),
/// to try a release build against a local feed (update §4.6).
pub const ENV_UPDATE_FEED_BASE: &str = "FLUXER_UPDATE_FEED_BASE";
/// The scenario `--devserver` plays when none is named.
pub const DEFAULT_SCENARIO: &str = "basic";

/// How this run of the client was asked to behave.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    /// The instance to start on (#1360): the account on it comes to the front, else an
    /// account is being added there, as "Add an account" does; no other account is changed,
    /// and with no account the login screen is on it.
    pub instance: Option<Url>,
    /// Log filter; `None` logs at `info`.
    pub log_filter: Option<String>,
    /// Run against a `fluxer-devserver` playing this scenario and log in as the demo user.
    /// Nothing is read from or written to the settings file, the keyring or the cache.
    pub devserver: Option<String>,
    /// Write the gateway frames and REST exchanges of the session into this directory,
    /// with secrets redacted.
    pub record: Option<PathBuf>,
    /// Print version, system and path information, then exit.
    pub debug_info: bool,
    /// Print the time from the start of the process to the store's first event (its
    /// settings loaded) and to the window's first frame (#96). With [`Config::debug_info`]
    /// the client starts (the report printed first), prints them and quits after the first
    /// frame; alone, it keeps running.
    pub time_startup: bool,
    /// Start DeepFilterNet on a test signal (no sound device), print what happened, then
    /// exit: 0 when it ran, 1 when it could not (#868).
    pub check_noise_suppression: bool,
    /// Find the hardware video encoders, self-test each at 1080p60 and 1440p60, print the
    /// numbers and what a screen share would use, then exit (#888; Windows builds test, others
    /// say there is nothing to test).
    pub check_hardware_encoder: bool,
    /// Use virtual sound devices instead of the system's: nothing is captured or played.
    /// `--devserver` always does.
    pub audio_null: bool,
    /// Capture a moving test pattern and a tone instead of the screen and the computer's
    /// sound (only in builds with the `capture-fake` feature). `--devserver` always does.
    pub capture_fake: bool,
    /// Capture the camera test pattern from fake cameras instead of a real camera (only in
    /// builds with the `capture-fake` feature). `--devserver` always does.
    pub camera_fake: bool,
    /// The updater's feed base instead of the compiled-in one (`FLUXER_UPDATE_FEED_BASE`).
    /// `--devserver` points it at the devserver whatever this says.
    pub update_feed_base: Option<Url>,
    /// With `--devserver`: what the fake update feed offers (`newer`, `newest`, `same`,
    /// `bad-sha`, `malformed`, `none`); `None` is `newer`.
    pub update_scenario: Option<String>,
    /// `--autostart`: started at login by the autostart entry; with "Start minimized" and a
    /// tray, no window opens (Desktop shell spec §7.1).
    pub autostart: bool,
    /// A `fluxer://` or `flaxative://` link to open (`--url`, or a bare link argument as the
    /// desktop entry's `%U` and the Windows URL handler pass it). Checked by the store
    /// (`flaxative_core::shell::links`), never logged.
    pub url: Option<String>,
    /// `--task <name>`: a launcher task (`open-settings`, `new-dm`, the desktop entry's actions).
    pub task: Option<ShellTask>,
    /// `--reset-window-state`: the stored window size and position are ignored.
    pub reset_window_state: bool,
    /// `--no-tray`: no tray icon for this run.
    pub no_tray: bool,
    /// `--relaunched-from <pid>` (hidden): the updater or "Restart" started this process from
    /// process `pid`, which it waits for before taking the instance (#754).
    pub relaunched_from: Option<u32>,
    /// `--input-hook <auto|off|evdev|native>`: how global shortcuts are read
    /// (`--fluxer-input-hook` of the original, Desktop shell spec §8.3); `Auto` (not given)
    /// leaves it to the settings.
    pub input_hook: InputHookMode,
    /// `--no-overlay`: no in-game overlay for this run (Overlay spec §5.4); the settings say
    /// so (`Unavailable::Off`).
    pub no_overlay: bool,
    /// `--no-games`: no game detection for this run (Game activity spec §6.5); the settings
    /// say so (`Reason::Off`).
    pub no_games: bool,
    /// `--no-custom-theme`: the user's CSS theme is not worn for this run, so that one which
    /// makes the client unusable can be turned off or removed in the settings.
    pub no_custom_theme: bool,
}

/// The command line or the environment cannot be used.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// Wrong usage, or `--help` / `--version` (which clap reports the same way; see
    /// `clap::Error::exit`).
    #[error(transparent)]
    Usage(#[from] clap::Error),
    /// The instance is not an `http(s)` URL with a host.
    #[error("{source_name}: `{value}` is not an instance URL ({reason})")]
    Instance {
        /// `--instance` or the environment variable's name.
        source_name: &'static str,
        value: String,
        reason: String,
    },
    /// `FLUXER_UPDATE_FEED_BASE` is not an `http(s)` URL with a host.
    #[error("{ENV_UPDATE_FEED_BASE}: `{value}` is not a feed URL ({reason})")]
    UpdateFeedBase { value: String, reason: String },
    /// A bare argument that is not a `fluxer://` or `flaxative://` link. The argument is not
    /// repeated: it may be a link.
    #[error("the only argument taken without an option is a fluxer:// or flaxative:// link")]
    NotALink,
    /// `--url` and a bare link both given.
    #[error("give one link: --url or a bare link, not both")]
    TwoLinks,
}

/// Flaxative, a desktop client for Fluxer instances.
#[derive(Debug, Parser)]
#[command(name = "flaxative")]
struct Args {
    /// Instance to talk to, e.g. https://fluxer.example; without it the login screen asks
    /// [env: FLUXER_INSTANCE]
    #[arg(long, value_name = "URL")]
    instance: Option<String>,
    /// Run against the fixture server instead of an instance, logged in as the demo user
    #[arg(
        long,
        value_name = "SCENARIO",
        num_args = 0..=1,
        default_missing_value = DEFAULT_SCENARIO,
    )]
    devserver: Option<String>,
    /// Record gateway frames and REST exchanges into DIR, secrets redacted
    #[arg(long, value_name = "DIR")]
    record: Option<PathBuf>,
    /// Print version, system, GPU and path information, then exit
    #[arg(long)]
    debug_info: bool,
    /// Print the time from the start to the settings loaded and to the first frame; with
    /// --debug-info, quit after the first frame
    #[arg(long)]
    time_startup: bool,
    /// Start DeepFilterNet noise suppression on a test signal (no sound device), then exit
    #[arg(long)]
    check_noise_suppression: bool,
    /// Self-test the hardware video encoders (no window, no camera, no screen), print the
    /// results, then exit
    #[arg(long)]
    check_hardware_encoder: bool,
    /// Use virtual sound devices: nothing is captured from the microphone or played
    #[arg(long)]
    audio_null: bool,
    /// Share a test pattern and a tone instead of the screen and the computer's sound
    #[arg(long)]
    capture_fake: bool,
    /// Show a test pattern from fake cameras instead of a real camera
    #[arg(long)]
    camera_fake: bool,
    /// With --devserver: what the fake update feed offers
    #[arg(
        long,
        value_name = "SCENARIO",
        value_parser = ["newer", "newest", "same", "bad-sha", "malformed", "none"],
    )]
    update_scenario: Option<String>,
    /// Started at login: with "Start minimized" on, only the tray icon shows
    #[arg(long)]
    autostart: bool,
    /// Open a fluxer:// or flaxative:// link (in the running client, if there is one)
    #[arg(long, value_name = "URL")]
    url: Option<String>,
    /// Run a launcher task (in the running client, if there is one)
    #[arg(long, value_name = "NAME", value_parser = ShellTask::ALL.map(ShellTask::name))]
    task: Option<String>,
    /// Open the window at the default size and place, ignoring the stored ones
    #[arg(long)]
    reset_window_state: bool,
    /// Show no tray icon for this run
    #[arg(long)]
    no_tray: bool,
    /// The process that started this one (the updater's and "Restart"'s relaunch)
    #[arg(long, value_name = "PID", hide = true)]
    relaunched_from: Option<u32>,
    /// How global shortcuts are read: auto, off, evdev (direct input) or native (the
    /// platform's own hook where the desktop's portal would be used)
    #[arg(
        long,
        value_name = "MODE",
        value_parser = ["auto", "off", "evdev", "native"],
    )]
    input_hook: Option<String>,
    /// Show no in-game voice overlay for this run
    #[arg(long)]
    no_overlay: bool,
    /// Detect no games for this run
    #[arg(long)]
    no_games: bool,
    /// Leave the custom CSS theme off for this run
    #[arg(long)]
    no_custom_theme: bool,
    /// A fluxer:// or flaxative:// link, as the desktop passes it
    #[arg(value_name = "LINK", hide = true)]
    link: Option<String>,
}

impl Config {
    /// The configuration of this process: its arguments, then `FLUXER_INSTANCE` and
    /// `FLUXER_LOG`.
    ///
    /// # Errors
    ///
    /// See [`ConfigError`].
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::parse(std::env::args_os(), |name| std::env::var(name).ok())
    }

    /// [`Config::from_env`] over explicit inputs: `args` starts with the program name, `env`
    /// looks a variable up. A variable that is empty counts as unset.
    ///
    /// # Errors
    ///
    /// See [`ConfigError`].
    pub fn parse<I, T>(args: I, env: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError>
    where
        I: IntoIterator<Item = T>,
        T: Into<OsString> + Clone,
    {
        // `--version` names the release (#760), not only the crate version.
        let matches = Args::command()
            .version(crate::debug_info::this_version_line())
            .try_get_matches_from(args)?;
        let args = Args::from_arg_matches(&matches)?;
        let env = |name: &str| env(name).filter(|value| !value.trim().is_empty());
        let instance = match (args.instance, env(ENV_INSTANCE)) {
            (Some(value), _) => Some(parse_instance("--instance", &value)?),
            (None, Some(value)) => Some(parse_instance(ENV_INSTANCE, &value)?),
            (None, None) => None,
        };
        let update_feed_base = match env(ENV_UPDATE_FEED_BASE) {
            Some(value) => Some(
                parse_instance(ENV_UPDATE_FEED_BASE, &value).map_err(|error| match error {
                    ConfigError::Instance { value, reason, .. } => {
                        ConfigError::UpdateFeedBase { value, reason }
                    }
                    other => other,
                })?,
            ),
            None => None,
        };
        if args
            .link
            .as_deref()
            .is_some_and(|link| !is_link_argument(link))
        {
            return Err(ConfigError::NotALink);
        }
        let url = match (args.url, args.link) {
            (Some(_), Some(_)) => return Err(ConfigError::TwoLinks),
            (url, link) => url.or(link),
        };
        Ok(Self {
            instance,
            log_filter: env(ENV_LOG),
            devserver: args.devserver,
            record: args.record,
            debug_info: args.debug_info,
            time_startup: args.time_startup,
            check_noise_suppression: args.check_noise_suppression,
            check_hardware_encoder: args.check_hardware_encoder,
            audio_null: args.audio_null,
            capture_fake: args.capture_fake,
            camera_fake: args.camera_fake,
            update_feed_base,
            update_scenario: args.update_scenario,
            autostart: args.autostart,
            url,
            task: args.task.as_deref().and_then(ShellTask::from_name),
            reset_window_state: args.reset_window_state,
            no_tray: args.no_tray,
            relaunched_from: args.relaunched_from,
            input_hook: args
                .input_hook
                .as_deref()
                .and_then(InputHookMode::parse)
                .unwrap_or_default(),
            no_overlay: args.no_overlay,
            no_games: args.no_games,
            no_custom_theme: args.no_custom_theme,
        })
    }

    /// How the client was launched, for the window rules
    /// (`flaxative_core::shell::window::{opens_at_start, start_placement}`).
    #[must_use]
    pub const fn launch(&self) -> Launch {
        Launch {
            autostart: self.autostart,
            reset_window_state: self.reset_window_state,
            no_tray: self.no_tray,
        }
    }

    /// What this launch tells the client already running (Desktop shell spec §7.2): its link,
    /// else its task, else to show itself, with the launcher's activation token
    /// (`XDG_ACTIVATION_TOKEN`) when there is one.
    #[must_use]
    pub fn instance_message(&self, activation_token: Option<String>) -> InstanceMessage {
        if let Some(url) = &self.url {
            InstanceMessage::OpenUrl(url.clone())
        } else if let Some(task) = self.task {
            InstanceMessage::Task(task)
        } else {
            InstanceMessage::Activate {
                token: activation_token
                    .filter(|token| !token.is_empty())
                    .map(ActivationToken::new),
            }
        }
    }
}

/// Whether a bare argument is a link of the client's schemes (`fluxer:`, `flaxative:`, and
/// `flaxative-preview:` in the Preview; any case); the store checks the rest.
#[must_use]
pub fn is_link_argument(argument: &str) -> bool {
    flaxative_core::shell::links::SCHEMES.iter().any(|scheme| {
        argument
            .get(..=scheme.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(&format!("{scheme}:")))
    })
}

fn parse_instance(source_name: &'static str, value: &str) -> Result<Url, ConfigError> {
    let error = |reason: String| ConfigError::Instance {
        source_name,
        value: value.to_owned(),
        reason,
    };
    let url = Url::parse(value.trim()).map_err(|parse| error(parse.to_string()))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(error("the scheme must be http or https".to_owned()));
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(error("there is no host".to_owned()));
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_env(_: &str) -> Option<String> {
        None
    }

    fn parse(args: &[&str]) -> Result<Config, ConfigError> {
        Config::parse(
            std::iter::once("flaxative").chain(args.iter().copied()),
            no_env,
        )
    }

    /// `--version` prints the release version (#760), or `dev` and the commit for a
    /// development build such as this test's, not only the crate version.
    #[test]
    fn version_names_the_release() {
        let Err(ConfigError::Usage(error)) = parse(&["--version"]) else {
            panic!("--version is clap's DisplayVersion");
        };
        assert_eq!(error.kind(), clap::error::ErrorKind::DisplayVersion);
        assert_eq!(
            error.to_string().trim_end(),
            format!(
                "flaxative {}",
                crate::debug_info::version_line(
                    None,
                    crate::debug_info::VERSION,
                    crate::debug_info::GIT_SHA
                )
            )
        );
    }

    #[test]
    fn nothing_given_is_the_default() {
        assert_eq!(parse(&[]).expect("config"), Config::default());
    }

    #[test]
    fn flag_wins_over_environment_for_the_instance() {
        let env = |name: &str| match name {
            ENV_INSTANCE => Some("https://env.example.org".to_owned()),
            ENV_LOG => Some("fluxer_gateway=trace,info".to_owned()),
            _ => None,
        };
        let from_env = Config::parse(["flaxative"], env).expect("config");
        assert_eq!(
            from_env.instance.as_ref().map(Url::as_str),
            Some("https://env.example.org/")
        );
        assert_eq!(
            from_env.log_filter.as_deref(),
            Some("fluxer_gateway=trace,info")
        );

        let from_flag = Config::parse(["flaxative", "--instance", "http://127.0.0.1:8080"], env)
            .expect("config");
        assert_eq!(
            from_flag.instance.as_ref().map(Url::as_str),
            Some("http://127.0.0.1:8080/")
        );
    }

    #[test]
    fn empty_environment_variables_count_as_unset() {
        let config = Config::parse(["flaxative"], |_| Some("  ".to_owned())).expect("config");
        assert_eq!(config, Config::default());
    }

    #[test]
    fn devserver_scenario_is_optional() {
        assert_eq!(
            parse(&["--devserver"])
                .expect("config")
                .devserver
                .as_deref(),
            Some(DEFAULT_SCENARIO)
        );
        assert_eq!(
            parse(&["--devserver", "busy"])
                .expect("config")
                .devserver
                .as_deref(),
            Some("busy")
        );
        // The flag does not swallow the next flag as its scenario.
        let config = parse(&["--devserver", "--record", "out"]).expect("config");
        assert_eq!(config.devserver.as_deref(), Some(DEFAULT_SCENARIO));
        assert_eq!(config.record, Some(PathBuf::from("out")));
    }

    #[test]
    fn time_startup_is_read() {
        let config = parse(&["--debug-info", "--time-startup"]).expect("config");
        assert!(config.debug_info && config.time_startup);
        assert!(!parse(&[]).expect("config").time_startup);
    }

    #[test]
    fn debug_info_and_record_are_read() {
        let config = parse(&["--debug-info", "--record", "some/dir"]).expect("config");
        assert!(config.debug_info);
        assert_eq!(config.record, Some(PathBuf::from("some/dir")));
    }

    #[test]
    fn capture_fake_is_read() {
        assert!(parse(&["--capture-fake"]).expect("config").capture_fake);
        assert!(
            parse(&["--check-noise-suppression"])
                .expect("config")
                .check_noise_suppression
        );
        assert!(
            parse(&["--check-hardware-encoder"])
                .expect("config")
                .check_hardware_encoder
        );
        assert!(!parse(&[]).expect("config").check_hardware_encoder);
        assert!(!parse(&[]).expect("config").capture_fake);
    }

    #[test]
    fn camera_fake_is_read() {
        assert!(parse(&["--camera-fake"]).expect("config").camera_fake);
        assert!(!parse(&[]).expect("config").camera_fake);
        assert!(!parse(&["--capture-fake"]).expect("config").camera_fake);
    }

    #[test]
    fn instance_must_be_a_web_url_with_a_host() {
        for bad in ["fluxer.forked.io", "ftp://fluxer.forked.io", "not a url"] {
            let error = parse(&["--instance", bad]).expect_err(bad);
            assert!(
                matches!(&error, ConfigError::Instance { source_name: "--instance", value, .. } if value == bad),
                "{error}"
            );
        }
        let error = Config::parse(["flaxative"], |name| {
            (name == ENV_INSTANCE).then(|| "nope".to_owned())
        })
        .expect_err("a bad FLUXER_INSTANCE");
        assert!(error.to_string().contains(ENV_INSTANCE), "{error}");
    }

    #[test]
    fn update_feed_base_and_scenario_are_read() {
        let config = Config::parse(["flaxative", "--update-scenario", "bad-sha"], |name| {
            (name == ENV_UPDATE_FEED_BASE).then(|| "http://127.0.0.1:9/feed".to_owned())
        })
        .expect("config");
        assert_eq!(config.update_scenario.as_deref(), Some("bad-sha"));
        assert_eq!(
            config.update_feed_base.as_ref().map(Url::as_str),
            Some("http://127.0.0.1:9/feed")
        );
        assert!(matches!(
            parse(&["--update-scenario", "sideways"]),
            Err(ConfigError::Usage(_))
        ));
        let error = Config::parse(["flaxative"], |name| {
            (name == ENV_UPDATE_FEED_BASE).then(|| "nope".to_owned())
        })
        .expect_err("a bad feed base");
        assert!(
            matches!(error, ConfigError::UpdateFeedBase { .. }),
            "{error}"
        );
    }

    #[test]
    fn shell_options_are_read() {
        let config = parse(&[
            "--autostart",
            "--reset-window-state",
            "--no-tray",
            "--relaunched-from",
            "42",
            "--task",
            "open-settings",
        ])
        .expect("config");
        assert!(config.autostart && config.reset_window_state && config.no_tray);
        assert_eq!(config.relaunched_from, Some(42));
        assert_eq!(config.task, Some(ShellTask::OpenSettings));
        assert_eq!(
            config.launch(),
            Launch {
                autostart: true,
                reset_window_state: true,
                no_tray: true,
            }
        );
        assert_eq!(
            parse(&["--task", "new-dm"]).expect("config").task,
            Some(ShellTask::NewDirectMessage)
        );
        assert!(matches!(
            parse(&["--task", "format-disk"]),
            Err(ConfigError::Usage(_))
        ));
    }

    #[test]
    fn a_link_is_an_option_or_a_bare_argument() {
        for args in [
            &["--url", "fluxer://invite/forked"][..],
            &["fluxer://invite/forked"][..],
        ] {
            assert_eq!(
                parse(args).expect("config").url.as_deref(),
                Some("fluxer://invite/forked")
            );
        }
        assert!(parse(&["FLAXATIVE://channels/@me"]).is_ok());
        assert!(matches!(
            parse(&["https://example.org"]),
            Err(ConfigError::NotALink)
        ));
        assert!(matches!(
            parse(&["--url", "fluxer://a", "fluxer://b"]),
            Err(ConfigError::TwoLinks)
        ));
        // The error does not repeat what was given.
        assert!(!ConfigError::NotALink.to_string().contains("example"));
    }

    #[test]
    fn the_second_launch_says_what_it_was_given() {
        let message = |args: &[&str], token: Option<&str>| {
            parse(args)
                .expect("config")
                .instance_message(token.map(str::to_owned))
        };
        assert_eq!(
            message(
                &["fluxer://invite/forked", "--task", "open-settings"],
                Some("t")
            ),
            InstanceMessage::OpenUrl("fluxer://invite/forked".to_owned())
        );
        assert_eq!(
            message(&["--task", "open-settings"], None),
            InstanceMessage::Task(ShellTask::OpenSettings)
        );
        assert_eq!(
            message(&[], Some("token")),
            InstanceMessage::Activate {
                token: Some(ActivationToken::new("token"))
            }
        );
        assert_eq!(
            message(&[], Some("")),
            InstanceMessage::Activate { token: None }
        );
    }

    #[test]
    fn unknown_flags_are_usage_errors() {
        assert!(matches!(
            parse(&["--no-such-flag"]),
            Err(ConfigError::Usage(_))
        ));
    }

    #[test]
    fn no_games_option() {
        assert!(!parse(&[]).expect("config").no_games);
        assert!(parse(&["--no-games"]).expect("config").no_games);
    }

    #[test]
    fn no_custom_theme_option() {
        assert!(!parse(&[]).expect("config").no_custom_theme);
        let config = parse(&["--no-custom-theme"]).expect("config");
        assert!(config.no_custom_theme);
    }

    #[test]
    fn no_overlay_option() {
        assert!(!parse(&[]).expect("config").no_overlay);
        assert!(parse(&["--no-overlay"]).expect("config").no_overlay);
    }

    #[test]
    fn input_hook_option() {
        assert_eq!(parse(&[]).expect("config").input_hook, InputHookMode::Auto);
        for mode in InputHookMode::ALL {
            assert_eq!(
                parse(&["--input-hook", mode.as_str()])
                    .expect("config")
                    .input_hook,
                mode
            );
        }
        assert!(matches!(
            parse(&["--input-hook", "portal"]),
            Err(ConfigError::Usage(_))
        ));
    }
}
