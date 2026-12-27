//! The verified self-assignable role response surface needed by the member picker.

use fluxer_proto::models::{Guild, guild_features};

#[test]
fn guild_fixture_exposes_configured_role_choices_and_gates() {
    let guild: Guild = serde_json::from_str(include_str!(
        "../../../fixtures/rest/guild_self_assignable_roles.json"
    ))
    .expect("self-assignable role guild fixture");

    assert!(guild.has_feature(guild_features::SELF_ASSIGNABLE_ROLES));
    assert!(guild.has_feature(guild_features::SELF_ASSIGNABLE_ROLES_ENABLED));
    assert_eq!(guild.self_assignable_role_sections.len(), 1);
    let section = &guild.self_assignable_role_sections[0];
    assert_eq!(section.content, "Choose your access");
    assert_eq!(section.max_roles, Some(1));
    assert_eq!(section.roles[0].description, "Read community updates");
    assert_eq!(section.roles[0].id, guild.roles[0].id);
    assert!(!guild.roles[0].managed);
}

#[test]
fn older_guild_payloads_default_new_role_fields() {
    let guild: Guild = serde_json::from_str(
        r#"{"id":"1","name":"g","owner_id":"2","roles":[{"id":"3","name":"r"}]}"#,
    )
    .expect("older payload remains valid");

    assert!(guild.self_assignable_role_sections.is_empty());
    assert!(!guild.roles[0].managed);
}
