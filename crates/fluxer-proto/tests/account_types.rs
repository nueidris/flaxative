//! Account, security, session and data-request types (Settings plan, Task 3) against the
//! fixtures in `fixtures/rest/account`.
//!
//! The round-trip is strict: fixture → model → JSON must equal the fixture. `Debug` of every
//! type that holds a secret or personal data is its name and nothing else (Settings spec
//! §13.1).

use std::collections::BTreeSet;
use std::fmt::Debug;
use std::path::PathBuf;

use fluxer_proto::errors::{self, ApiErrorBody};
use fluxer_proto::models::{
    AccountDeleteResponse, AuthSession, BackupCode, BackupCodes, BackupCodesRequest,
    BulkDeleteMyMessagesRequest, FilterScope, GuildFilterMode, Harvest, HarvestCreated,
    HarvestDownload, HarvestStatus, LogoutSessionsRequest, MessageFilter, OAuth2Authorization,
    Passkey, PasskeyRenameRequest, PasswordChangeRequest, PasswordChangeResponse, RecoveryKit,
    RecoveryKitStatus, RevokeAuthorizationsRequest, Secret, SessionDevice, SessionLocation,
    SudoModeRequired, SudoVerification, TotpDisableRequest, TotpEnableRequest,
    VoiceActivitySharingRequest,
};
use fluxer_proto::models::{AuthenticatorType, PendingBulkMessageDeletion, UserPrivate};
use fluxer_proto::{Snowflake, Timestamp};
use secrecy::{ExposeSecret, SecretString};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/rest/account")
}

fn fixture(name: &str) -> Value {
    let path = dir().join(name);
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn parse<T: DeserializeOwned>(name: &str) -> T {
    serde_json::from_value(fixture(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn roundtrip<T: Serialize + DeserializeOwned>(name: &str) {
    let original = fixture(name);
    let model: T =
        serde_json::from_value(original.clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
    let written = serde_json::to_value(&model).expect("serialize");
    assert_eq!(written, original, "{name} does not round-trip");
}

/// Checks one fixture file.
type Check = fn(&str);

/// Every fixture of the directory and the model it is read as.
const FIXTURES: &[(&str, Check)] = &[
    ("account_delete.json", roundtrip::<AccountDeleteResponse>),
    ("authorizations.json", roundtrip::<Vec<OAuth2Authorization>>),
    (
        "authorizations_revoke_request.json",
        roundtrip::<RevokeAuthorizationsRequest>,
    ),
    ("backup_codes.json", roundtrip::<BackupCodes>),
    ("backup_codes_request.json", roundtrip::<BackupCodesRequest>),
    (
        "bulk_delete_request.json",
        roundtrip::<BulkDeleteMyMessagesRequest>,
    ),
    ("error_invalid_code.json", roundtrip::<ApiErrorBody>),
    ("error_mfa_not_disabled.json", roundtrip::<ApiErrorBody>),
    (
        "error_sudo_mode_required.json",
        roundtrip::<SudoModeRequired>,
    ),
    ("error_user_owns_guilds.json", roundtrip::<ApiErrorBody>),
    (
        "error_voice_activity_sharing_cooldown.json",
        roundtrip::<ApiErrorBody>,
    ),
    ("harvest_created.json", roundtrip::<HarvestCreated>),
    ("harvest_download.json", roundtrip::<HarvestDownload>),
    ("harvest_filtered_request.json", roundtrip::<MessageFilter>),
    ("harvest_latest.json", roundtrip::<Option<Harvest>>),
    (
        "harvest_latest_unknown_status.json",
        roundtrip::<Option<Harvest>>,
    ),
    (
        "passkey_rename_request.json",
        roundtrip::<PasskeyRenameRequest>,
    ),
    ("passkeys.json", roundtrip::<Vec<Passkey>>),
    ("password_change.json", roundtrip::<PasswordChangeResponse>),
    (
        "password_change_request.json",
        roundtrip::<PasswordChangeRequest>,
    ),
    ("recovery_kit_created.json", roundtrip::<RecoveryKit>),
    ("recovery_kit_status.json", roundtrip::<RecoveryKitStatus>),
    (
        "recovery_kit_status_none.json",
        roundtrip::<RecoveryKitStatus>,
    ),
    ("sessions.json", roundtrip::<Vec<AuthSession>>),
    (
        "sessions_logout_request.json",
        roundtrip::<LogoutSessionsRequest>,
    ),
    ("totp_disable_request.json", roundtrip::<TotpDisableRequest>),
    ("totp_enable_request.json", roundtrip::<TotpEnableRequest>),
    (
        "voice_activity_sharing_request.json",
        roundtrip::<VoiceActivitySharingRequest>,
    ),
    ("user_me_account.json", roundtrip::<UserPrivate>),
];

#[test]
fn every_fixture_round_trips() {
    for (name, check) in FIXTURES {
        check(name);
    }
    let on_disk: BTreeSet<String> = std::fs::read_dir(dir())
        .expect("fixtures/rest/account exists")
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    let tested: BTreeSet<String> = FIXTURES
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .collect();
    assert_eq!(
        on_disk, tested,
        "fixtures/rest/account and FIXTURES disagree"
    );
}

/// Every string in `value`, at any depth.
fn strings(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) => out.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| strings(item, out)),
        Value::Object(members) => members.values().for_each(|member| strings(member, out)),
        _ => {}
    }
}

/// `Debug` (plain and pretty) of `model` is `name`, so no value of the fixture can be in it.
fn debug_is_name_only(model: &impl Debug, name: &str, source: &Value) {
    for text in [format!("{model:?}"), format!("{model:#?}")] {
        assert_eq!(text, name, "Debug of {name}");
        let mut values = Vec::new();
        strings(source, &mut values);
        for value in values {
            assert!(!text.contains(&value), "{name} prints {value:?}");
        }
    }
}

fn check_debug<T: DeserializeOwned + Debug>(file: &str, name: &str) {
    let source = fixture(file);
    let model: T = serde_json::from_value(source.clone()).expect(file);
    debug_is_name_only(&model, name, &source);
}

#[test]
fn debug_of_secret_types_shows_no_secret() {
    // The six of the plan.
    check_debug::<PasswordChangeRequest>("password_change_request.json", "PasswordChangeRequest");
    check_debug::<TotpEnableRequest>("totp_enable_request.json", "TotpEnableRequest");
    check_debug::<BackupCodes>("backup_codes.json", "BackupCodes");
    check_debug::<RecoveryKit>("recovery_kit_created.json", "RecoveryKit");
    check_debug::<PasswordChangeResponse>("password_change.json", "PasswordChangeResponse");
    let sessions = fixture("sessions.json");
    for session in sessions.as_array().unwrap() {
        let model: AuthSession = serde_json::from_value(session.clone()).unwrap();
        debug_is_name_only(&model, "AuthSession", session);
        if let Some(info) = &model.client_info {
            debug_is_name_only(info, "SessionClientInfo", &session["client_info"]);
            debug_is_name_only(&info.device, "SessionDevice", &session["client_info"]);
            if let Some(location) = &info.location {
                debug_is_name_only(location, "SessionLocation", &session["client_info"]);
            }
        }
    }

    // The other holders of a code, a hash, a name, a link or a filter.
    let codes = fixture("backup_codes.json");
    let first: BackupCode = serde_json::from_value(codes["backup_codes"][0].clone()).unwrap();
    debug_is_name_only(&first, "BackupCode", &codes);
    check_debug::<TotpDisableRequest>("totp_disable_request.json", "TotpDisableRequest");
    check_debug::<BackupCodesRequest>("backup_codes_request.json", "BackupCodesRequest");
    check_debug::<LogoutSessionsRequest>("sessions_logout_request.json", "LogoutSessionsRequest");
    check_debug::<PasskeyRenameRequest>("passkey_rename_request.json", "PasskeyRenameRequest");
    let passkeys = fixture("passkeys.json");
    for passkey in passkeys.as_array().unwrap() {
        let model: Passkey = serde_json::from_value(passkey.clone()).unwrap();
        debug_is_name_only(&model, "Passkey", passkey);
    }
    let authorizations = fixture("authorizations.json");
    for authorization in authorizations.as_array().unwrap() {
        let model: OAuth2Authorization = serde_json::from_value(authorization.clone()).unwrap();
        debug_is_name_only(&model, "OAuth2Authorization", authorization);
        debug_is_name_only(
            &model.application,
            "AuthorizedApplication",
            &authorization["application"],
        );
    }
    check_debug::<HarvestDownload>("harvest_download.json", "HarvestDownload");
    check_debug::<MessageFilter>("harvest_filtered_request.json", "MessageFilter");
    check_debug::<BulkDeleteMyMessagesRequest>(
        "bulk_delete_request.json",
        "BulkDeleteMyMessagesRequest",
    );

    // Built by hand, as the runtime builds them: the same.
    let request = PasswordChangeRequest {
        new_password: SecretString::from("EXAMPLE-NEW-PASSWORD"),
        sudo: SudoVerification::password(Secret::new("EXAMPLE-OLD-PASSWORD")),
    };
    assert_eq!(format!("{request:?}"), "PasswordChangeRequest");
    assert_eq!(
        serde_json::to_value(&request).unwrap(),
        fixture("password_change_request.json")
    );
}

#[test]
fn secrets_are_read_into_secret_strings() {
    let answer: PasswordChangeResponse = parse("password_change.json");
    assert_eq!(answer.token.expose_secret(), "EXAMPLE-SESSION-TOKEN");
    let kit: RecoveryKit = parse("recovery_kit_created.json");
    assert_eq!(kit.recovery_key.expose_secret(), "EXAMPLE-RECOVERY-KEY");
    let codes: BackupCodes = parse("backup_codes.json");
    assert_eq!(codes.backup_codes.len(), 10);
    assert_eq!(codes.backup_codes[0].code.expose_secret(), "test-0001");
    assert!(codes.backup_codes[2].consumed);
    let link: HarvestDownload = parse("harvest_download.json");
    assert!(
        link.download_url
            .expose_secret()
            .contains("EXAMPLE-EXPORT-LINK")
    );
    let status: RecoveryKitStatus = parse("recovery_kit_status_none.json");
    assert_eq!(
        status,
        RecoveryKitStatus {
            has_recovery_kit: false,
            created_at: None
        }
    );
    // The fork answers `POST /users/@me/delete` with 204 and no body.
    let empty: AccountDeleteResponse = serde_json::from_value(json!({})).unwrap();
    assert_eq!(empty.pending_deletion_at, None);
}

#[test]
fn bulk_delete_filter_serialises_the_originals_body() {
    // `DataRequestModal.tsx:504-518` (`buildFilter`) always sends all ten members: an unused
    // id list as `[]`, an unset date as `null`, dates as `Date#toISOString()`.
    let guild = Snowflake(1_533_494_601_170_563_073);
    let selected = MessageFilter {
        scope: FilterScope::Selected,
        include_dms: true,
        include_dms_closed: false,
        include_group_dms: true,
        include_guilds: true,
        guild_filter_mode: GuildFilterMode::Exclude,
        excluded_guild_ids: vec![guild],
        included_guild_ids: Vec::new(),
        start_date: Some("2026-01-01T00:00:00.000Z".parse::<Timestamp>().unwrap()),
        end_date: None,
    };
    assert_eq!(
        serde_json::to_value(&selected).unwrap(),
        json!({
            "scope": "selected",
            "include_dms": true,
            "include_dms_closed": false,
            "include_group_dms": true,
            "include_guilds": true,
            "guild_filter_mode": "exclude",
            "excluded_guild_ids": ["1533494601170563073"],
            "included_guild_ids": [],
            "start_date": "2026-01-01T00:00:00.000Z",
            "end_date": null,
        })
    );

    // "Only inaccessible": the original sends every kind off but communities on.
    let inaccessible = MessageFilter {
        scope: FilterScope::InaccessibleOnly,
        include_dms: false,
        include_dms_closed: false,
        include_group_dms: false,
        include_guilds: true,
        guild_filter_mode: GuildFilterMode::IncludeOnly,
        excluded_guild_ids: Vec::new(),
        included_guild_ids: Vec::new(),
        start_date: None,
        end_date: Some("2026-06-01T12:30:00.000Z".parse::<Timestamp>().unwrap()),
    };
    assert_eq!(
        serde_json::to_value(&inaccessible).unwrap(),
        json!({
            "scope": "inaccessible_only",
            "include_dms": false,
            "include_dms_closed": false,
            "include_group_dms": false,
            "include_guilds": true,
            "guild_filter_mode": "include_only",
            "excluded_guild_ids": [],
            "included_guild_ids": [],
            "start_date": null,
            "end_date": "2026-06-01T12:30:00.000Z",
        })
    );

    // With the identity check's answer merged in; a first try adds nothing.
    let first_try = BulkDeleteMyMessagesRequest {
        filter: selected.clone(),
        sudo: SudoVerification::default(),
    };
    assert_eq!(
        serde_json::to_value(&first_try).unwrap(),
        serde_json::to_value(&selected).unwrap()
    );
    let retry = BulkDeleteMyMessagesRequest {
        filter: selected,
        sudo: SudoVerification::password(Secret::new("EXAMPLE-PASSWORD")),
    };
    assert_eq!(
        serde_json::to_value(&retry).unwrap(),
        fixture("bulk_delete_request.json")
    );

    // The server's defaults when a member is absent (`UserRequestSchemas.ts:756-800`).
    let defaulted: MessageFilter = serde_json::from_value(json!({})).unwrap();
    assert!(defaulted == MessageFilter::default());
    assert!(defaulted.include_dms && defaulted.include_dms_closed);
    assert!(defaulted.include_group_dms && defaulted.include_guilds);
}

#[test]
fn session_list_tolerates_missing_location() {
    let sessions: Vec<AuthSession> = parse("sessions.json");
    assert_eq!(sessions.len(), 3);
    assert!(sessions[0].current);
    let location = sessions[0]
        .client_info
        .as_ref()
        .and_then(|info| info.location.as_ref())
        .expect("location");
    assert_eq!(location.city.as_deref(), Some("Exampleville"));
    let mobile = sessions[1].client_info.as_ref().expect("client info");
    assert_eq!(mobile.device, SessionDevice::Mobile);
    assert!(mobile.location.is_none());
    assert!(sessions[1].approx_last_used_at.is_none());
    assert!(sessions[2].client_info.is_none());
    assert!(sessions[2].masked_ip.is_none());

    // Everything the schema lets the server leave out or null, at once.
    let sparse: Vec<AuthSession> = serde_json::from_value(json!([
        {"id_hash": "EXAMPLE-A", "masked_ip": null, "current": false,
         "client_info": {"device": "desktop", "location": null}},
        {"id_hash": "EXAMPLE-B", "masked_ip": "198.51.100.9", "current": false,
         "approx_last_used_at": null,
         "client_info": {"platform": null, "os": null, "browser": null, "device": "tablet",
                         "location": {"city": null, "region": null, "country": null}}},
        {"id_hash": "EXAMPLE-C", "client_info": {"os": "Linux"}},
        {"id_hash": "EXAMPLE-D", "client_info": null, "masked_ip": null, "current": false},
    ]))
    .expect("sparse sessions parse");
    assert_eq!(sparse.len(), 4);
    assert!(sparse[3].client_info.is_none());
    let first = sparse[0].client_info.as_ref().unwrap();
    assert!(first.location.is_none());
    let second = sparse[1].client_info.as_ref().unwrap();
    assert_eq!(second.device, SessionDevice::Unknown("tablet".to_owned()));
    assert_eq!(second.location, Some(SessionLocation::default()));
    let third = &sparse[2];
    assert!(!third.current && third.masked_ip.is_none());
    assert_eq!(
        third.client_info.as_ref().unwrap().device,
        SessionDevice::Desktop
    );
    // An unknown device is written back as it came.
    assert_eq!(
        serde_json::to_value(&sparse[1].client_info).unwrap()["device"],
        "tablet"
    );
}

#[test]
fn harvest_status_unknown_value_is_kept() {
    let latest: Option<Harvest> = parse("harvest_latest_unknown_status.json");
    let latest = latest.expect("an export");
    assert_eq!(latest.status, HarvestStatus::Unknown("archived".to_owned()));
    assert!(!latest.status.is_in_progress());
    assert_eq!(
        serde_json::to_value(&latest).unwrap()["status"],
        json!("archived")
    );

    let running: Option<Harvest> = parse("harvest_latest.json");
    let running = running.expect("an export");
    assert_eq!(running.status, HarvestStatus::Processing);
    assert!(running.status.is_in_progress());
    assert!((running.progress_percent - 42.0).abs() < f64::EPSILON);

    // Never exported: the route answers `null`.
    let never: Option<Harvest> = serde_json::from_value(Value::Null).unwrap();
    assert!(never.is_none());

    let created: HarvestCreated = parse("harvest_created.json");
    assert_eq!(created.status, HarvestStatus::Pending);
    for (status, wire) in [
        (HarvestStatus::Pending, "pending"),
        (HarvestStatus::Processing, "processing"),
        (HarvestStatus::Completed, "completed"),
        (HarvestStatus::Failed, "failed"),
    ] {
        assert_eq!(serde_json::to_value(&status).unwrap(), json!(wire));
        assert_eq!(
            serde_json::from_value::<HarvestStatus>(json!(wire)).unwrap(),
            status
        );
    }
}

#[test]
fn refusals_carry_their_codes() {
    let sudo: SudoModeRequired = parse("error_sudo_mode_required.json");
    assert_eq!(sudo.code, errors::SUDO_MODE_REQUIRED);
    assert!(sudo.has_mfa && sudo.methods.totp && sudo.methods.backup_codes);
    assert!(!sudo.methods.password);
    // The same body still reads as a plain refusal.
    let plain: ApiErrorBody = parse("error_sudo_mode_required.json");
    assert_eq!(plain.code, errors::SUDO_MODE_REQUIRED);

    let owns: ApiErrorBody = parse("error_user_owns_guilds.json");
    assert_eq!(owns.code, errors::USER_OWNS_GUILDS);
    let enabled: ApiErrorBody = parse("error_mfa_not_disabled.json");
    assert_eq!(enabled.code, errors::TWO_FA_ALREADY_ENABLED);
    let cooldown: ApiErrorBody = parse("error_voice_activity_sharing_cooldown.json");
    assert!(cooldown.has_code(errors::validation::VOICE_ACTIVITY_SHARING_ON_COOLDOWN));
    assert_eq!(cooldown.errors[0].path, "share_voice_activity");
    let invalid: ApiErrorBody = parse("error_invalid_code.json");
    assert!(invalid.has_code(errors::validation::INVALID_CODE));
    assert!(
        !invalid.is_sudo_verification_failure(),
        "path `code` is the route's own field"
    );

    for code in [
        errors::USER_OWNS_GUILDS,
        errors::TWO_FA_ALREADY_ENABLED,
        errors::UNKNOWN_WEBAUTHN_CREDENTIAL,
        errors::UNKNOWN_HARVEST,
        errors::HARVEST_NOT_READY,
        errors::HARVEST_EXPIRED,
        errors::HARVEST_FAILED,
    ] {
        assert!(errors::API_ERROR_CODES.contains(&code), "{code} not listed");
    }
    assert_eq!(
        errors::validation::VOICE_ACTIVITY_SHARING_ON_COOLDOWN,
        "VOICE_ACTIVITY_SHARING_ON_COOLDOWN"
    );
    assert_eq!(errors::validation::INVALID_CODE, "INVALID_CODE");
}

/// The vendored OpenAPI document's `components.schemas`.
fn schemas() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("spec/openapi.json");
    let text = std::fs::read_to_string(&path).expect("vendored document");
    let document: Value = serde_json::from_str(&text).expect("document parses");
    document["components"]["schemas"].clone()
}

#[test]
fn members_match_the_vendored_document() {
    // (fixture, schema, model members the schema lacks). Arrays are checked on their first
    // element. `POST /users/@me/delete` has no answer body on the fork, so
    // `AccountDeleteResponse` is not here.
    let table: &[(&str, &str, &[&str])] = &[
        (
            "password_change_request.json",
            "UserPasswordUpdateRequest",
            &[],
        ),
        ("password_change.json", "UserPasswordUpdateResponse", &[]),
        ("recovery_kit_status.json", "RecoveryKitStatusResponse", &[]),
        (
            "recovery_kit_created.json",
            "RecoveryKitCreateResponse",
            &[],
        ),
        ("sessions.json", "AuthSessionResponse", &[]),
        (
            "sessions_logout_request.json",
            "LogoutAuthSessionsWithVerificationRequest",
            &[],
        ),
        ("totp_enable_request.json", "EnableMfaTotpRequest", &[]),
        ("totp_disable_request.json", "DisableTotpRequest", &[]),
        ("backup_codes_request.json", "MfaBackupCodesRequest", &[]),
        ("backup_codes.json", "MfaBackupCodesResponse", &[]),
        ("passkeys.json", "WebAuthnCredentialResponse", &[]),
        (
            "passkey_rename_request.json",
            "WebAuthnCredentialUpdateRequest",
            &[],
        ),
        ("authorizations.json", "OAuth2AuthorizationResponse", &[]),
        (
            "authorizations_revoke_request.json",
            "OAuth2AuthorizationsBulkRevokeRequest",
            &[],
        ),
        (
            "voice_activity_sharing_request.json",
            "VoiceActivitySharingUpdateRequest",
            &[],
        ),
        ("harvest_created.json", "HarvestCreationResponseSchema", &[]),
        ("harvest_latest.json", "HarvestStatusResponseSchema", &[]),
        ("harvest_download.json", "HarvestDownloadUrlResponse", &[]),
        (
            "harvest_filtered_request.json",
            "HarvestSelfDataRequest",
            &[],
        ),
        (
            "bulk_delete_request.json",
            "BulkDeleteSelfMessagesRequest",
            &[],
        ),
    ];
    let schemas = schemas();
    for (file, schema_name, extra) in table {
        let schema = &schemas[*schema_name];
        assert!(schema.is_object(), "{schema_name} is not in the document");
        let properties: BTreeSet<&str> = schema["properties"]
            .as_object()
            .unwrap_or_else(|| panic!("{schema_name} has properties"))
            .keys()
            .map(String::as_str)
            .collect();
        let value = fixture(file);
        let instance = if value.is_array() {
            value[0].clone()
        } else {
            value
        };
        let members: BTreeSet<&str> = instance
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        for member in &members {
            assert!(
                properties.contains(member) || extra.contains(member),
                "{file}: `{member}` is not a property of {schema_name}"
            );
        }
        for required in schema["required"].as_array().into_iter().flatten() {
            let required = required.as_str().unwrap();
            assert!(
                members.contains(required),
                "{file}: required `{required}` of {schema_name} is missing"
            );
        }
    }
}

#[test]
fn user_private_reads_the_account_members() {
    let me: UserPrivate = parse("user_me_account.json");
    let at = |text: &str| text.parse::<Timestamp>().unwrap();
    assert_eq!(
        me.password_last_changed_at,
        Some(at("2026-11-01T10:00:00.000Z"))
    );
    assert_eq!(
        me.last_voice_activity_sharing_change_at,
        Some(at("2026-11-21T09:30:00.000Z"))
    );
    assert_eq!(me.has_password, Some(true));
    // An authenticator type this client does not know is kept, and written back.
    assert_eq!(
        me.authenticator_types,
        vec![
            AuthenticatorType::Totp,
            AuthenticatorType::WebAuthn,
            AuthenticatorType::Unknown(7)
        ]
    );
    assert_eq!(
        me.pending_bulk_message_deletion,
        Some(Box::new(PendingBulkMessageDeletion {
            scheduled_at: at("2026-11-22T08:00:00.000Z"),
            channel_count: 3,
            message_count: 120,
        }))
    );

    // An older payload without any of them still decodes, to the empty values.
    let mut older = fixture("user_me_account.json");
    for member in [
        "password_last_changed_at",
        "last_voice_activity_sharing_change_at",
        "has_password",
        "authenticator_types",
        "pending_bulk_message_deletion",
    ] {
        older.as_object_mut().unwrap().remove(member);
    }
    let old: UserPrivate = serde_json::from_value(older.clone()).expect("older payload");
    assert_eq!(old.password_last_changed_at, None);
    assert_eq!(old.last_voice_activity_sharing_change_at, None);
    assert_eq!(old.has_password, None);
    assert!(old.authenticator_types.is_empty());
    assert_eq!(old.pending_bulk_message_deletion, None);
    assert_eq!(
        serde_json::to_value(&old).unwrap(),
        older,
        "nothing is invented"
    );

    // `null`, as the server sends while unset, reads the same.
    let mut nulled = fixture("user_me_account.json");
    for member in [
        "password_last_changed_at",
        "last_voice_activity_sharing_change_at",
        "pending_bulk_message_deletion",
    ] {
        nulled[member] = Value::Null;
    }
    let nulled: UserPrivate = serde_json::from_value(nulled).expect("nulls");
    assert_eq!(nulled.pending_bulk_message_deletion, None);
    assert_eq!(nulled.password_last_changed_at, None);
}

/// Official fluxer #4953: the own user says when the account is deleted. Absent (an older
/// server), `null` and a value that is not a time all read as no deletion.
#[test]
fn user_private_pending_deletion() {
    let user = |value: Option<Value>| -> UserPrivate {
        let mut me = fixture("user_me_account.json");
        if let Some(value) = value {
            me["pending_deletion_at"] = value;
        }
        serde_json::from_value(me).expect("the user reads")
    };

    let pending = user(Some(json!("2026-12-30T12:00:00.000Z")));
    let at: Timestamp = "2026-12-30T12:00:00.000Z".parse().unwrap();
    assert_eq!(pending.pending_deletion_at, Some(at));
    assert_eq!(
        serde_json::to_value(&pending).unwrap()["pending_deletion_at"],
        json!("2026-12-30T12:00:00.000Z")
    );

    for value in [None, Some(Value::Null), Some(json!("soon")), Some(json!(7))] {
        let me = user(value.clone());
        assert_eq!(me.pending_deletion_at, None, "{value:?}");
        assert_eq!(
            serde_json::to_value(&me).unwrap(),
            fixture("user_me_account.json"),
            "nothing is invented for {value:?}"
        );
    }
}
