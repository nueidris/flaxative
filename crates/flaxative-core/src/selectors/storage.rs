//! The banner of a session whose local storage keeps nothing (review of #1278, F4): a failed
//! upgrade of the one-account profile, or a settings file that could not be read. The user
//! is told that changes are not saved this time; nothing on disk is lost, and the next start
//! tries again.

use crate::app::App;
use crate::shell::StorageProblem;

/// After a failed upgrade, or a released profile whose settings could not be read.
pub const UPGRADE_FAILED_NOTICE: &str = crate::product_text!("Your settings could not be read or updated, so \
nothing you change now will be saved, and if you sign in again you will have to sign in at \
the next start too. ", " will try again the next time it starts.");

/// After a settings file that could not be read.
pub const UNREADABLE_NOTICE: &str = crate::product_text!("Your settings file could not be read, so changes to \
settings and to your list of accounts won't be saved this time, and an account you add \
won't be kept. ", " will try again the next time it starts.");

/// After one account's file that could not be read.
pub const ACCOUNT_FILE_NOTICE: &str = crate::product_text!("One account's saved data could not be read, so its \
drafts and preferences won't be saved this time. Everything else is saved. ", " will \
try again the next time it starts.");

/// The banner's text while storage is read-only this session; `None` otherwise.
#[must_use]
pub fn storage_notice(app: &App) -> Option<&'static str> {
    app.machine
        .shell
        .storage_problem
        .map(|problem| match problem {
            StorageProblem::UpgradeFailed => UPGRADE_FAILED_NOTICE,
            StorageProblem::SettingsUnreadable => UNREADABLE_NOTICE,
            StorageProblem::AccountFileUnreadable => ACCOUNT_FILE_NOTICE,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::CoreConfig;
    use crate::event::CoreEvent;
    use crate::shell::ShellEvent;

    #[test]
    fn the_notice_follows_the_runtimes_report() {
        let mut app = App::new(CoreConfig::new(
            url::Url::parse("http://127.0.0.1:4567/").expect("url"),
        ));
        assert_eq!(storage_notice(&app), None);
        app.apply(CoreEvent::Shell(ShellEvent::StorageProblem(Some(
            StorageProblem::UpgradeFailed,
        ))));
        assert_eq!(storage_notice(&app), Some(UPGRADE_FAILED_NOTICE));
        app.apply(CoreEvent::Shell(ShellEvent::StorageProblem(Some(
            StorageProblem::SettingsUnreadable,
        ))));
        assert_eq!(storage_notice(&app), Some(UNREADABLE_NOTICE));
        app.apply(CoreEvent::Shell(ShellEvent::StorageProblem(Some(
            StorageProblem::AccountFileUnreadable,
        ))));
        assert_eq!(storage_notice(&app), Some(ACCOUNT_FILE_NOTICE));
        app.apply(CoreEvent::Shell(ShellEvent::StorageProblem(None)));
        assert_eq!(storage_notice(&app), None);
    }
}
