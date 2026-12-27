//! Community profiles plan Task 5 (#1092; spec §5.3–§5.6): the community draft, filled from
//! the server, edited under the account's rights, and its save's request.

use flaxative_core::admin::form::{Form, ImageValue};
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::profile_edit::community::draft::{
    CommunityRights, avatar_dropped, dirty, edit, flags, from_profile, request, with_member,
};
use flaxative_core::profile_edit::community::{
    AssetChoice, AssetMode, CommunityDraft, CommunityField,
};
use flaxative_core::profile_edit::{ImageNotice, ImageSlot, ProfileAction, ProfileLimits};
use fluxer_proto::models::MemberProfilePatch;
use fluxer_proto::{GuildMember, UserProfileResponse};
use proptest::prelude::*;
use serde_json::{Value, json};

/// The own user of the fixtures.
const ME: &str = "1533492756723935786";

/// A text that must never appear in a `Debug` output.
const MARK: &str = "ZZ-SECRET-MARK";

fn user() -> Value {
    json!({ "id": ME, "username": "charles", "discriminator": "0001", "flags": 0 })
}

fn member(fields: Value) -> Value {
    let mut member = json!({
        "user": user(),
        "roles": [],
        "joined_at": "2026-10-02T18:04:11.000Z",
    });
    for (key, value) in fields.as_object().expect("an object") {
        member[key] = value.clone();
    }
    member
}

/// A profile answer with this member and member profile (`None`: the key is absent).
fn profile(member_fields: Option<Value>, member_profile: Option<Value>) -> UserProfileResponse {
    let mut answer = json!({
        "user": user(),
        "user_profile": { "bio": "global bio", "pronouns": "they/them", "banner": null,
                          "banner_color": null, "accent_color": 0x0011_2233 },
        "profile_badges": [],
        "operator_pass_since": null,
        "timezone_offset": null,
    });
    if let Some(fields) = member_fields {
        answer["guild_member"] = member(fields);
    }
    if let Some(profile) = member_profile {
        answer["guild_member_profile"] = profile;
    }
    serde_json::from_value(answer).expect("profile answer")
}

fn empty_member_profile() -> Value {
    json!({ "bio": null, "pronouns": null, "banner": null, "accent_color": null })
}

fn file(id: u64, content_type: &str, size: u64) -> FileRef {
    FileRef {
        id,
        source: FileSource::Clipboard(id),
        name: format!("picture-{id}"),
        size,
        content_type: content_type.to_owned(),
    }
}

fn png(id: u64) -> FileRef {
    file(id, "image/png", 1000)
}

fn gif(id: u64) -> FileRef {
    file(id, "image/gif", 1000)
}

fn limits(banner: bool, animated_avatar: bool) -> ProfileLimits {
    ProfileLimits {
        banner,
        animated_avatar,
        ..ProfileLimits::default()
    }
}

/// Everything allowed, banners included.
fn all_rights() -> CommunityRights {
    CommunityRights {
        per_guild: true,
        avatar: true,
        nickname: true,
        limits: limits(true, true),
    }
}

fn server_hash(hash: &str) -> AssetChoice {
    AssetChoice::Custom(ImageValue::Server(Some(hash.to_owned())))
}

fn picked(file: FileRef) -> AssetChoice {
    AssetChoice::Custom(ImageValue::Picked(file))
}

#[test]
fn filling() {
    // The flag wins over the hash; a hash without the flag is the community's own; neither is
    // the global one. Unknown bits (4, 8) are ignored.
    let cases = [
        (json!(null), json!(null), AssetChoice::Inherit),
        (json!("avhash"), json!(null), server_hash("avhash")),
        (json!("avhash"), json!(1), AssetChoice::Unset),
        (json!(null), json!(1), AssetChoice::Unset),
        (json!("avhash"), json!(6), server_hash("avhash")),
        (json!(null), json!(8), AssetChoice::Inherit),
    ];
    for (hash, flags, avatar) in cases {
        let answer = profile(
            Some(json!({ "avatar": hash, "profile_flags": flags })),
            Some(empty_member_profile()),
        );
        let draft = from_profile(&answer, None).expect("a draft");
        assert_eq!(draft.avatar, avatar, "avatar {hash} flags {flags}");
    }

    // The banner: the member's hash, else the member profile's; the flag wins.
    let banner = |member_banner: Value, profile_banner: Value, flags: Value| {
        let answer = profile(
            Some(json!({ "banner": member_banner, "profile_flags": flags })),
            Some(
                json!({ "bio": null, "pronouns": null, "banner": profile_banner,
                         "accent_color": null }),
            ),
        );
        from_profile(&answer, None).expect("a draft").banner
    };
    assert_eq!(banner(json!("m"), json!("p"), json!(0)), server_hash("m"));
    assert_eq!(
        banner(json!(null), json!("p"), json!(null)),
        server_hash("p")
    );
    assert_eq!(
        banner(json!(null), json!(null), json!(null)),
        AssetChoice::Inherit
    );
    assert_eq!(banner(json!("m"), json!("p"), json!(2)), AssetChoice::Unset);
    assert_eq!(
        banner(json!(null), json!(null), json!(3)),
        AssetChoice::Unset
    );

    // The texts; the colour from the community, else the global one.
    let answer = profile(
        Some(json!({ "nick": "Chuck" })),
        Some(
            json!({ "bio": "community bio", "pronouns": "he/him", "banner": null,
                     "accent_color": 0x00ab_cdef }),
        ),
    );
    let draft = from_profile(&answer, Some(0x0011_2233)).expect("a draft");
    assert_eq!(draft.nick, "Chuck");
    assert_eq!(draft.bio, "community bio");
    assert_eq!(draft.pronouns, "he/him");
    assert_eq!(draft.accent_color, Some(0x00ab_cdef));

    let answer = profile(Some(json!({})), Some(empty_member_profile()));
    let draft = from_profile(&answer, Some(0x0011_2233)).expect("a draft");
    assert_eq!(draft.nick, "");
    assert_eq!(draft.bio, "");
    assert_eq!(draft.pronouns, "");
    assert_eq!(draft.accent_color, Some(0x0011_2233));
    assert_eq!(
        from_profile(&answer, None).expect("a draft").accent_color,
        None
    );

    // Without a member or a member profile there is nothing to edit.
    assert_eq!(from_profile(&profile(Some(json!({})), None), None), None);
    assert_eq!(
        from_profile(&profile(None, Some(empty_member_profile())), None),
        None
    );
    assert_eq!(from_profile(&profile(None, None), None), None);
}

#[test]
fn with_member_takes_the_member_and_keeps_the_texts() {
    let old = CommunityDraft {
        nick: "old".to_owned(),
        pronouns: "he/him".to_owned(),
        bio: "bio".to_owned(),
        accent_color: Some(1),
        avatar: AssetChoice::Inherit,
        banner: AssetChoice::Inherit,
    };
    let first: GuildMember = serde_json::from_value(member(json!({
        "nick": "new", "avatar": "av", "banner": "bn", "profile_flags": 2,
    })))
    .expect("member");
    let draft = with_member(&old, &first, Some(0x0011_2233));
    assert_eq!(
        draft,
        CommunityDraft {
            nick: "new".to_owned(),
            pronouns: "he/him".to_owned(),
            bio: "bio".to_owned(),
            accent_color: Some(0x0011_2233),
            avatar: server_hash("av"),
            banner: AssetChoice::Unset,
        }
    );
    let second: GuildMember =
        serde_json::from_value(member(json!({ "accent_color": 7 }))).expect("member");
    let draft = with_member(&old, &second, Some(0x0011_2233));
    assert_eq!(draft.nick, "");
    assert_eq!(draft.accent_color, Some(7));
    assert_eq!(draft.avatar, AssetChoice::Inherit);
}

#[test]
fn edits_and_cuts() {
    let rights = CommunityRights {
        limits: ProfileLimits {
            bio_max: 10,
            ..limits(true, true)
        },
        ..all_rights()
    };
    let mut draft = CommunityDraft::default();
    let apply = |draft: &mut CommunityDraft, field: CommunityField| {
        edit(draft, &field, &rights).expect("accepted");
    };

    apply(&mut draft, CommunityField::Nick("n".repeat(40)));
    assert_eq!(draft.nick, "n".repeat(32));
    // A character of two UTF-16 units is never cut in half.
    apply(
        &mut draft,
        CommunityField::Nick(format!("{}😀", "n".repeat(31))),
    );
    assert_eq!(draft.nick, "n".repeat(31));

    apply(&mut draft, CommunityField::Pronouns("p".repeat(50)));
    assert_eq!(draft.pronouns, "p".repeat(40));

    apply(&mut draft, CommunityField::Bio("b".repeat(50)));
    assert_eq!(draft.bio, "b".repeat(10));
    apply(
        &mut draft,
        CommunityField::Bio(format!("{}😀", "b".repeat(9))),
    );
    assert_eq!(draft.bio, "b".repeat(9));

    apply(&mut draft, CommunityField::AccentColor(Some(0xff12_3456)));
    assert_eq!(draft.accent_color, Some(0x0012_3456));
    apply(&mut draft, CommunityField::AccentColor(None));
    assert_eq!(draft.accent_color, None);
}

#[test]
fn bio_max_is_at_most_the_member_schema() {
    let rights = |bio_max| CommunityRights {
        limits: ProfileLimits {
            bio_max,
            ..ProfileLimits::default()
        },
        ..all_rights()
    };
    assert_eq!(rights(1024).bio_max(), 320);
    assert_eq!(rights(160).bio_max(), 160);
    let mut draft = CommunityDraft::default();
    edit(
        &mut draft,
        &CommunityField::Bio("b".repeat(1000)),
        &rights(1024),
    )
    .expect("accepted");
    assert_eq!(draft.bio.len(), 320);
}

#[test]
fn custom_rights() {
    let rights = |per_guild, banner| CommunityRights {
        per_guild,
        avatar: true,
        nickname: true,
        limits: limits(banner, false),
    };
    assert!(rights(true, false).custom_avatar());
    assert!(rights(false, false).custom_avatar());
    let unverified = CommunityRights {
        avatar: false,
        ..all_rights()
    };
    assert!(!unverified.custom_avatar() && unverified.custom_banner());
    assert!(rights(true, true).custom_banner());
    assert!(!rights(true, false).custom_banner());
    assert!(!rights(false, true).custom_banner());
}

#[test]
fn dirty_after_trimming() {
    let server = CommunityDraft {
        nick: "Chuck".to_owned(),
        pronouns: "he/him".to_owned(),
        bio: "bio".to_owned(),
        ..CommunityDraft::default()
    };
    let mut form = Form::new(server);
    assert!(!dirty(&form));
    form.draft.nick = "  Chuck ".to_owned();
    form.draft.pronouns = "he/him\n".to_owned();
    form.draft.bio = " bio".to_owned();
    assert!(!dirty(&form));
    form.draft.bio = "bio!".to_owned();
    assert!(dirty(&form));
    form.draft.bio = "bio".to_owned();
    form.draft.avatar = AssetChoice::Unset;
    assert!(dirty(&form));
}

#[test]
fn mode_edits() {
    let rights = all_rights();
    let mut draft = CommunityDraft {
        avatar: server_hash("av"),
        banner: server_hash("bn"),
        ..CommunityDraft::default()
    };
    edit(
        &mut draft,
        &CommunityField::AvatarMode(AssetMode::Custom),
        &rights,
    )
    .expect("ok");
    edit(
        &mut draft,
        &CommunityField::BannerMode(AssetMode::Custom),
        &rights,
    )
    .expect("ok");
    assert_eq!(
        draft.avatar,
        server_hash("av"),
        "Custom waits for the picture"
    );
    assert_eq!(draft.banner, server_hash("bn"));

    edit(
        &mut draft,
        &CommunityField::AvatarMode(AssetMode::Unset),
        &rights,
    )
    .expect("ok");
    edit(
        &mut draft,
        &CommunityField::BannerMode(AssetMode::Inherit),
        &rights,
    )
    .expect("ok");
    assert_eq!(draft.avatar, AssetChoice::Unset);
    assert_eq!(draft.banner, AssetChoice::Inherit);
    // From Unset or Inherit, Custom still waits.
    edit(
        &mut draft,
        &CommunityField::AvatarMode(AssetMode::Custom),
        &rights,
    )
    .expect("ok");
    assert_eq!(draft.avatar, AssetChoice::Unset);

    edit(&mut draft, &CommunityField::Avatar(png(1)), &rights).expect("accepted");
    edit(&mut draft, &CommunityField::Banner(png(2)), &rights).expect("accepted");
    assert_eq!(draft.avatar, picked(png(1)));
    assert_eq!(draft.banner, picked(png(2)));

    // A refused picture leaves the draft and says why.
    let before = draft.clone();
    let big = file(3, "image/png", ProfileLimits::default().avatar_max + 1);
    assert_eq!(
        edit(&mut draft, &CommunityField::Avatar(big), &rights),
        Err(ImageNotice::TooLarge {
            slot: ImageSlot::Avatar,
            max: ProfileLimits::default().avatar_max,
        })
    );
    assert_eq!(
        edit(
            &mut draft,
            &CommunityField::Banner(file(4, "text/plain", 10)),
            &rights
        ),
        Err(ImageNotice::InvalidImage {
            slot: ImageSlot::Banner
        })
    );
    let still = CommunityRights {
        limits: limits(true, false),
        ..rights
    };
    assert_eq!(
        edit(&mut draft, &CommunityField::Avatar(gif(5)), &still),
        Err(ImageNotice::AnimatedAvatarNotAllowed)
    );
    assert_eq!(draft, before);
    // A still avatar needs no animated-avatar grant (Q3).
    edit(&mut draft, &CommunityField::Avatar(png(6)), &still).expect("accepted");
    assert_eq!(draft.avatar, picked(png(6)));
}

#[test]
fn dropped_members_cannot_become_dirty() {
    let server = CommunityDraft {
        nick: "Chuck".to_owned(),
        pronouns: "he/him".to_owned(),
        bio: "bio".to_owned(),
        accent_color: Some(5),
        avatar: server_hash("av"),
        banner: AssetChoice::Inherit,
    };
    let forbidden = [
        CommunityField::Bio("other".to_owned()),
        CommunityField::AccentColor(Some(9)),
        CommunityField::AccentColor(None),
        CommunityField::Banner(png(2)),
    ];

    // Without per-community profiles: the bio, the colour and the banner change nothing.
    let rights = CommunityRights {
        per_guild: false,
        ..all_rights()
    };
    let mut form = Form::new(server.clone());
    for field in &forbidden {
        edit(&mut form.draft, field, &rights).expect("nothing to refuse");
    }
    assert!(!dirty(&form));
    let (patch, avatar, banner) = request(&form.draft, &form.server, None);
    assert!(patch.is_empty() && avatar.is_none() && banner.is_none());
    // A static avatar does, and travels alone; an animated one still needs its own grant.
    edit(&mut form.draft, &CommunityField::Avatar(png(1)), &rights).expect("accepted");
    let (patch, avatar, banner) = request(&form.draft, &form.server, None);
    assert!(patch.is_empty() && banner.is_none());
    assert_eq!(avatar, Some(png(1)));
    let free = CommunityRights {
        limits: limits(false, false),
        ..rights
    };
    assert_eq!(
        edit(&mut form.draft, &CommunityField::Avatar(gif(2)), &free),
        Err(ImageNotice::AnimatedAvatarNotAllowed)
    );
    assert_eq!(form.draft.avatar, picked(png(1)));
    // While both modes that need no picture still apply, and the nickname and pronouns.
    edit(
        &mut form.draft,
        &CommunityField::AvatarMode(AssetMode::Inherit),
        &rights,
    )
    .expect("ok");
    edit(
        &mut form.draft,
        &CommunityField::BannerMode(AssetMode::Unset),
        &rights,
    )
    .expect("ok");
    edit(
        &mut form.draft,
        &CommunityField::Nick("Charles".to_owned()),
        &rights,
    )
    .expect("ok");
    edit(
        &mut form.draft,
        &CommunityField::Pronouns("they".to_owned()),
        &rights,
    )
    .expect("ok");
    assert_eq!(form.draft.avatar, AssetChoice::Inherit);
    assert_eq!(form.draft.banner, AssetChoice::Unset);
    assert_eq!(form.draft.nick, "Charles");
    assert_eq!(form.draft.pronouns, "they");
    assert_eq!(form.draft.avatar.mode(), AssetMode::Inherit);
    let (patch, _, _) = request(&form.draft, &form.server, None);
    assert!(patch.bio.is_none() && patch.accent_color.is_none());

    // Without the nickname permission the nickname changes nothing.
    let rights = CommunityRights {
        nickname: false,
        ..all_rights()
    };
    let mut form = Form::new(server.clone());
    edit(
        &mut form.draft,
        &CommunityField::Nick("Other".to_owned()),
        &rights,
    )
    .expect("ok");
    assert!(!dirty(&form));

    // Without banners a picked banner changes nothing (and the avatar still may).
    let rights = CommunityRights {
        limits: limits(false, true),
        ..all_rights()
    };
    let mut form = Form::new(server.clone());
    edit(&mut form.draft, &CommunityField::Banner(png(2)), &rights).expect("nothing to refuse");
    assert!(!dirty(&form));
    edit(&mut form.draft, &CommunityField::Avatar(png(1)), &rights).expect("accepted");
    assert_eq!(form.draft.avatar, picked(png(1)));

    // An unverified account: no new avatar, while removing or hiding it still applies.
    let rights = CommunityRights {
        avatar: false,
        ..all_rights()
    };
    let mut form = Form::new(server);
    edit(&mut form.draft, &CommunityField::Avatar(png(1)), &rights).expect("nothing to refuse");
    assert!(!dirty(&form));
    for (mode, choice) in [
        (AssetMode::Inherit, AssetChoice::Inherit),
        (AssetMode::Unset, AssetChoice::Unset),
    ] {
        edit(&mut form.draft, &CommunityField::AvatarMode(mode), &rights).expect("ok");
        assert_eq!(form.draft.avatar, choice);
        let (patch, avatar, _) = request(&form.draft, &form.server, None);
        assert_eq!((patch.avatar, avatar), (Some(None), None));
    }
}

#[test]
fn a_dropped_avatar_is_told_from_a_saved_one() {
    let old = server_hash("a_old");
    let new = picked(png(1));
    let global = AssetChoice::Inherit;
    // (before, sent, after, with per-community profiles, without)
    let cases = [
        (&global, &new, &global, true, true),
        (&old, &new, &global, true, true),
        (&global, &new, &server_hash("new"), false, false),
        (&old, &new, &server_hash("new"), false, false),
        // The old picture again: the same file sent once more, or an older instance's drop.
        (&old, &new, &old, false, true),
        (&old, &new, &server_hash("old"), false, true),
        // A removal that did not happen, and one that did.
        (&old, &global, &old, true, true),
        (&old, &global, &global, false, false),
        (&old, &AssetChoice::Unset, &AssetChoice::Unset, false, false),
        // The avatar was not part of the save.
        (&old, &old, &old, false, false),
        (&old, &old, &global, false, false),
    ];
    for (index, (before, sent, after, with, without)) in cases.into_iter().enumerate() {
        assert_eq!(avatar_dropped(before, sent, after, true), with, "{index}");
        assert_eq!(
            avatar_dropped(before, sent, after, false),
            without,
            "{index}"
        );
    }
}

/// What the request carries for one picture.
#[derive(Debug, PartialEq, Eq)]
enum Sent {
    Absent,
    Null,
    File,
}

#[test]
fn request_for_every_choice_transition() {
    let servers = [AssetChoice::Inherit, server_hash("old"), AssetChoice::Unset];
    let drafts = [AssetChoice::Inherit, picked(png(1)), AssetChoice::Unset];
    for avatar_side in [true, false] {
        for server_choice in &servers {
            for draft_choice in &drafts {
                let (server, draft) = if avatar_side {
                    (
                        CommunityDraft {
                            avatar: server_choice.clone(),
                            ..CommunityDraft::default()
                        },
                        CommunityDraft {
                            avatar: draft_choice.clone(),
                            ..CommunityDraft::default()
                        },
                    )
                } else {
                    (
                        CommunityDraft {
                            banner: server_choice.clone(),
                            ..CommunityDraft::default()
                        },
                        CommunityDraft {
                            banner: draft_choice.clone(),
                            ..CommunityDraft::default()
                        },
                    )
                };
                let (patch, avatar, banner) = request(&draft, &server, None);
                let (member, file, other_member, other_file) = if avatar_side {
                    (&patch.avatar, avatar, &patch.banner, banner)
                } else {
                    (&patch.banner, banner, &patch.avatar, avatar)
                };
                let sent = match (member, &file) {
                    (None, None) => Sent::Absent,
                    (Some(None), None) => Sent::Null,
                    (None, Some(_)) => Sent::File,
                    other => panic!("unexpected {other:?}"),
                };
                let expected = if server_choice == draft_choice {
                    Sent::Absent
                } else if draft_choice.mode() == AssetMode::Custom {
                    Sent::File
                } else {
                    Sent::Null
                };
                let what = format!(
                    "{} {:?} -> {:?}",
                    if avatar_side { "avatar" } else { "banner" },
                    server_choice.mode(),
                    draft_choice.mode()
                );
                assert_eq!(sent, expected, "{what}");
                assert!(other_member.is_none() && other_file.is_none(), "{what}");
                let draft_flags = flags(&draft);
                let expected_flags = (draft_flags != flags(&server))
                    .then_some((draft_flags != 0).then_some(draft_flags));
                assert_eq!(patch.profile_flags, expected_flags, "{what}");
            }
        }
    }

    // The flags as numbers: both unset, then one of them.
    let both = CommunityDraft {
        avatar: AssetChoice::Unset,
        banner: AssetChoice::Unset,
        ..CommunityDraft::default()
    };
    assert_eq!(flags(&both), 3);
    let (patch, ..) = request(&both, &CommunityDraft::default(), None);
    assert_eq!(patch.profile_flags, Some(Some(3)));
    let (patch, ..) = request(&CommunityDraft::default(), &both, None);
    assert_eq!(patch.profile_flags, Some(None));
    let only_banner = CommunityDraft {
        banner: AssetChoice::Unset,
        ..CommunityDraft::default()
    };
    let (patch, ..) = request(&only_banner, &both, None);
    assert_eq!(patch.profile_flags, Some(Some(2)));
    assert_eq!(patch.avatar, Some(None));
    assert_eq!(patch.banner, None);
    // A new picture over another new picture's server hash is the file again.
    let (patch, avatar, _) = request(
        &CommunityDraft {
            avatar: picked(png(9)),
            ..CommunityDraft::default()
        },
        &CommunityDraft {
            avatar: server_hash("old"),
            ..CommunityDraft::default()
        },
        None,
    );
    assert_eq!(avatar, Some(png(9)));
    assert_eq!(patch.profile_flags, None);
}

#[test]
fn accent_colour_rule() {
    let global = Some(0x0011_2233);
    let server = CommunityDraft {
        accent_color: Some(0x00ab_cdef),
        ..CommunityDraft::default()
    };
    let with = |accent_color| CommunityDraft {
        accent_color,
        ..CommunityDraft::default()
    };
    assert_eq!(
        request(&with(global), &server, global).0.accent_color,
        Some(None)
    );
    assert_eq!(
        request(&with(None), &server, global).0.accent_color,
        Some(None)
    );
    assert_eq!(
        request(&with(Some(0x0044_5566)), &server, global)
            .0
            .accent_color,
        Some(Some(0x0044_5566))
    );
    assert_eq!(request(&server, &server, global).0.accent_color, None);
    // Without a global colour, any colour is the community's own.
    assert_eq!(
        request(&with(Some(0x0011_2233)), &server, None)
            .0
            .accent_color,
        Some(Some(0x0011_2233))
    );
}

#[test]
fn texts_in_the_request() {
    let server = CommunityDraft {
        nick: "Chuck".to_owned(),
        pronouns: "he/him".to_owned(),
        bio: "bio".to_owned(),
        ..CommunityDraft::default()
    };
    let draft = CommunityDraft {
        nick: "  Charles ".to_owned(),
        pronouns: "   ".to_owned(),
        bio: " bio\n".to_owned(),
        ..CommunityDraft::default()
    };
    let (patch, avatar, banner) = request(&draft, &server, None);
    assert_eq!(
        patch,
        MemberProfilePatch {
            nick: Some(Some("Charles".to_owned())),
            pronouns: Some(None),
            ..MemberProfilePatch::default()
        }
    );
    assert!(avatar.is_none() && banner.is_none());
}

#[test]
fn debug_shows_a_picked_file_without_its_name() {
    let marked = FileRef {
        id: 7,
        source: FileSource::Clipboard(7),
        name: format!("{MARK}.png"),
        size: 1234,
        content_type: "image/png".to_owned(),
    };
    let draft = CommunityDraft {
        avatar: picked(marked.clone()),
        banner: server_hash("bn"),
        ..CommunityDraft::default()
    };
    let outputs = [
        format!("{:?}", picked(marked.clone())),
        format!("{draft:?}"),
        format!("{:?}", Form::new(draft.clone())),
        format!("{:?}", CommunityField::Avatar(marked.clone())),
        format!("{:?}", CommunityField::Banner(marked.clone())),
        format!(
            "{:?}",
            ProfileAction::Community(CommunityField::Avatar(marked))
        ),
    ];
    for output in &outputs {
        assert!(!output.contains(MARK), "{output}");
        assert!(output.contains("<file, 1234 bytes>"), "{output}");
    }
    assert_eq!(format!("{:?}", AssetChoice::Inherit), "Inherit");
    assert_eq!(format!("{:?}", AssetChoice::Unset), "Unset");
    assert_eq!(
        format!("{:?}", server_hash("bn")),
        "Custom(Server(Some(\"bn\")))"
    );
}

// The property test: a model of the server, the edits, the request applied, filled again.

/// What the server keeps of the member (the member profile mirrors it).
#[derive(Clone, Debug)]
struct ServerModel {
    nick: Option<String>,
    pronouns: Option<String>,
    bio: Option<String>,
    accent: Option<u32>,
    avatar: Option<String>,
    banner: Option<String>,
    flags: u32,
}

impl ServerModel {
    fn answer(&self) -> UserProfileResponse {
        profile(
            Some(json!({
                "nick": self.nick, "avatar": self.avatar, "banner": self.banner,
                "accent_color": self.accent, "profile_flags": self.flags,
            })),
            Some(json!({
                "bio": self.bio, "pronouns": self.pronouns, "banner": self.banner,
                "accent_color": self.accent,
            })),
        )
    }

    /// The server's rules for the members that travel; a file becomes a new hash.
    fn apply(
        &mut self,
        patch: &MemberProfilePatch,
        avatar: Option<&FileRef>,
        banner: Option<&FileRef>,
    ) {
        if let Some(nick) = &patch.nick {
            self.nick.clone_from(nick);
        }
        if let Some(pronouns) = &patch.pronouns {
            self.pronouns.clone_from(pronouns);
        }
        if let Some(bio) = &patch.bio {
            self.bio.clone_from(bio);
        }
        if let Some(accent) = patch.accent_color {
            self.accent = accent;
        }
        if let Some(flags) = patch.profile_flags {
            self.flags = flags.unwrap_or(0);
        }
        if patch.avatar == Some(None) {
            self.avatar = None;
        }
        if patch.banner == Some(None) {
            self.banner = None;
        }
        if let Some(file) = avatar {
            self.avatar = Some(format!("new-{}", file.id));
        }
        if let Some(file) = banner {
            self.banner = Some(format!("new-{}", file.id));
        }
    }
}

/// The draft as the server would give it back: texts trimmed, a picked file as its new hash,
/// no colour as the global one.
fn as_saved(draft: &CommunityDraft, global: Option<u32>) -> CommunityDraft {
    let picture = |choice: &AssetChoice| match choice {
        AssetChoice::Custom(ImageValue::Picked(file)) => server_hash(&format!("new-{}", file.id)),
        other => other.clone(),
    };
    CommunityDraft {
        nick: draft.nick.trim().to_owned(),
        pronouns: draft.pronouns.trim().to_owned(),
        bio: draft.bio.trim().to_owned(),
        accent_color: draft.accent_color.or(global),
        avatar: picture(&draft.avatar),
        banner: picture(&draft.banner),
    }
}

fn text() -> impl Strategy<Value = String> {
    prop_oneof![
        Just(String::new()),
        Just("  ".to_owned()),
        Just("Chuck".to_owned()),
        Just(" Chuck ".to_owned()),
        "[a-c é😀]{0,40}",
        "[x]{300,340}",
    ]
}

fn server_text() -> impl Strategy<Value = Option<String>> {
    prop_oneof![
        Just(None),
        Just(Some("Chuck".to_owned())),
        Just(Some("bio".to_owned()))
    ]
}

fn colour() -> impl Strategy<Value = Option<u32>> {
    prop_oneof![
        Just(None),
        Just(Some(0x0011_2233)),
        Just(Some(0x0044_5566)),
        Just(Some(0xff44_5566)),
    ]
}

fn hash() -> impl Strategy<Value = Option<String>> {
    prop_oneof![Just(None), Just(Some("old".to_owned()))]
}

fn server_model() -> impl Strategy<Value = ServerModel> {
    (
        server_text(),
        server_text(),
        server_text(),
        prop_oneof![Just(None), Just(Some(0x0011_2233)), Just(Some(0x0044_5566))],
        hash(),
        hash(),
        0_u32..16,
    )
        .prop_map(
            |(nick, pronouns, bio, accent, avatar, banner, flags)| ServerModel {
                nick,
                pronouns,
                bio,
                accent,
                avatar,
                banner,
                flags,
            },
        )
}

fn mode() -> impl Strategy<Value = AssetMode> {
    prop_oneof![
        Just(AssetMode::Inherit),
        Just(AssetMode::Custom),
        Just(AssetMode::Unset)
    ]
}

fn picture() -> impl Strategy<Value = FileRef> {
    (
        1_u64..1000,
        prop_oneof![
            Just(("image/png", 1000_u64)),
            Just(("image/gif", 1000)),
            Just(("text/plain", 10)),
            Just(("image/png", 20 * 1024 * 1024)),
        ],
    )
        .prop_map(|(id, (content_type, size))| file(id, content_type, size))
}

fn field() -> impl Strategy<Value = CommunityField> {
    prop_oneof![
        text().prop_map(CommunityField::Nick),
        text().prop_map(CommunityField::Pronouns),
        text().prop_map(CommunityField::Bio),
        colour().prop_map(CommunityField::AccentColor),
        mode().prop_map(CommunityField::AvatarMode),
        mode().prop_map(CommunityField::BannerMode),
        picture().prop_map(CommunityField::Avatar),
        picture().prop_map(CommunityField::Banner),
    ]
}

fn rights() -> impl Strategy<Value = CommunityRights> {
    (
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        prop_oneof![Just(10_usize), Just(320), Just(1024)],
    )
        .prop_map(
            |(per_guild, avatar, nickname, banner, animated_avatar, bio_max)| CommunityRights {
                per_guild,
                avatar,
                nickname,
                limits: ProfileLimits {
                    bio_max,
                    ..limits(banner, animated_avatar)
                },
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn request_applied_to_the_server_gives_the_draft(
        mut model in server_model(),
        global in prop_oneof![Just(None), Just(Some(0x0011_2233_u32))],
        rights in rights(),
        fields in proptest::collection::vec(field(), 0..8),
    ) {
        let server = from_profile(&model.answer(), global).expect("a draft");
        let mut form = Form::new(server);
        for field in &fields {
            // A refused picture leaves the draft; that is all a refusal does.
            let before = form.draft.clone();
            if edit(&mut form.draft, field, &rights).is_err() {
                prop_assert_eq!(&form.draft, &before);
            }
        }
        let (patch, avatar, banner) = request(&form.draft, &form.server, global);

        // A member travels exactly when the draft differs from the server's value in it.
        let differs = |draft: &str, server: &str| draft.trim() != server.trim();
        prop_assert_eq!(patch.nick.is_some(), differs(&form.draft.nick, &form.server.nick));
        prop_assert_eq!(patch.pronouns.is_some(), differs(&form.draft.pronouns, &form.server.pronouns));
        prop_assert_eq!(patch.bio.is_some(), differs(&form.draft.bio, &form.server.bio));
        prop_assert_eq!(patch.accent_color.is_some(), form.draft.accent_color != form.server.accent_color);
        prop_assert_eq!(
            patch.avatar.is_some() || avatar.is_some(),
            form.draft.avatar != form.server.avatar
        );
        prop_assert_eq!(
            patch.banner.is_some() || banner.is_some(),
            form.draft.banner != form.server.banner
        );
        // What the server would drop never travels.
        if !rights.per_guild {
            prop_assert!(patch.bio.is_none() && patch.accent_color.is_none());
            prop_assert!(banner.is_none());
        }
        if !rights.avatar {
            prop_assert!(avatar.is_none());
        }
        if !rights.nickname {
            prop_assert!(patch.nick.is_none());
        }
        // Nothing travels exactly when the form is clean.
        let nothing = patch.is_empty() && avatar.is_none() && banner.is_none();
        prop_assert_eq!(nothing, !dirty(&form));

        model.apply(&patch, avatar.as_ref(), banner.as_ref());
        let again = from_profile(&model.answer(), global).expect("a draft");
        prop_assert_eq!(again, as_saved(&form.draft, global));
    }
}
