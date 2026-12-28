//! Content conversion (Text chat plan, Task 11; spec §6.2 "Content conversion", Review
//! Focus 2): a draft's mention spans, typed `:name:` emoji and emoticons become the wire form
//! the original sends; code spans and fences are left alone; `allowed_mentions` follows the
//! reply toggle; the length is counted in UTF-16 code units.

use flaxative_core::chat::content::{ConvertRules, convert, to_wire, utf16_len};
use flaxative_core::chat::{Draft, EmojiRef, MentionKind, MentionSpan, ReplyTo};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::models::{AllowedMentions, GuildEmoji};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const MODS: Snowflake = Snowflake(1_554_245_932_155_928_576);
const PARTY: Snowflake = Snowflake(1_554_300_000_000_000_001);
const DANCE: Snowflake = Snowflake(1_554_300_000_000_000_002);

fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    let guild = app
        .guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild of the fixture");
    guild.guild.emojis = vec![party(), dance()];
    app
}

fn party() -> GuildEmoji {
    GuildEmoji {
        id: PARTY,
        name: "party_blob".to_owned(),
        animated: false,
    }
}

fn dance() -> GuildEmoji {
    GuildEmoji {
        id: DANCE,
        name: "dance".to_owned(),
        animated: true,
    }
}

fn rules(emoticons: bool) -> ConvertRules {
    ConvertRules {
        custom_emoji: vec![party(), dance()],
        convert_emoticons: emoticons,
    }
}

/// A span over the first occurrence of `display` in `text`.
fn span(text: &str, display: &str, kind: MentionKind) -> MentionSpan {
    let start = text.find(display).expect("display text in the draft");
    MentionSpan {
        start,
        end: start + display.len(),
        kind,
    }
}

#[test]
fn to_wire_cases() {
    struct Case {
        name: &'static str,
        text: &'static str,
        spans: Vec<(&'static str, MentionKind)>,
        emoticons: bool,
        want: &'static str,
    }
    let case = |name, text, spans, emoticons, want| Case {
        name,
        text,
        spans,
        emoticons,
        want,
    };
    let cases = vec![
        case("plain text", "hello there", vec![], false, "hello there"),
        case("trimmed", "  hi  \n", vec![], false, "hi"),
        case(
            "user mention",
            "hey @Ada L. look",
            vec![("@Ada L.", MentionKind::User(ADA))],
            false,
            "hey <@1554240000000000002> look",
        ),
        case(
            "role mention",
            "ping @Moderators",
            vec![("@Moderators", MentionKind::Role(MODS))],
            false,
            "ping <@&1554245932155928576>",
        ),
        case(
            "channel mention",
            "see #general",
            vec![("#general", MentionKind::Channel(TEXT))],
            false,
            "see <#1554245923565993984>",
        ),
        case(
            "everyone span",
            "@everyone hi",
            vec![("@everyone", MentionKind::Everyone)],
            false,
            "@everyone hi",
        ),
        case(
            "here span",
            "@here hi",
            vec![("@here", MentionKind::Here)],
            false,
            "@here hi",
        ),
        case(
            "two spans, text order",
            "@Ada L. and #general",
            vec![
                ("@Ada L.", MentionKind::User(ADA)),
                ("#general", MentionKind::Channel(TEXT)),
            ],
            false,
            "<@1554240000000000002> and <#1554245923565993984>",
        ),
        case(
            "custom emoji span",
            "yay :party_blob:",
            vec![(
                ":party_blob:",
                MentionKind::Emoji(EmojiRef::Custom {
                    id: PARTY,
                    name: "party_blob".to_owned(),
                    animated: false,
                }),
            )],
            false,
            "yay <:party_blob:1554300000000000001>",
        ),
        case(
            "typed custom emoji, usable",
            "yay :party_blob:",
            vec![],
            false,
            "yay <:party_blob:1554300000000000001>",
        ),
        case(
            "typed animated custom emoji",
            ":dance: now",
            vec![],
            false,
            "<a:dance:1554300000000000002> now",
        ),
        case(
            "typed custom emoji not usable stays text",
            "meh :not_ours:",
            vec![],
            false,
            "meh :not_ours:",
        ),
        case(
            "typed unicode emoji",
            "nice :thumbsup:",
            vec![],
            false,
            "nice 👍",
        ),
        case(
            "typed unicode emoji with skin tone",
            ":thumbsup::skin-tone-3:",
            vec![],
            false,
            "👍🏽",
        ),
        case("emoticon on", "hi :)", vec![], true, "hi 🙂"),
        case("emoticon off", "hi :)", vec![], false, "hi :)"),
        case(
            "emoticon inside a word stays",
            "a:)b and x:)",
            vec![],
            true,
            "a:)b and x:)",
        ),
        case(
            "inline code untouched",
            "`:thumbsup: :)` :thumbsup:",
            vec![],
            true,
            "`:thumbsup: :)` 👍",
        ),
        case(
            "code fence untouched",
            "```\n:thumbsup: :) @x\n```\n:)",
            vec![],
            true,
            "```\n:thumbsup: :) @x\n```\n🙂",
        ),
        case(
            "span inside code stays display text",
            "`@Ada L.`",
            vec![("@Ada L.", MentionKind::User(ADA))],
            false,
            "`@Ada L.`",
        ),
        case(
            "url untouched",
            "https://example.org/a:thumbsup:b :)",
            vec![],
            true,
            "https://example.org/a:thumbsup:b 🙂",
        ),
        case(
            "no emoticon inside a markdown link (#347)",
            "[see :) here](https://x) :)",
            vec![],
            true,
            "[see :) here](https://x) 🙂",
        ),
        case(
            "no emoticon inside an image link, nested and escaped brackets",
            "![a [b] \\] :) c](https://x/(y :) z)) :)",
            vec![],
            true,
            "![a [b] \\] :) c](https://x/(y :) z)) 🙂",
        ),
        case(
            "brackets without a destination are text",
            "[note :) ] :)",
            vec![],
            true,
            "[note 🙂 ] 🙂",
        ),
        case(
            "unclosed link is text",
            "[see :) here](https://x",
            vec![],
            true,
            "[see 🙂 here](https://x",
        ),
        case(
            "existing wire form untouched",
            "<:party_blob:1554300000000000001>",
            vec![],
            false,
            "<:party_blob:1554300000000000001>",
        ),
        case(
            "unicode emoji span",
            "x 👍",
            vec![("👍", MentionKind::Emoji(EmojiRef::Unicode("👍".to_owned())))],
            false,
            "x 👍",
        ),
        case(
            "unknown shortcode stays",
            ":nosuchemoji_xyz:",
            vec![],
            false,
            ":nosuchemoji_xyz:",
        ),
    ];
    assert!(cases.len() >= 20);
    for case in cases {
        let spans: Vec<MentionSpan> = case
            .spans
            .into_iter()
            .map(|(display, kind)| span(case.text, display, kind))
            .collect();
        let got = convert(case.text, &spans, &rules(case.emoticons));
        assert_eq!(got, case.want, "{}", case.name);
    }
}

#[test]
fn utf16_length_counts_code_units() {
    assert_eq!(utf16_len("hello"), 5);
    // One astral emoji is two code units, as `String.length`.
    assert_eq!(utf16_len("👍"), 2);
    // Skin tone: two astral code points.
    assert_eq!(utf16_len("👍🏽"), 4);
    // CJK in the BMP: one unit each.
    assert_eq!(utf16_len("漢字"), 2);
    assert_eq!(utf16_len("é"), 1);
}

fn draft(channel_id: Snowflake, text: &str) -> Draft {
    Draft {
        channel_id,
        text: text.to_owned(),
        cursor: text.len(),
        ..Draft::default()
    }
}

#[test]
fn to_wire_uses_the_channel_guild_emoji_and_counts_the_wire_length() {
    let app = app();
    let wire = to_wire(&draft(TEXT, "hi :party_blob:"), &app);
    assert_eq!(wire.content, "hi <:party_blob:1554300000000000001>");
    assert_eq!(wire.length_utf16, wire.content.encode_utf16().count());
    assert_eq!(wire.allowed_mentions, None);

    // In a DM a guild's emoji is not usable (no premium is modelled): it stays text.
    let wire = to_wire(&draft(DM, "hi :party_blob:"), &app);
    assert_eq!(wire.content, "hi :party_blob:");

    // CJK and emoji lengths.
    let wire = to_wire(&draft(TEXT, "漢字 :thumbsup:"), &app);
    assert_eq!(wire.content, "漢字 👍");
    assert_eq!(wire.length_utf16, 5);
}

#[test]
fn allowed_mentions_follow_toggle() {
    let app = app();
    let mut replying = draft(TEXT, "sure");
    replying.reply = Some(ReplyTo {
        message_id: Snowflake(1_554_250_000_000_000_002),
        can_mention: true,
        mention: true,
    });
    assert_eq!(
        to_wire(&replying, &app).allowed_mentions,
        Some(AllowedMentions {
            replied_user: true,
            ..AllowedMentions::default()
        })
    );
    replying.reply = replying.reply.map(|reply| ReplyTo {
        mention: false,
        ..reply
    });
    assert_eq!(
        to_wire(&replying, &app).allowed_mentions,
        Some(AllowedMentions {
            replied_user: false,
            ..AllowedMentions::default()
        })
    );
    replying.reply = Some(ReplyTo {
        message_id: Snowflake(1_554_250_000_000_000_002),
        can_mention: false,
        mention: true,
    });
    assert_eq!(
        to_wire(&replying, &app).allowed_mentions,
        Some(AllowedMentions {
            replied_user: false,
            ..AllowedMentions::default()
        }),
        "stale mention state is clamped for an ineligible target",
    );
    // Without a reply the original sends no `allowed_mentions` at all.
    assert_eq!(to_wire(&draft(TEXT, "sure"), &app).allowed_mentions, None);
}

#[test]
fn emoticons_follow_the_setting() {
    let mut app = app();
    assert_eq!(to_wire(&draft(TEXT, "ok :)"), &app).content, "ok :)");
    app.chat.settings.convert_emoticons = true;
    assert_eq!(to_wire(&draft(TEXT, "ok :)"), &app).content, "ok 🙂");
}
