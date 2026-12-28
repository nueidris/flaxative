//! Two installations under different paths of one origin (`/a` and `/b`, #29): the client tells
//! accounts apart by origin and user id only, so a sign-in as a user listed on the other path
//! is refused, before it is moved, recorded, saved or takes any session away. The same base
//! URL and other origins sign in as always.
//!
//! Every token, user and instance here is made up; `flaxative-core` sends nothing.

use flaxative_core::recovery::{KitForm, RecoveryAction};
use flaxative_core::{
    AccountKey, AccountLocal, AccountRecord, AccountsStored, ApiRequest, ApiResult, Auth, AuthError,
    Client, ClientAction, ClientEvent, ClientLoad, CoreConfig, CoreEvent, Effect, EffectId,
    GatewayState, LoadedAccount, LocalSettings, MachineSettings, UserAction,
};
use fluxer_proto::{LoginResponse, RecoverAccountResponse, Snowflake, WellKnown};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use url::Url;
use uuid::Uuid;

/// Effects as `Client::apply` returns them.
type Out = Vec<(Option<AccountKey>, Effect)>;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const RECOVER_OK: &str = include_str!("../../../fixtures/rest/recover_ok.json");
const NEW_KEY: &str = "RKQB-TEST-BBBB-CCCC-DDDD-EEEE-FFFF-0002";

const USER: Snowflake = Snowflake(1_533_492_756_723_935_786);
const OTHER_USER: Snowflake = Snowflake(1_533_492_756_723_935_787);
/// The session `/a` is signed in with.
const HELD: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
/// A session issued by a later login.
const NEW: &str = "flx_FIXTUREfixtureFIXTUREfixtureAGAIN0";

fn url(text: &str) -> Url {
    Url::parse(text).expect("a URL")
}

fn base_a() -> Url {
    url("http://127.0.0.1:4567/a")
}

fn base_b() -> Url {
    url("http://127.0.0.1:4567/b")
}

fn key(n: u32) -> AccountKey {
    AccountKey::from_stored(n).expect("a key")
}

fn machine_settings() -> MachineSettings {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), String::new());
    settings.instance_url = base_a();
    settings.split().0
}

/// The discovery document of `instance`; people sign in there with a username when `username`.
fn well_known(instance: &Url, username: bool) -> WellKnown {
    let base = instance.as_str().trim_end_matches('/');
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", &base.replacen("http", "ws", 1))
        .replace("https://fluxer.forked.io", base);
    let mut value: Value = serde_json::from_str(&text).expect("well_known fixture");
    if username {
        value["features"]["account_identity"] = "username".into();
    }
    serde_json::from_value(value).expect("a discovery document")
}

fn session_of(user: Snowflake, token: &str) -> LoginResponse {
    let mut value: Value = serde_json::from_str(LOGIN_OK).expect("login fixture");
    value["token"] = token.into();
    value["user_id"] = user.0.to_string().into();
    value["user"]["id"] = user.0.to_string().into();
    serde_json::from_value(value).expect("a login answer")
}

fn recovered(token: &str) -> CoreEvent {
    let mut value: Value = serde_json::from_str(RECOVER_OK).expect("recover fixture");
    value["token"] = token.into();
    let answer: RecoverAccountResponse = serde_json::from_value(value).expect("an answer");
    CoreEvent::Api(ApiResult::AccountRecovered(Box::new(answer)))
}

fn on(client: &mut Client, account: AccountKey, event: CoreEvent) -> Out {
    client.apply(ClientEvent::Account(account, event))
}

fn load(stored: AccountsStored, accounts: Vec<LoadedAccount>) -> Client {
    let load = ClientLoad {
        machine: machine_settings(),
        stored,
        accounts,
    };
    Client::from_load(CoreConfig::new(base_a()), load).0
}

/// Sends a password login from account `account`'s form on `instance`: the request's id.
fn send_login(client: &mut Client, account: AccountKey, instance: &Url) -> EffectId {
    let mut out = Vec::new();
    for event in [
        CoreEvent::User(UserAction::SetInstance(instance.clone())),
        CoreEvent::User(UserAction::SubmitLogin {
            login: "someone@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
        CoreEvent::Api(ApiResult::Discover(well_known(instance, false))),
    ] {
        out.extend(on(client, account, event));
    }
    out.iter()
        .find_map(|(_, effect)| match effect {
            Effect::Api {
                id,
                req: ApiRequest::Login { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("a login is sent")
}

fn answered(id: EffectId, instance: &Url, user: Snowflake, token: &str) -> CoreEvent {
    CoreEvent::Api(ApiResult::LoginAnswered {
        id,
        instance: instance.clone(),
        answer: Box::new(session_of(user, token)),
    })
}

/// Signs account `account` in on `instance`. Returns the effects of the login's answer only.
fn sign_in(
    client: &mut Client,
    account: AccountKey,
    instance: &Url,
    user: Snowflake,
    token: &str,
) -> Out {
    let id = send_login(client, account, instance);
    on(client, account, answered(id, instance, user, token))
}

/// Starts adding an account on `instance`: its key.
fn start_adding(client: &mut Client, instance: &Url) -> AccountKey {
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(instance.clone()),
    }));
    client.adding().expect("an account is being added").key
}

/// `USER` signed in on `/a`, the only account.
fn signed_in_on_a() -> (Client, AccountKey) {
    let mut client = load(AccountsStored::default(), Vec::new());
    let first = client.shown().key;
    sign_in(&mut client, first, &base_a(), USER, HELD);
    assert_eq!(client.front(), Some(first));
    assert_eq!(held(&client, first).as_deref(), Some(HELD));
    (client, first)
}

fn sign_out(client: &mut Client, account: AccountKey) {
    on(
        client,
        account,
        CoreEvent::GatewayState(GatewayState::AuthFailed),
    );
    assert_eq!(held(client, account), None);
}

fn held(client: &Client, account: AccountKey) -> Option<String> {
    let session = &client.account(account).expect("the account").app.session;
    session.token().map(|token| token.expose_secret().to_owned())
}

fn session_state(client: &Client, account: AccountKey) -> String {
    format!(
        "{:?}",
        client.account(account).expect("the account").app.session
    )
}

fn error_of(client: &Client, account: AccountKey) -> Option<AuthError> {
    match &client.account(account).expect("the account").app.session.auth {
        Auth::LoggedOut { error } => error.clone(),
        other => panic!("expected the login form, got {other:?}"),
    }
}

/// The sessions ended on a server: the account, the instance and the token of each.
fn revoked(out: &Out) -> Vec<(Option<AccountKey>, Url, String)> {
    out.iter()
        .filter_map(|(owner, effect)| match effect {
            Effect::Api {
                req: ApiRequest::RevokeLogin { instance, token },
                ..
            } => Some((*owner, instance.clone(), token.expose_secret().to_owned())),
            _ => None,
        })
        .collect()
}

/// Nothing is stored, connected, disconnected or sent but a `RevokeLogin`, and no token
/// shows in the effects' `Debug`.
#[track_caller]
fn assert_no_side_effects(out: &Out) {
    for (_, effect) in out {
        let allowed = match effect {
            Effect::Api { req, .. } => matches!(req, ApiRequest::RevokeLogin { .. }),
            Effect::Persist(_) | Effect::ConnectGateway { .. } | Effect::DisconnectGateway => false,
            _ => true,
        };
        assert!(allowed, "{effect:?}");
    }
    let shown = format!("{out:?}");
    assert!(!shown.contains(HELD) && !shown.contains(NEW), "a raw token");
}

// --- Allowed as before -------------------------------------------------------------------

#[test]
fn the_same_base_url_still_fronts_the_listed_account() {
    for again in [base_a(), url("http://127.0.0.1:4567/a/")] {
        let (mut client, first) = signed_in_on_a();
        let adding = start_adding(&mut client, &again);
        let out = sign_in(&mut client, adding, &again, USER, NEW);
        assert!(client.adding().is_none());
        assert_eq!(client.front(), Some(first));
        assert_eq!(client.records().len(), 1);
        assert_eq!(held(&client, first).as_deref(), Some(HELD));
        // The discarded login is ended where it was issued.
        assert_eq!(revoked(&out), vec![(Some(adding), again, NEW.to_owned())]);
    }
}

#[test]
fn the_same_base_url_still_signs_a_signed_out_account_in() {
    let (mut client, first) = signed_in_on_a();
    sign_out(&mut client, first);
    let out = sign_in(&mut client, first, &base_a(), USER, NEW);
    assert_eq!(held(&client, first).as_deref(), Some(NEW));
    assert_eq!(client.records().len(), 1);
    assert!(revoked(&out).is_empty());
}

#[test]
fn another_origin_or_another_user_is_still_an_account_of_its_own() {
    for (instance, user) in [
        (url("http://localhost:4567/b"), USER),
        (url("http://127.0.0.1:4568/a"), USER),
        (base_b(), OTHER_USER),
    ] {
        let (mut client, first) = signed_in_on_a();
        let adding = start_adding(&mut client, &instance);
        let out = sign_in(&mut client, adding, &instance, user, NEW);
        assert_eq!(client.records().len(), 2, "{instance}");
        assert_eq!(client.records()[1].instance, instance);
        assert_eq!(client.front(), Some(adding));
        assert_eq!(held(&client, first).as_deref(), Some(HELD));
        assert_eq!(held(&client, adding).as_deref(), Some(NEW));
        assert!(revoked(&out).is_empty());
    }
}

// --- Refused -----------------------------------------------------------------------------

#[test]
fn another_path_is_refused_while_the_listed_account_is_signed_in() {
    let (mut client, first) = signed_in_on_a();
    let adding = start_adding(&mut client, &base_b());
    let (records, session) = (client.records().to_vec(), session_state(&client, first));

    let out = sign_in(&mut client, adding, &base_b(), USER, NEW);

    assert_no_side_effects(&out);
    // Only the session just issued is ended, on the instance that issued it.
    assert_eq!(
        revoked(&out),
        vec![(Some(adding), base_b(), NEW.to_owned())]
    );
    assert_eq!(client.records(), records);
    assert_eq!(session_state(&client, first), session);
    assert_eq!(client.front(), Some(first));
    // The attempt stays on its own form, with the reason.
    assert_eq!(client.adding().map(|adding| adding.key), Some(adding));
    assert_eq!(held(&client, adding), None);
    assert_eq!(error_of(&client, adding), Some(AuthError::OtherInstallation));
}

#[test]
fn another_path_is_refused_while_the_listed_account_is_signed_out() {
    // From an account being added.
    let (mut client, first) = signed_in_on_a();
    sign_out(&mut client, first);
    let adding = start_adding(&mut client, &base_b());
    let (records, session) = (client.records().to_vec(), session_state(&client, first));
    let out = sign_in(&mut client, adding, &base_b(), USER, NEW);
    assert_no_side_effects(&out);
    assert_eq!(
        revoked(&out),
        vec![(Some(adding), base_b(), NEW.to_owned())]
    );
    assert_eq!(client.records(), records);
    assert_eq!(session_state(&client, first), session);
    assert_eq!(error_of(&client, adding), Some(AuthError::OtherInstallation));

    // From the listed account's own form, moved to the other path.
    let (mut client, first) = signed_in_on_a();
    sign_out(&mut client, first);
    let records = client.records().to_vec();
    let out = sign_in(&mut client, first, &base_b(), USER, NEW);
    assert_no_side_effects(&out);
    assert_eq!(revoked(&out), vec![(Some(first), base_b(), NEW.to_owned())]);
    assert_eq!(client.records(), records);
    assert_eq!(client.records()[0].instance, base_a());
    assert!(client.adding().is_none());
    assert_eq!(held(&client, first), None);
    assert_eq!(error_of(&client, first), Some(AuthError::OtherInstallation));
    // Back on its own path, it signs in.
    sign_in(&mut client, first, &base_a(), USER, NEW);
    assert_eq!(held(&client, first).as_deref(), Some(NEW));
}

#[test]
fn a_token_a_listed_account_holds_or_may_hold_is_never_revoked() {
    let (mut client, first) = signed_in_on_a();
    let adding = start_adding(&mut client, &base_b());
    let out = sign_in(&mut client, adding, &base_b(), USER, HELD);
    assert_no_side_effects(&out);
    assert!(revoked(&out).is_empty());
    assert_eq!(held(&client, first).as_deref(), Some(HELD));
    assert_eq!(error_of(&client, adding), Some(AuthError::OtherInstallation));

    // The keyring could not be read: which token `/a` holds is not known.
    let mut client = load(
        AccountsStored {
            accounts: vec![record(1, base_a(), Some(USER))],
            front: Some(key(1)),
            next_key: 2,
            last_instance: None,
        },
        vec![loaded(1, base_a(), None, true)],
    );
    let adding = start_adding(&mut client, &base_b());
    let out = sign_in(&mut client, adding, &base_b(), USER, NEW);
    assert_no_side_effects(&out);
    assert!(revoked(&out).is_empty());
    assert_eq!(error_of(&client, adding), Some(AuthError::OtherInstallation));
}

// --- Stale answers -----------------------------------------------------------------------

#[test]
fn a_stale_answer_attaches_to_nothing() {
    let (mut client, first) = signed_in_on_a();
    sign_out(&mut client, first);
    let id = send_login(&mut client, first, &base_a());
    let (records, session) = (client.records().to_vec(), session_state(&client, first));

    // The right request id, but the other path answered.
    let out = on(&mut client, first, answered(id, &base_b(), USER, NEW));
    assert_no_side_effects(&out);
    assert!(revoked(&out).is_empty());
    assert_eq!(client.records(), records);
    assert_eq!(session_state(&client, first), session);

    // The login on its way is still answered.
    on(&mut client, first, answered(id, &base_a(), USER, NEW));
    assert_eq!(held(&client, first).as_deref(), Some(NEW));
}

#[test]
fn an_answer_after_the_refusal_is_dropped() {
    let (mut client, first) = signed_in_on_a();
    let adding = start_adding(&mut client, &base_b());
    let id = send_login(&mut client, adding, &base_b());
    let out = on(&mut client, adding, answered(id, &base_b(), USER, NEW));
    assert_eq!(revoked(&out).len(), 1);

    let session = session_state(&client, adding);
    let out = on(&mut client, adding, answered(id, &base_b(), USER, NEW));
    assert_no_side_effects(&out);
    assert!(revoked(&out).is_empty(), "revoked once");
    assert_eq!(session_state(&client, adding), session);
    assert_eq!(held(&client, first).as_deref(), Some(HELD));
}

// --- Recovery ----------------------------------------------------------------------------

/// The recovery kit's form sent from account `account` on `instance`, and answered.
fn recover(client: &mut Client, account: AccountKey, instance: &Url) -> Out {
    for event in [
        recovery(RecoveryAction::Open),
        CoreEvent::Api(ApiResult::Discover(well_known(instance, true))),
        recovery(RecoveryAction::SubmitKit(Box::new(KitForm {
            login: "charles".to_owned(),
            recovery_key: SecretString::from("RKQA-TEST-BBBB-CCCC-DDDD-EEEE-FFFF-0001"),
            password: SecretString::from("correct horse battery staple"),
        }))),
    ] {
        on(client, account, event);
    }
    let session = &client.account(account).expect("the account").app.session;
    assert!(matches!(session.auth, Auth::Recovering));
    on(client, account, recovered(NEW))
}

fn recovery(action: RecoveryAction) -> CoreEvent {
    CoreEvent::User(UserAction::Recovery(action))
}

fn shown_key(client: &Client, account: AccountKey) -> Option<String> {
    let session = &client.account(account).expect("the account").app.session;
    let kit = session.recovery.new_kit.as_ref()?;
    Some(kit.key().expose_secret().to_owned())
}

#[test]
fn a_recovery_on_another_path_keeps_the_listed_session_and_shows_the_new_key() {
    let (mut client, first) = signed_in_on_a();
    let adding = start_adding(&mut client, &base_b());
    let session = session_state(&client, first);

    // `/b` ended its own sessions, not `/a`'s.
    let out = recover(&mut client, adding, &base_b());
    assert_no_side_effects(&out);
    assert_eq!(
        revoked(&out),
        vec![(Some(adding), base_b(), NEW.to_owned())]
    );
    assert_eq!(session_state(&client, first), session);
    // `/b` replaced its recovery key: the new one must not be lost.
    assert_eq!(shown_key(&client, adding).as_deref(), Some(NEW_KEY));

    on(
        &mut client,
        adding,
        recovery(RecoveryAction::SetKitSaved(true)),
    );
    let out = on(&mut client, adding, recovery(RecoveryAction::Done));
    assert_no_side_effects(&out);
    assert!(revoked(&out).is_empty());
    assert_eq!(shown_key(&client, adding), None);
    assert_eq!(held(&client, adding), None);
    assert_eq!(error_of(&client, adding), Some(AuthError::OtherInstallation));
}

#[test]
fn done_is_refused_when_the_other_path_was_listed_meanwhile() {
    // A record without a user, on `/b`: a recovery there fits it, and its key shows.
    let mut client = load(
        AccountsStored {
            accounts: vec![record(1, base_b(), None)],
            front: Some(key(1)),
            next_key: 2,
            last_instance: None,
        },
        vec![loaded(1, base_b(), None, false)],
    );
    let out = recover(&mut client, key(1), &base_b());
    assert!(revoked(&out).is_empty());
    assert_eq!(shown_key(&client, key(1)).as_deref(), Some(NEW_KEY));
    on(
        &mut client,
        key(1),
        recovery(RecoveryAction::SetKitSaved(true)),
    );

    let adding = start_adding(&mut client, &base_a());
    sign_in(&mut client, adding, &base_a(), USER, HELD);
    let records = client.records().to_vec();
    assert_eq!(records.len(), 2);

    let out = on(&mut client, key(1), recovery(RecoveryAction::Done));
    assert_no_side_effects(&out);
    assert_eq!(
        revoked(&out),
        vec![(Some(key(1)), base_b(), NEW.to_owned())]
    );
    assert_eq!(client.records(), records);
    assert_eq!(held(&client, key(1)), None);
    assert_eq!(held(&client, adding).as_deref(), Some(HELD));
    assert_eq!(error_of(&client, key(1)), Some(AuthError::OtherInstallation));
}

// --- Stored accounts ---------------------------------------------------------------------

fn record(n: u32, instance: Url, user_id: Option<Snowflake>) -> AccountRecord {
    AccountRecord {
        key: key(n),
        instance,
        user_id,
        username: user_id.map(|_| "charles".to_owned()),
        avatar: None,
        collapsed: false,
    }
}

fn loaded(n: u32, instance: Url, token: Option<&str>, token_unreadable: bool) -> LoadedAccount {
    LoadedAccount {
        key: key(n),
        token: token.map(SecretString::from),
        local: AccountLocal::new(instance),
        cached_ready: None,
        token_unreadable,
    }
}

#[test]
fn a_stored_session_on_another_path_is_not_named_over_the_listed_account() {
    let mut client = load(
        AccountsStored {
            accounts: vec![record(1, base_a(), Some(USER)), record(2, base_b(), None)],
            front: Some(key(1)),
            next_key: 3,
            last_instance: None,
        },
        vec![
            loaded(1, base_a(), Some(HELD), false),
            loaded(2, base_b(), Some(NEW), false),
        ],
    );
    let records = client.records().to_vec();
    on(
        &mut client,
        key(2),
        CoreEvent::Api(ApiResult::Discover(well_known(&base_b(), false))),
    );
    let login: Value = serde_json::from_str(LOGIN_OK).expect("login fixture");
    let me = serde_json::from_value(login["user"].clone()).expect("a user");
    let out = on(
        &mut client,
        key(2),
        CoreEvent::Api(ApiResult::Me(Box::new(me))),
    );
    let session = &client.account(key(2)).expect("the account").app.session;
    assert_eq!(session.user().map(|user| user.id), Some(USER));
    // Neither saved nor filed under the name `/a`'s token has in the keyring.
    assert!(
        !out.iter()
            .any(|(_, effect)| matches!(effect, Effect::Persist(_))),
        "{out:?}"
    );
    assert_eq!(client.records(), records);
    assert_eq!(held(&client, key(1)).as_deref(), Some(HELD));
}
