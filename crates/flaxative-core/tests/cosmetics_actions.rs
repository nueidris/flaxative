//! Member cosmetics actions, permissions and errors (Member cosmetics plan, Task 21; spec
//! §5.4, §5.6, §5.8, §6.3): saving the picker's choice in one community or everywhere, the
//! Banners tab's upload, rename and delete, the moderator reset and the blocklist; who may
//! do each; and what a refusal becomes.
//!
//! Every instance here is a local one (the devserver's address, `127.0.0.1:4567`);
//! `flaxative-core` sends nothing itself, and no effect of these tests is carried out.

use std::sync::Arc;
use std::time::Duration;

use flaxative_core::admin::guild::{EXPRESSIONS, GuildPage, GuildTab, settings_model};
use flaxative_core::admin::perms::settings_tabs;
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::cosmetics::actions::NAMEPLATE_NAME_LENGTH;
use flaxative_core::cosmetics::permissions::{
    can_block, can_edit, can_open_banners_tab, can_reset, can_upload,
};
use flaxative_core::cosmetics::{CosmeticsError, EverywhereResult, GuildNameplates, PickerOutcome};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{
    AdminAction, ApiRequest, ApiResult, App, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    UserAction,
};
use fluxer_proto::models::{
    AssetHash, EverywhereAccepted, GuildMember, Nameplate, Patch, ResetCosmetics, SetCosmetics,
    UserPartial,
};
use fluxer_proto::{GatewayEvent, LoginResponse, Permissions, Snowflake, Timestamp, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MEMBER_WITH_COSMETICS: &str =
    include_str!("../../../fixtures/cosmetics/member_with_cosmetics.json");

/// The `READY` guild.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// A community the account is not in.
const ELSEWHERE: Snowflake = Snowflake(1_533_494_601_170_563_073);
/// The logged-in user (`charlie`), who holds the `READY` guild's Moderators role.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// Another member of the guild.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// The Moderators role.
const MODERATORS: &str = "1554245932155928576";
/// A banner of another community and two of the guild's.
const PLATE_A: Snowflake = Snowflake(1_560_000_000_000_000_101);
const PLATE_B: Snowflake = Snowflake(1_560_000_000_000_000_102);
const PLATE_C: Snowflake = Snowflake(1_560_000_000_000_000_103);
/// A font of the catalogue.
const FONT: Snowflake = Snowflake(1_560_000_000_000_000_201);

/// The client's clock: 2026-11-21T19:00:00Z.
const T0: i64 = 1_795_287_600_000;

fn instance() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

/// The discovery document of the devserver's first world, with `features.member_cosmetics`
/// as `cosmetics` says.
fn well_known(cosmetics: bool) -> WellKnown {
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", "ws://127.0.0.1:4567")
        .replace("https://fluxer.forked.io", "http://127.0.0.1:4567");
    let mut document: Value = serde_json::from_str(&text).expect("well_known fixture");
    document["features"]["member_cosmetics"] = json!(cosmetics);
    serde_json::from_value(document).expect("well_known document")
}

fn dispatch(name: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, d).expect("well-formed dispatch"))
}

/// The `READY` fixture, `gateway_features` listing `member_cosmetics` when `cosmetics`.
/// With `permissions`, the guild belongs to ada and the user has exactly those through the
/// Moderators role (`@everyone` has none); without, the user owns it.
fn ready(cosmetics: bool, permissions: Option<Permissions>) -> CoreEvent {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let mut d = frame["d"].clone();
    let features: &[&str] = if cosmetics {
        &["presence_activities", "member_cosmetics"]
    } else {
        &["presence_activities"]
    };
    d["gateway_features"] = json!(features);
    if let Some(permissions) = permissions {
        let guild = &mut d["guilds"][0];
        guild["properties"]["owner_id"] = json!(ADA.0.to_string());
        for role in guild["roles"].as_array_mut().expect("roles") {
            role["permissions"] = if role["id"] == json!(MODERATORS) {
                json!(permissions.bits().to_string())
            } else {
                json!("0")
            };
        }
    }
    dispatch("READY", d)
}

/// A store after `READY`: on an instance with member cosmetics when `cosmetics`, with the
/// user's `permissions` in the guild (`None`: the owner's).
fn app(cosmetics: bool, permissions: Option<Permissions>) -> App {
    let mut app = App::new(CoreConfig::new(instance()));
    Arc::make_mut(&mut app.machine).clock =
        Clock::Fixed(Timestamp::from_unix_millis(T0).expect("timestamp"));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known(cosmetics))));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login fixture");
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    app.apply(ready(cosmetics, permissions));
    assert_eq!(app.session.user().map(|user| user.id), Some(ME));
    assert_eq!(app.cosmetics_supported(), cosmetics);
    app
}

/// The cosmetics requests among `effects`, with their effect ids.
fn sent(effects: &[Effect]) -> Vec<(EffectId, ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } if req.is_cosmetics() => Some((*id, req.clone())),
            _ => None,
        })
        .collect()
}

/// The cosmetics requests among `effects`, as their `Debug`.
fn sent_debug(effects: &[Effect]) -> Vec<String> {
    sent(effects)
        .into_iter()
        .map(|(_, req)| format!("{req:?}"))
        .collect()
}

/// The one cosmetics request of `effects`.
fn only(effects: &[Effect]) -> (EffectId, ApiRequest) {
    let mut requests = sent(effects);
    assert_eq!(requests.len(), 1, "{:?}", sent_debug(effects));
    requests.remove(0)
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn refuse(app: &mut App, id: EffectId, error: CoreError) -> Vec<Effect> {
    app.apply(CoreEvent::EffectFailed { id, error })
}

fn http(status: u16, code: &str, message: &str) -> CoreError {
    CoreError::Http {
        status,
        code: Some(code.to_owned()),
        message: message.to_owned(),
    }
}

/// The client's clock as a timestamp.
fn t0() -> Timestamp {
    Timestamp::from_unix_millis(T0).expect("timestamp")
}

/// A 429 refused at [`T0`] that asked for `seconds`.
fn limited(seconds: u64) -> CosmeticsError {
    CosmeticsError::RateLimited {
        retry_after: Some(Duration::from_secs(seconds)),
        refused_at: t0(),
    }
}

fn wear(nameplate: Snowflake) -> SetCosmetics {
    SetCosmetics {
        nameplate_id: Patch::Set(nameplate),
        name_font_id: Patch::Keep,
        personal_nameplate_id: Patch::Keep,
        flag: fluxer_proto::models::Patch::Keep,
    }
}

fn member() -> GuildMember {
    serde_json::from_str(MEMBER_WITH_COSMETICS).expect("member fixture")
}

/// A banner of the guild, uploaded by `creator`.
fn plate(id: Snowflake, creator: Snowflake) -> Nameplate {
    Nameplate {
        id,
        guild_id: Some(GUILD),
        name: format!("Banner {}", id.0 % 1000),
        asset: AssetHash::new("1f2e3d4c").expect("asset"),
        animated: false,
        user: Some(UserPartial {
            id: creator,
            username: "someone".to_owned(),
            discriminator: "0001".to_owned(),
            global_name: None,
            avatar: None,
            avatar_color: None,
            flags: 0,
            mention_flags: None,
            mention_reply_flags: None,
            tag: None,
            bot: false,
            system: false,
        }),
        worn_by: Some(0),
    }
}

/// `GUILD_NAMEPLATES_UPDATE` for the guild with `plates`.
fn list(app: &mut App, plates: &[Nameplate]) {
    app.apply(dispatch(
        "GUILD_NAMEPLATES_UPDATE",
        json!({"guild_id": GUILD.0.to_string(), "nameplates": plates}),
    ));
    assert!(app.cosmetics.guild_lists.contains_key(&GUILD));
}

fn listed(app: &App) -> Vec<Nameplate> {
    app.cosmetics
        .guild_lists
        .get(&GUILD)
        .and_then(GuildNameplates::nameplates)
        .expect("the guild's list")
        .to_vec()
}

fn image(content_type: &str, size: u64) -> FileRef {
    FileRef {
        id: 9,
        source: FileSource::Path("/home/someone/banner".into()),
        name: "banner".to_owned(),
        size,
        content_type: content_type.to_owned(),
    }
}

#[test]
fn save_cosmetics_puts_the_choice() {
    let mut app = app(true, None);
    let effects = user(
        &mut app,
        UserAction::SaveCosmetics {
            guild: GUILD,
            choice: wear(PLATE_A),
        },
    );
    let (save, req) = only(&effects);
    assert!(
        matches!(req, ApiRequest::SetMemberCosmetics { guild_id, choice } if guild_id == GUILD && choice == wear(PLATE_A)),
        "{req:?}"
    );
    assert!(app.cosmetics.picker_saving());
    assert_eq!(app.cosmetics.picker, PickerOutcome::default());

    app.apply(CoreEvent::Api(ApiResult::MemberCosmeticsSaved {
        id: save,
        guild_id: GUILD,
        member: Box::new(member()),
    }));
    assert!(!app.cosmetics.picker_saving());
    assert_eq!(
        app.cosmetics.picker,
        PickerOutcome {
            saved: true,
            error: None,
            flag_refused: false,
        }
    );

    // A community the account is not in, or a choice that changes nothing: nothing.
    let elsewhere = user(
        &mut app,
        UserAction::SaveCosmetics {
            guild: ELSEWHERE,
            choice: wear(PLATE_A),
        },
    );
    let nothing = user(
        &mut app,
        UserAction::SaveCosmetics {
            guild: GUILD,
            choice: SetCosmetics::default(),
        },
    );
    assert_eq!(sent_debug(&elsewhere), Vec::<String>::new());
    assert_eq!(sent_debug(&nothing), Vec::<String>::new());
}

#[test]
fn everywhere_puts_the_choice() {
    let mut app = app(true, Some(Permissions::empty()));
    let choice = SetCosmetics {
        nameplate_id: Patch::Clear,
        name_font_id: Patch::Set(FONT),
        personal_nameplate_id: Patch::Keep,
        flag: fluxer_proto::models::Patch::Keep,
    };
    let (_, req) = only(&user(&mut app, UserAction::CosmeticsEverywhere(choice)));
    assert!(
        matches!(req, ApiRequest::SetCosmeticsEverywhere(sent) if sent == choice),
        "{req:?}"
    );
    assert!(app.cosmetics.picker_saving());
}

#[test]
fn upload_posts_the_banner() {
    let mut app = app(true, Some(Permissions::CREATE_EXPRESSIONS));
    list(&mut app, &[]);
    let file = image("image/png", 300_000);
    let (upload, req) = only(&user(
        &mut app,
        UserAction::UploadNameplate {
            guild: GUILD,
            name: "  Harbour lights ".to_owned(),
            file: file.clone(),
        },
    ));
    assert!(
        matches!(&req, ApiRequest::CreateNameplate { guild_id, name, image } if *guild_id == GUILD && name == "Harbour lights" && *image == file),
        "{req:?}"
    );
    assert!(app.cosmetics.banners_busy(GUILD));
    let created = plate(PLATE_B, ME);
    app.apply(CoreEvent::Api(ApiResult::NameplateCreated {
        id: upload,
        guild_id: GUILD,
        nameplate: Box::new(created.clone()),
    }));
    assert!(!app.cosmetics.banners_busy(GUILD));
    assert_eq!(listed(&app), vec![created], "the loaded list shows it");

    // Checked before anything is sent: the name, the format, the size.
    for (name, file, error) in [
        (
            "H",
            image("image/png", 1_000),
            NAMEPLATE_NAME_LENGTH.to_owned(),
        ),
        (
            "A name that is longer than thirty-two",
            image("image/png", 1_000),
            NAMEPLATE_NAME_LENGTH.to_owned(),
        ),
        (
            "Vector",
            image("image/svg+xml", 1_000),
            "That image is invalid. Try another one.".to_owned(),
        ),
        (
            "Avif",
            image("image/avif", 1_000),
            "That image is invalid. Try another one.".to_owned(),
        ),
        (
            "Huge",
            image("image/gif", 4 * 1024 * 1024 + 1),
            "Banner file is too large. Choose a file smaller than 4MB.".to_owned(),
        ),
    ] {
        let effects = user(
            &mut app,
            UserAction::UploadNameplate {
                guild: GUILD,
                name: name.to_owned(),
                file,
            },
        );
        assert_eq!(sent_debug(&effects), Vec::<String>::new(), "{name}");
        assert_eq!(
            app.cosmetics.banners_error(GUILD).cloned(),
            Some(CosmeticsError::Other(error)),
            "{name}"
        );
    }

    // A refusal by the server is kept for the tab.
    let (id, _) = only(&user(
        &mut app,
        UserAction::UploadNameplate {
            guild: GUILD,
            name: "Twenty-first".to_owned(),
            file: image("image/webp", 1_000),
        },
    ));
    assert_eq!(
        app.cosmetics.banners_error(GUILD).cloned(),
        None,
        "a new upload clears it"
    );
    refuse(
        &mut app,
        id,
        http(
            400,
            "MAX_GUILD_NAMEPLATES",
            "Maximum number of banners reached (20)",
        ),
    );
    assert_eq!(
        app.cosmetics.banners_error(GUILD).cloned(),
        Some(CosmeticsError::Other(
            "Maximum number of banners reached (20)".to_owned()
        ))
    );

    // Without CREATE_EXPRESSIONS, nothing.
    let mut member = self::app(true, Some(Permissions::MANAGE_GUILD));
    let effects = user(
        &mut member,
        UserAction::UploadNameplate {
            guild: GUILD,
            name: "Harbour".to_owned(),
            file: image("image/png", 1_000),
        },
    );
    assert_eq!(sent_debug(&effects), Vec::<String>::new());
}

#[test]
fn rename_patches_the_banner() {
    let mut app = app(true, Some(Permissions::CREATE_EXPRESSIONS));
    list(&mut app, &[plate(PLATE_B, ME), plate(PLATE_C, ADA)]);
    let (rename, req) = only(&user(
        &mut app,
        UserAction::RenameNameplate {
            guild: GUILD,
            id: PLATE_B,
            name: "Fireflies".to_owned(),
        },
    ));
    assert!(
        matches!(&req, ApiRequest::RenameNameplate { guild_id, nameplate_id, name } if *guild_id == GUILD && *nameplate_id == PLATE_B && name == "Fireflies"),
        "{req:?}"
    );
    let mut renamed = plate(PLATE_B, ME);
    renamed.name = "Fireflies".to_owned();
    app.apply(CoreEvent::Api(ApiResult::NameplateRenamed {
        id: rename,
        guild_id: GUILD,
        nameplate: Box::new(renamed.clone()),
    }));
    assert_eq!(listed(&app)[0], renamed);

    // Another member's banner needs MANAGE_EXPRESSIONS; a bad name is refused here.
    let others = user(
        &mut app,
        UserAction::RenameNameplate {
            guild: GUILD,
            id: PLATE_C,
            name: "Mine now".to_owned(),
        },
    );
    assert_eq!(sent_debug(&others), Vec::<String>::new());
    let short = user(
        &mut app,
        UserAction::RenameNameplate {
            guild: GUILD,
            id: PLATE_B,
            name: " x ".to_owned(),
        },
    );
    assert_eq!(sent_debug(&short), Vec::<String>::new());
    assert_eq!(
        app.cosmetics.banners_error(GUILD).cloned(),
        Some(CosmeticsError::Other(NAMEPLATE_NAME_LENGTH.to_owned()))
    );
}

#[test]
fn delete_deletes_the_banner() {
    let mut app = app(true, Some(Permissions::MANAGE_EXPRESSIONS));
    list(&mut app, &[plate(PLATE_B, ME), plate(PLATE_C, ADA)]);
    let (delete, req) = only(&user(
        &mut app,
        UserAction::DeleteNameplate {
            guild: GUILD,
            id: PLATE_C,
        },
    ));
    assert!(
        matches!(req, ApiRequest::DeleteNameplate { guild_id, nameplate_id } if guild_id == GUILD && nameplate_id == PLATE_C),
        "{req:?}"
    );
    app.apply(CoreEvent::Api(ApiResult::NameplateDeleted {
        id: delete,
        guild_id: GUILD,
        nameplate_id: PLATE_C,
    }));
    assert_eq!(listed(&app), vec![plate(PLATE_B, ME)]);

    // A banner not listed (yet): MANAGE_EXPRESSIONS is enough, CREATE_EXPRESSIONS is not,
    // since its creator is not known.
    let unlisted = user(
        &mut app,
        UserAction::DeleteNameplate {
            guild: GUILD,
            id: PLATE_A,
        },
    );
    assert_eq!(sent(&unlisted).len(), 1);
    let mut creator = self::app(true, Some(Permissions::CREATE_EXPRESSIONS));
    let effects = user(
        &mut creator,
        UserAction::DeleteNameplate {
            guild: GUILD,
            id: PLATE_A,
        },
    );
    assert_eq!(sent_debug(&effects), Vec::<String>::new());
}

#[test]
fn reset_deletes_the_member_cosmetics() {
    let mut app = app(true, Some(Permissions::MANAGE_NICKNAMES));
    let (id, req) = only(&user(
        &mut app,
        UserAction::ResetMemberCosmetics {
            guild: GUILD,
            user: ADA,
        },
    ));
    assert!(
        matches!(req, ApiRequest::ResetMemberCosmetics { guild_id, user_id, reset } if guild_id == GUILD && user_id == ADA && reset == ResetCosmetics { nameplate: true, name_font: true, personal_nameplate: false, flag: false }),
        "{req:?}"
    );
    refuse(
        &mut app,
        id,
        http(403, "MISSING_PERMISSIONS", "Missing permissions"),
    );
    assert_eq!(
        app.cosmetics.moderation_error(GUILD).cloned(),
        Some(CosmeticsError::Other("Missing permissions".to_owned()))
    );

    let mut member = self::app(true, Some(Permissions::MANAGE_GUILD));
    let effects = user(
        &mut member,
        UserAction::ResetMemberCosmetics {
            guild: GUILD,
            user: ADA,
        },
    );
    assert_eq!(sent_debug(&effects), Vec::<String>::new());
}

#[test]
fn set_blocklist_puts_it() {
    let mut app = app(true, Some(Permissions::MANAGE_GUILD));
    let (save, req) = only(&user(
        &mut app,
        UserAction::SetNameplateBlocklist {
            guild: GUILD,
            ids: vec![PLATE_A, PLATE_B, PLATE_A],
        },
    ));
    assert!(
        matches!(&req, ApiRequest::SetNameplateBlocklist { guild_id, nameplate_ids } if *guild_id == GUILD && *nameplate_ids == vec![PLATE_A, PLATE_B]),
        "{req:?}"
    );
    app.apply(CoreEvent::Api(ApiResult::NameplateBlocklistSaved {
        id: save,
        guild_id: GUILD,
        nameplate_ids: vec![PLATE_A, PLATE_B],
    }));
    assert_eq!(
        app.cosmetics.blocklists.get(&GUILD),
        Some(&vec![PLATE_A, PLATE_B])
    );

    let mut member = self::app(true, Some(Permissions::MANAGE_EXPRESSIONS));
    let effects = user(
        &mut member,
        UserAction::SetNameplateBlocklist {
            guild: GUILD,
            ids: vec![PLATE_A],
        },
    );
    assert_eq!(sent_debug(&effects), Vec::<String>::new());
}

#[test]
fn block_here_appends_to_the_blocklist_and_puts_it() {
    let mut app = app(true, Some(Permissions::MANAGE_GUILD));
    // Not known yet: it is fetched first, then saved with the banner added.
    let (fetch, req) = only(&user(
        &mut app,
        UserAction::BlockNameplateHere {
            guild: GUILD,
            nameplate: PLATE_B,
        },
    ));
    assert!(
        matches!(req, ApiRequest::NameplateBlocklist(guild) if guild == GUILD),
        "{req:?}"
    );
    // A second block while the list is on its way waits for it too, without a second fetch.
    let again = user(
        &mut app,
        UserAction::BlockNameplateHere {
            guild: GUILD,
            nameplate: PLATE_C,
        },
    );
    assert_eq!(sent_debug(&again), Vec::<String>::new());
    let effects = app.apply(CoreEvent::Api(ApiResult::NameplateBlocklist {
        id: fetch,
        guild_id: GUILD,
        nameplate_ids: vec![PLATE_A],
    }));
    let (_, req) = only(&effects);
    assert!(
        matches!(&req, ApiRequest::SetNameplateBlocklist { guild_id, nameplate_ids } if *guild_id == GUILD && *nameplate_ids == vec![PLATE_A, PLATE_B, PLATE_C]),
        "{req:?}"
    );
    let _ = fetch;

    // Known (as last sent): saved at once with the banner added; one already blocked sends
    // nothing.
    let more = Snowflake(PLATE_C.0 + 1);
    let (_, req) = only(&user(
        &mut app,
        UserAction::BlockNameplateHere {
            guild: GUILD,
            nameplate: more,
        },
    ));
    assert!(
        matches!(&req, ApiRequest::SetNameplateBlocklist { nameplate_ids, .. } if *nameplate_ids == vec![PLATE_A, PLATE_B, PLATE_C, more]),
        "{req:?}"
    );
    let known = user(
        &mut app,
        UserAction::BlockNameplateHere {
            guild: GUILD,
            nameplate: PLATE_A,
        },
    );
    assert_eq!(sent_debug(&known), Vec::<String>::new());

    // Community settings fetch the list for "Banners from other communities".
    let mut fresh = self::app(true, Some(Permissions::MANAGE_GUILD));
    let effects = user(
        &mut fresh,
        UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: None,
        }),
    );
    assert_eq!(
        sent_debug(&effects),
        vec![format!("{:?}", ApiRequest::NameplateBlocklist(GUILD))]
    );

    // A failed fetch drops the waiting block and says why.
    let mut failing = self::app(true, Some(Permissions::MANAGE_GUILD));
    let (fetch, _) = only(&user(
        &mut failing,
        UserAction::BlockNameplateHere {
            guild: GUILD,
            nameplate: PLATE_B,
        },
    ));
    let effects = refuse(
        &mut failing,
        fetch,
        CoreError::RateLimited {
            retry_after: Duration::from_secs(3),
        },
    );
    assert_eq!(sent_debug(&effects), Vec::<String>::new());
    assert_eq!(
        failing.cosmetics.moderation_error(GUILD).cloned(),
        Some(limited(3))
    );

    // Without MANAGE_GUILD, nothing.
    let mut member = self::app(true, Some(Permissions::MANAGE_NICKNAMES));
    let effects = user(
        &mut member,
        UserAction::BlockNameplateHere {
            guild: GUILD,
            nameplate: PLATE_B,
        },
    );
    assert_eq!(sent_debug(&effects), Vec::<String>::new());
}

/// The blocklist community settings fetched: `[A, B]`.
fn blocklist_known(app: &mut App) {
    let (fetch, req) = only(&user(
        app,
        UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: None,
        }),
    ));
    assert!(matches!(req, ApiRequest::NameplateBlocklist(_)), "{req:?}");
    let effects = app.apply(CoreEvent::Api(ApiResult::NameplateBlocklist {
        id: fetch,
        guild_id: GUILD,
        nameplate_ids: vec![PLATE_A, PLATE_B],
    }));
    assert_eq!(sent_debug(&effects), Vec::<String>::new());
}

fn block(app: &mut App, nameplate: Snowflake) -> (EffectId, ApiRequest) {
    only(&user(
        app,
        UserAction::BlockNameplateHere {
            guild: GUILD,
            nameplate,
        },
    ))
}

fn saves(req: &ApiRequest, ids: &[Snowflake]) -> bool {
    matches!(req, ApiRequest::SetNameplateBlocklist { guild_id, nameplate_ids } if *guild_id == GUILD && nameplate_ids == ids)
}

#[test]
fn failed_blocklist_save_keeps_the_last_heard_list() {
    let mut app = app(true, Some(Permissions::MANAGE_GUILD));
    blocklist_known(&mut app);
    let (save, req) = block(&mut app, PLATE_C);
    assert!(saves(&req, &[PLATE_A, PLATE_B, PLATE_C]), "{req:?}");
    // Not taken yet: the list shown is the one the server last sent.
    assert_eq!(
        app.cosmetics.blocklists.get(&GUILD),
        Some(&vec![PLATE_A, PLATE_B])
    );
    refuse(
        &mut app,
        save,
        CoreError::RateLimited {
            retry_after: Duration::from_secs(3),
        },
    );
    assert_eq!(
        app.cosmetics.moderation_error(GUILD).cloned(),
        Some(limited(3))
    );
    assert_eq!(
        app.cosmetics.blocklists.get(&GUILD),
        Some(&vec![PLATE_A, PLATE_B])
    );
    // The next block builds on that list, without fetching it again.
    let more = Snowflake(PLATE_C.0 + 1);
    let (second, req) = block(&mut app, more);
    assert!(saves(&req, &[PLATE_A, PLATE_B, more]), "{req:?}");
    app.apply(CoreEvent::Api(ApiResult::NameplateBlocklistSaved {
        id: second,
        guild_id: GUILD,
        nameplate_ids: vec![PLATE_A, PLATE_B, more],
    }));
    assert_eq!(
        app.cosmetics.blocklists.get(&GUILD),
        Some(&vec![PLATE_A, PLATE_B, more])
    );
}

#[test]
fn block_while_a_save_is_pending_is_not_lost() {
    // Two saves on their way; the first fails, the second is still pending: a third block
    // adds to what the second sent.
    let mut app = app(true, Some(Permissions::MANAGE_GUILD));
    blocklist_known(&mut app);
    let (first, req) = block(&mut app, PLATE_C);
    assert!(saves(&req, &[PLATE_A, PLATE_B, PLATE_C]), "{req:?}");
    let x = Snowflake(PLATE_C.0 + 1);
    let (_, req) = block(&mut app, x);
    assert!(saves(&req, &[PLATE_A, PLATE_B, PLATE_C, x]), "{req:?}");
    refuse(&mut app, first, http(400, "INVALID_FORM_BODY", "Too many"));
    let z = Snowflake(PLATE_C.0 + 2);
    let (_, req) = block(&mut app, z);
    assert!(saves(&req, &[PLATE_A, PLATE_B, PLATE_C, x, z]), "{req:?}");

    // A reconnect while a save is pending: the next block still adds to what was sent.
    let mut app = self::app(true, Some(Permissions::MANAGE_GUILD));
    blocklist_known(&mut app);
    let (_, req) = block(&mut app, PLATE_C);
    assert!(saves(&req, &[PLATE_A, PLATE_B, PLATE_C]), "{req:?}");
    app.apply(ready(true, Some(Permissions::MANAGE_GUILD)));
    let (_, req) = block(&mut app, x);
    assert!(saves(&req, &[PLATE_A, PLATE_B, PLATE_C, x]), "{req:?}");

    // A whole list sent while a block waits for the fetch replaces it; the next block adds
    // to that list, and the fetch's later answer sends nothing older.
    let mut app = self::app(true, Some(Permissions::MANAGE_GUILD));
    let (fetch, req) = block(&mut app, z);
    assert!(matches!(req, ApiRequest::NameplateBlocklist(_)), "{req:?}");
    let (_, req) = only(&user(
        &mut app,
        UserAction::SetNameplateBlocklist {
            guild: GUILD,
            ids: vec![PLATE_A],
        },
    ));
    assert!(saves(&req, &[PLATE_A]), "{req:?}");
    let (_, req) = block(&mut app, PLATE_C);
    assert!(saves(&req, &[PLATE_A, PLATE_C]), "{req:?}");
    let effects = app.apply(CoreEvent::Api(ApiResult::NameplateBlocklist {
        id: fetch,
        guild_id: GUILD,
        nameplate_ids: vec![PLATE_B],
    }));
    assert_eq!(sent_debug(&effects), Vec::<String>::new());
}

/// Every action of this task, on the guild, with a value that would be sent.
fn every_action() -> Vec<UserAction> {
    vec![
        UserAction::SaveCosmetics {
            guild: GUILD,
            choice: wear(PLATE_A),
        },
        UserAction::CosmeticsEverywhere(wear(PLATE_A)),
        UserAction::UploadNameplate {
            guild: GUILD,
            name: "Harbour".to_owned(),
            file: image("image/png", 1_000),
        },
        UserAction::RenameNameplate {
            guild: GUILD,
            id: PLATE_B,
            name: "Fireflies".to_owned(),
        },
        UserAction::DeleteNameplate {
            guild: GUILD,
            id: PLATE_B,
        },
        UserAction::ResetMemberCosmetics {
            guild: GUILD,
            user: ADA,
        },
        UserAction::BlockNameplateHere {
            guild: GUILD,
            nameplate: PLATE_A,
        },
        UserAction::SetNameplateBlocklist {
            guild: GUILD,
            ids: vec![PLATE_A],
        },
    ]
}

#[test]
fn no_action_sends_anything_when_unsupported() {
    // The owner, who may do everything, on a server without member cosmetics.
    let unsupported = app(false, None);
    let supported = app(true, None);
    for action in every_action() {
        let mut copy = unsupported.clone();
        let effects = copy.apply(CoreEvent::User(action.clone()));
        assert_eq!(sent_debug(&effects), Vec::<String>::new(), "{action:?}");
        assert_eq!(
            copy.cosmetics,
            flaxative_core::cosmetics::Cosmetics::default(),
            "{action:?}"
        );
        // And each does send with the capability.
        let mut copy = supported.clone();
        let effects = copy.apply(CoreEvent::User(action.clone()));
        assert_eq!(sent(&effects).len(), 1, "{action:?}");
    }
}

#[test]
fn permissions_match_spec() {
    let mine = plate(PLATE_B, ME);
    let theirs = plate(PLATE_C, ADA);
    let mut instance = plate(PLATE_A, ADA);
    instance.guild_id = None;
    let mut foreign = plate(PLATE_A, ME);
    foreign.guild_id = Some(ELSEWHERE);

    // (permissions, upload, edit mine, edit theirs, reset, block)
    let cases = [
        (Permissions::empty(), false, false, false, false, false),
        (
            Permissions::CREATE_EXPRESSIONS,
            true,
            true,
            false,
            false,
            false,
        ),
        // As the fork's `checkModifyExpressionPermission`: the creator needs exactly
        // CREATE_EXPRESSIONS, anyone else MANAGE_EXPRESSIONS.
        (
            Permissions::MANAGE_EXPRESSIONS,
            false,
            false,
            true,
            false,
            false,
        ),
        (
            Permissions::MANAGE_NICKNAMES,
            false,
            false,
            false,
            true,
            false,
        ),
        (Permissions::MANAGE_GUILD, false, false, false, false, true),
        (Permissions::ADMINISTRATOR, true, true, true, true, true),
    ];
    for (permissions, upload, edit_mine, edit_theirs, reset, block) in cases {
        let app = app(true, Some(permissions));
        assert_eq!(
            can_upload(&app, GUILD),
            upload,
            "upload with {permissions:?}"
        );
        assert_eq!(
            can_edit(&app, GUILD, &mine),
            edit_mine,
            "own with {permissions:?}"
        );
        assert_eq!(
            can_edit(&app, GUILD, &theirs),
            edit_theirs,
            "others' with {permissions:?}"
        );
        assert_eq!(can_reset(&app, GUILD), reset, "reset with {permissions:?}");
        assert_eq!(can_block(&app, GUILD), block, "block with {permissions:?}");
        // An instance banner or another community's is never edited here.
        assert!(!can_edit(&app, GUILD, &instance));
        assert!(!can_edit(&app, GUILD, &foreign));
        // A community the account is not in: nothing.
        assert!(!can_upload(&app, ELSEWHERE) && !can_reset(&app, ELSEWHERE));
    }
    // The owner may do everything, but not without the capability.
    let owner = app(true, None);
    assert!(can_upload(&owner, GUILD) && can_reset(&owner, GUILD) && can_block(&owner, GUILD));
    assert!(can_edit(&owner, GUILD, &theirs));
    // The creator with MANAGE_EXPRESSIONS alone: nothing is sent for their own banner.
    let mut manager = app(true, Some(Permissions::MANAGE_EXPRESSIONS));
    list(&mut manager, &[mine.clone(), theirs.clone()]);
    for action in [
        UserAction::RenameNameplate {
            guild: GUILD,
            id: PLATE_B,
            name: "Fireflies".to_owned(),
        },
        UserAction::DeleteNameplate {
            guild: GUILD,
            id: PLATE_B,
        },
    ] {
        let effects = user(&mut manager, action.clone());
        assert_eq!(sent_debug(&effects), Vec::<String>::new(), "{action:?}");
    }
    let effects = user(
        &mut manager,
        UserAction::DeleteNameplate {
            guild: GUILD,
            id: PLATE_C,
        },
    );
    assert_eq!(sent(&effects).len(), 1, "another member's banner");
    let unsupported = app(false, None);
    assert!(!can_upload(&unsupported, GUILD));
    assert!(!can_edit(&unsupported, GUILD, &mine));
    assert!(!can_reset(&unsupported, GUILD));
    assert!(!can_block(&unsupported, GUILD));
}

#[test]
fn blocked_save_says_the_community_blocks_it() {
    let mut app = app(true, None);
    let (id, _) = only(&user(
        &mut app,
        UserAction::SaveCosmetics {
            guild: GUILD,
            choice: wear(PLATE_A),
        },
    ));
    refuse(
        &mut app,
        id,
        http(
            403,
            "NAMEPLATE_BLOCKED_IN_GUILD",
            "This banner is blocked in this community",
        ),
    );
    assert!(!app.cosmetics.picker_saving());
    assert_eq!(
        app.cosmetics.picker,
        PickerOutcome {
            saved: false,
            error: Some(CosmeticsError::Blocked),
            flag_refused: false,
        }
    );

    // The other refusals.
    for (error, expected) in [
        (
            http(404, "UNKNOWN_NAMEPLATE", "Unknown nameplate"),
            CosmeticsError::Unknown,
        ),
        (
            http(404, "UNKNOWN_COSMETIC_FONT", "Unknown font"),
            CosmeticsError::Unknown,
        ),
        (
            CoreError::RateLimited {
                retry_after: Duration::from_secs(30),
            },
            limited(30),
        ),
        (
            http(403, "MISSING_PERMISSIONS", "Missing permissions"),
            CosmeticsError::Other("Missing permissions".to_owned()),
        ),
        (
            CoreError::Network("connection refused".to_owned()),
            CosmeticsError::Other("An unexpected error occurred. Try again.".to_owned()),
        ),
    ] {
        assert_eq!(
            CosmeticsError::from_failure(&error, t0()),
            expected,
            "{error:?}"
        );
    }

    // "Use in all communities" reports into the same outcome.
    let (id, _) = only(&user(
        &mut app,
        UserAction::CosmeticsEverywhere(wear(PLATE_A)),
    ));
    assert_eq!(app.cosmetics.picker, PickerOutcome::default(), "cleared");
    refuse(
        &mut app,
        id,
        http(404, "UNKNOWN_NAMEPLATE", "Unknown nameplate"),
    );
    assert_eq!(app.cosmetics.picker.error, Some(CosmeticsError::Unknown));
    assert_eq!(app.cosmetics.everywhere, None);
}

#[test]
fn everywhere_reports_applied_and_skipped() {
    let mut app = app(true, None);
    let (id, _) = only(&user(
        &mut app,
        UserAction::CosmeticsEverywhere(wear(PLATE_A)),
    ));
    app.apply(CoreEvent::Api(ApiResult::CosmeticsEverywhere {
        id,
        accepted: EverywhereAccepted {
            guild_count: 5,
            skipped_count: 2,
            hidden_count: 0,
        },
    }));
    assert_eq!(
        app.cosmetics.everywhere,
        Some(EverywhereResult {
            applied: 5,
            skipped: 2,
            hidden: 0,
        })
    );
    assert_eq!(
        app.cosmetics.picker,
        PickerOutcome {
            saved: true,
            error: None,
            flag_refused: false,
        }
    );
    assert!(!app.cosmetics.picker_saving());

    // The next one starts over.
    only(&user(
        &mut app,
        UserAction::CosmeticsEverywhere(wear(PLATE_B)),
    ));
    assert_eq!(app.cosmetics.everywhere, None);
}

#[test]
fn banners_tab_needs_create_or_manage_expressions_and_capability() {
    for (cosmetics, permissions, shown) in [
        (true, Some(Permissions::CREATE_EXPRESSIONS), true),
        (true, Some(Permissions::MANAGE_EXPRESSIONS), true),
        (true, Some(Permissions::MANAGE_GUILD), false),
        (true, Some(Permissions::empty()), false),
        (true, None, true),
        (false, None, false),
        (false, Some(Permissions::MANAGE_EXPRESSIONS), false),
    ] {
        let app = app(cosmetics, permissions);
        let tabs = settings_tabs(&app, GUILD);
        assert_eq!(
            tabs.contains(&GuildTab::Banners),
            shown,
            "cosmetics {cosmetics}, {permissions:?}: {tabs:?}"
        );
        assert_eq!(can_open_banners_tab(&app, GUILD), shown);
    }

    // After Moderation, in the "Expressions" group, before the "People" rows.
    let mut owner = app(true, None);
    assert_eq!(
        settings_tabs(&owner, GUILD),
        vec![
            GuildTab::Overview,
            GuildTab::Roles,
            GuildTab::Moderation,
            GuildTab::Soundboard,
            GuildTab::Banners,
            GuildTab::Members,
            GuildTab::Invites,
            GuildTab::Bans,
        ]
    );
    assert_eq!(GuildTab::Banners.label(), "Banners");
    assert_eq!(GuildTab::Banners.group(), Some(EXPRESSIONS));
    owner.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Banners),
        },
    )));
    let model = settings_model(&owner).expect("community settings are open");
    assert_eq!(model.tab, GuildTab::Banners);
    assert!(matches!(model.page, GuildPage::Banners));
    assert!(
        model
            .nav
            .iter()
            .any(|group| group.label == Some(EXPRESSIONS)
                && group.tabs == vec![GuildTab::Soundboard, GuildTab::Banners])
    );

    // Opening it without the permission lands on the first tab allowed.
    let mut moderator = app(true, Some(Permissions::MANAGE_GUILD));
    moderator.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Banners),
        },
    )));
    assert_eq!(
        settings_model(&moderator).map(|model| model.tab),
        Some(GuildTab::Overview)
    );
}

#[test]
fn blocklist_answer_then_failure_free_their_own_saves() {
    // Two saves on their way; the second is answered first, then the first fails. The
    // failure is reported, and with nothing left on its way the next "Remove" and block
    // build on the list the server holds: a failed "Remove" never unblocks anything.
    let mut app = app(true, Some(Permissions::MANAGE_GUILD));
    blocklist_known(&mut app);
    let (first, req) = block(&mut app, PLATE_C);
    assert!(saves(&req, &[PLATE_A, PLATE_B, PLATE_C]), "{req:?}");
    let x = Snowflake(PLATE_C.0 + 1);
    let (second, req) = block(&mut app, x);
    assert!(saves(&req, &[PLATE_A, PLATE_B, PLATE_C, x]), "{req:?}");
    app.apply(CoreEvent::Api(ApiResult::NameplateBlocklistSaved {
        id: second,
        guild_id: GUILD,
        nameplate_ids: vec![PLATE_A, PLATE_B, PLATE_C, x],
    }));
    refuse(&mut app, first, http(400, "INVALID_FORM_BODY", "Too many"));
    assert_eq!(
        app.cosmetics.moderation_error(GUILD).cloned(),
        Some(CosmeticsError::Other("Too many".to_owned())),
        "the first save's failure is not lost"
    );
    let heard = vec![PLATE_A, PLATE_B, PLATE_C, x];
    assert_eq!(app.cosmetics.blocklists.get(&GUILD), Some(&heard));
    assert_eq!(app.cosmetics.blocklist_base(GUILD), Some(&heard));

    // "Remove" x fails: x stays blocked, and the next block keeps it.
    let (remove, req) = only(&user(
        &mut app,
        UserAction::SetNameplateBlocklist {
            guild: GUILD,
            ids: vec![PLATE_A, PLATE_B, PLATE_C],
        },
    ));
    assert!(saves(&req, &[PLATE_A, PLATE_B, PLATE_C]), "{req:?}");
    refuse(
        &mut app,
        remove,
        CoreError::RateLimited {
            retry_after: Duration::from_secs(3),
        },
    );
    assert_eq!(app.cosmetics.blocklist_base(GUILD), Some(&heard));
    let z = Snowflake(PLATE_C.0 + 2);
    let (_, req) = block(&mut app, z);
    assert!(saves(&req, &[PLATE_A, PLATE_B, PLATE_C, x, z]), "{req:?}");
}

#[test]
fn reset_answer_then_failure_free_their_own_resets() {
    // Two resets from the member menu in one community, answered out of order: the
    // failure of the first is still reported.
    let mut app = app(true, Some(Permissions::MANAGE_NICKNAMES));
    let other = Snowflake(ADA.0 + 1);
    let (first, _) = only(&user(
        &mut app,
        UserAction::ResetMemberCosmetics {
            guild: GUILD,
            user: ADA,
        },
    ));
    let (second, _) = only(&user(
        &mut app,
        UserAction::ResetMemberCosmetics {
            guild: GUILD,
            user: other,
        },
    ));
    app.apply(CoreEvent::Api(ApiResult::MemberCosmeticsReset {
        id: second,
        guild_id: GUILD,
        user_id: other,
    }));
    refuse(
        &mut app,
        first,
        http(403, "MISSING_PERMISSIONS", "Missing permissions"),
    );
    assert_eq!(
        app.cosmetics.moderation_error(GUILD).cloned(),
        Some(CosmeticsError::Other("Missing permissions".to_owned()))
    );

    // The same member twice: the second answer frees the second, the first's failure
    // still shows.
    let mut app = self::app(true, Some(Permissions::MANAGE_NICKNAMES));
    let reset = || UserAction::ResetMemberCosmetics {
        guild: GUILD,
        user: ADA,
    };
    let (first, _) = only(&user(&mut app, reset()));
    let (second, _) = only(&user(&mut app, reset()));
    app.apply(CoreEvent::Api(ApiResult::MemberCosmeticsReset {
        id: second,
        guild_id: GUILD,
        user_id: ADA,
    }));
    refuse(&mut app, first, http(400, "BAD", "Refused"));
    assert_eq!(
        app.cosmetics.moderation_error(GUILD).cloned(),
        Some(CosmeticsError::Other("Refused".to_owned()))
    );
}

#[test]
fn upload_and_rename_counters_survive_a_capability_drop() {
    // The Banners tab compares the counter it noted at "Upload" with later snapshots: a
    // READY that takes the capability away, then one that gives it back, must not send the
    // counters back to a value the tab has already seen.
    let mut app = app(true, Some(Permissions::CREATE_EXPRESSIONS));
    list(&mut app, &[plate(PLATE_B, ME)]);
    user(
        &mut app,
        UserAction::UploadNameplate {
            guild: GUILD,
            name: "Harbour".to_owned(),
            file: image("image/png", 1_000),
        },
    );
    user(
        &mut app,
        UserAction::RenameNameplate {
            guild: GUILD,
            id: PLATE_B,
            name: "Fireflies".to_owned(),
        },
    );
    assert_eq!(
        (
            app.cosmetics.banner_uploads(),
            app.cosmetics.banner_renames()
        ),
        (1, 1)
    );
    app.apply(ready(false, Some(Permissions::CREATE_EXPRESSIONS)));
    assert!(!app.cosmetics_supported());
    assert_eq!(
        (
            app.cosmetics.banner_uploads(),
            app.cosmetics.banner_renames()
        ),
        (1, 1),
        "kept while the capability is gone"
    );
    assert!(app.cosmetics.guild_lists.is_empty(), "everything else goes");
    app.apply(ready(true, Some(Permissions::CREATE_EXPRESSIONS)));
    user(
        &mut app,
        UserAction::UploadNameplate {
            guild: GUILD,
            name: "Harbour".to_owned(),
            file: image("image/png", 1_000),
        },
    );
    assert_eq!(app.cosmetics.banner_uploads(), 2);
}

#[test]
fn refusals_are_kept_by_community_and_dismissed() {
    // The owner: a refused upload and a failed reset in the guild show for the guild only;
    // dismissing another community's leaves them, dismissing the guild's clears both, and
    // opening the guild's settings or selecting one of their tabs clears them too.
    let mut app = app(true, None);
    let too_large = |app: &mut App| {
        user(
            app,
            UserAction::UploadNameplate {
                guild: GUILD,
                name: "Huge".to_owned(),
                file: image("image/gif", 64 * 1024 * 1024),
            },
        );
        assert!(app.cosmetics.banners_error(GUILD).is_some());
    };
    too_large(&mut app);
    let (reset, _) = only(&user(
        &mut app,
        UserAction::ResetMemberCosmetics {
            guild: GUILD,
            user: ADA,
        },
    ));
    refuse(
        &mut app,
        reset,
        CoreError::RateLimited {
            retry_after: Duration::from_secs(3),
        },
    );
    assert_eq!(app.cosmetics.moderation_error(GUILD), Some(&limited(3)));
    assert_eq!(app.cosmetics.banners_error(ELSEWHERE), None);
    assert_eq!(app.cosmetics.moderation_error(ELSEWHERE), None);

    // Another community's settings, or dismissing its errors: the guild's stay.
    user(
        &mut app,
        UserAction::DismissCosmeticsErrors { guild: ELSEWHERE },
    );
    user(
        &mut app,
        UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: ELSEWHERE,
            tab: None,
        }),
    );
    assert!(app.cosmetics.banners_error(GUILD).is_some());
    assert!(app.cosmetics.moderation_error(GUILD).is_some());
    // The upload form's Cancel: both go.
    let effects = user(
        &mut app,
        UserAction::DismissCosmeticsErrors { guild: GUILD },
    );
    assert_eq!(sent_debug(&effects), Vec::<String>::new());
    assert_eq!(app.cosmetics.banners_error(GUILD), None);
    assert_eq!(app.cosmetics.moderation_error(GUILD), None);

    // The tab opening.
    too_large(&mut app);
    user(
        &mut app,
        UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Banners),
        }),
    );
    assert_eq!(app.cosmetics.banners_error(GUILD), None);
    // Selecting a tab of the open settings.
    too_large(&mut app);
    user(
        &mut app,
        UserAction::Admin(AdminAction::SelectTab(
            flaxative_core::admin::SettingsTabRef::Guild(GuildTab::Moderation),
        )),
    );
    assert_eq!(app.cosmetics.banners_error(GUILD), None);
    // A community left forgets them.
    too_large(&mut app);
    app.apply(dispatch("GUILD_DELETE", json!({"id": GUILD.0.to_string()})));
    assert_eq!(app.cosmetics.banners_error(GUILD), None);
}

/// Cosmetics re-check, finding 6: a blocklist fetch answered after a save sent later was
/// answered is older than what that save made the list, and is dropped; a fetch sent after the
/// save's answer is taken.
#[test]
fn a_blocklist_fetch_older_than_an_answered_save_is_dropped() {
    let mut app = app(true, Some(Permissions::MANAGE_GUILD));
    let (fetch, req) = only(&user(
        &mut app,
        UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: None,
        }),
    ));
    assert!(matches!(req, ApiRequest::NameplateBlocklist(_)), "{req:?}");
    let (save, req) = only(&user(
        &mut app,
        UserAction::SetNameplateBlocklist {
            guild: GUILD,
            ids: vec![PLATE_A],
        },
    ));
    assert!(saves(&req, &[PLATE_A]), "{req:?}");
    app.apply(CoreEvent::Api(ApiResult::NameplateBlocklistSaved {
        id: save,
        guild_id: GUILD,
        nameplate_ids: vec![PLATE_A],
    }));
    // The fetch's answer, older than the save: dropped.
    let effects = app.apply(CoreEvent::Api(ApiResult::NameplateBlocklist {
        id: fetch,
        guild_id: GUILD,
        nameplate_ids: vec![PLATE_B],
    }));
    assert_eq!(sent_debug(&effects), Vec::<String>::new());
    assert_eq!(app.cosmetics.blocklists.get(&GUILD), Some(&vec![PLATE_A]));
    // The next block adds to what the save made the list.
    let (_, req) = block(&mut app, PLATE_C);
    assert!(saves(&req, &[PLATE_A, PLATE_C]), "{req:?}");

    // A fetch sent once the save was answered is newer: taken.
    let mut app = self::app(true, Some(Permissions::MANAGE_GUILD));
    let (fetch, _) = only(&user(
        &mut app,
        UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: None,
        }),
    ));
    app.apply(CoreEvent::Api(ApiResult::NameplateBlocklist {
        id: fetch,
        guild_id: GUILD,
        nameplate_ids: vec![PLATE_A],
    }));
    let (save, _) = only(&user(
        &mut app,
        UserAction::SetNameplateBlocklist {
            guild: GUILD,
            ids: vec![PLATE_B],
        },
    ));
    app.apply(CoreEvent::Api(ApiResult::NameplateBlocklistSaved {
        id: save,
        guild_id: GUILD,
        nameplate_ids: vec![PLATE_B],
    }));
    app.apply(ready(true, Some(Permissions::MANAGE_GUILD)));
    let (fetch, req) = only(&user(
        &mut app,
        UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: None,
        }),
    ));
    assert!(matches!(req, ApiRequest::NameplateBlocklist(_)), "{req:?}");
    app.apply(CoreEvent::Api(ApiResult::NameplateBlocklist {
        id: fetch,
        guild_id: GUILD,
        nameplate_ids: vec![PLATE_B, PLATE_C],
    }));
    assert_eq!(
        app.cosmetics.blocklists.get(&GUILD),
        Some(&vec![PLATE_B, PLATE_C])
    );
}

/// Cosmetics re-check, finding 7: a server's error message reaches the block, reset and
/// Banners toasts capped and without control or bidi characters; one with nothing printable
/// is the generic error.
#[test]
fn server_error_messages_are_capped_and_filtered() {
    use flaxative_core::cosmetics::actions::SERVER_MESSAGE_MAX;

    let hostile = format!("\u{202e}Bad\u{200b}{}", "x".repeat(5_000));
    let CosmeticsError::Other(shown) =
        CosmeticsError::from_failure(&http(400, "INVALID_FORM_BODY", &hostile), t0())
    else {
        panic!("a message");
    };
    assert_eq!(shown.chars().count(), SERVER_MESSAGE_MAX);
    assert!(shown.starts_with("Badxxx"), "{shown:?}");
    const { assert!(SERVER_MESSAGE_MAX <= 200) };
    assert_eq!(
        CosmeticsError::from_failure(
            &http(400, "INVALID_FORM_BODY", "\u{202e}\u{200f}\u{7}"),
            t0()
        ),
        CosmeticsError::Other("An unexpected error occurred. Try again.".to_owned())
    );
}

/// Cosmetics re-check, nit 9: an answer for a write the store did not send (an id it does not
/// know, after a log-out for one) does not say "saved".
#[test]
fn an_answer_for_an_unknown_write_does_not_say_saved() {
    let mut app = app(true, None);
    app.apply(CoreEvent::Api(ApiResult::MemberCosmeticsSaved {
        id: EffectId(9_999),
        guild_id: GUILD,
        member: Box::new(member()),
    }));
    assert_eq!(app.cosmetics.picker, PickerOutcome::default());
    app.apply(CoreEvent::Api(ApiResult::CosmeticsEverywhere {
        id: EffectId(9_998),
        accepted: EverywhereAccepted {
            guild_count: 3,
            skipped_count: 1,
            hidden_count: 0,
        },
    }));
    assert_eq!(app.cosmetics.picker, PickerOutcome::default());
    assert_eq!(app.cosmetics.everywhere, None);
}

/// A 429 keeps how long the server asked to wait, and when it was refused, for every
/// refused write (the picker's save and "Use in all communities", the Banners tab, the
/// reset); a 429 that names no wait says so (2026-11-27: the client only said "in a moment").
#[test]
fn rate_limited_refusals_keep_the_wait_and_when() {
    let mut app = app(true, None);
    let (id, _) = only(&user(
        &mut app,
        UserAction::CosmeticsEverywhere(wear(PLATE_A)),
    ));
    refuse(
        &mut app,
        id,
        CoreError::RateLimited {
            retry_after: Duration::from_millis(357_500),
        },
    );
    let error = app.cosmetics.picker.error.clone().expect("refused");
    assert_eq!(
        error,
        CosmeticsError::RateLimited {
            retry_after: Some(Duration::from_millis(357_500)),
            refused_at: t0(),
        }
    );
    // The time left counts from the refusal, never below nothing.
    let at = |ms: i64| Timestamp::from_unix_millis(T0 + ms).expect("timestamp");
    assert_eq!(error.retry_in(t0()), Some(Duration::from_millis(357_500)));
    assert_eq!(
        error.retry_in(at(300_000)),
        Some(Duration::from_millis(57_500))
    );
    assert_eq!(error.retry_in(at(400_000)), Some(Duration::ZERO));
    assert_eq!(CosmeticsError::Unknown.retry_in(t0()), None);

    // The save, the same.
    let (id, _) = only(&user(
        &mut app,
        UserAction::SaveCosmetics {
            guild: GUILD,
            choice: wear(PLATE_A),
        },
    ));
    refuse(
        &mut app,
        id,
        CoreError::RateLimited {
            retry_after: Duration::from_secs(40),
        },
    );
    assert_eq!(app.cosmetics.picker.error, Some(limited(40)));

    // A 429 without a wait: none known.
    assert_eq!(
        CosmeticsError::from_failure(
            &CoreError::RateLimited {
                retry_after: Duration::ZERO
            },
            t0()
        ),
        CosmeticsError::RateLimited {
            retry_after: None,
            refused_at: t0(),
        }
    );
    assert_eq!(
        CosmeticsError::RateLimited {
            retry_after: None,
            refused_at: t0(),
        }
        .retry_in(t0()),
        None
    );
}

/// An instance limit of 0 refuses the save and "Use in all communities" with 403
/// `MISSING_PERMISSIONS`: the server's message is what the picker says.
#[test]
fn a_limit_of_zero_shows_the_servers_message() {
    let message = "You don't have the permissions required to perform this action.";
    let mut app = app(true, None);
    for action in [
        UserAction::CosmeticsEverywhere(wear(PLATE_A)),
        UserAction::SaveCosmetics {
            guild: GUILD,
            choice: wear(PLATE_A),
        },
    ] {
        let (id, _) = only(&user(&mut app, action));
        refuse(&mut app, id, http(403, "MISSING_PERMISSIONS", message));
        assert_eq!(
            app.cosmetics.picker.error,
            Some(CosmeticsError::Other(message.to_owned()))
        );
    }
}
