//! Whole themes through the cascade.

use std::fmt::Write as _;

use super::*;

const GUILD: &str = ".GuildNavbar\\.module__guildNavbarContainer_";
const DM: &str = "[class*='DirectMessageList.module__dmItem_']";
const AVATAR: &str = "[class*='BaseAvatar.module__container_']";

fn environment() -> Environment {
    Environment {
        media: Media {
            viewport: (1280.0, 720.0),
            reduced_motion: false,
            dark: true,
        },
        variables: vec![
            NativeVariable::new("--background-primary", "#101010", true).unwrap(),
            NativeVariable::new("--unused", "1px", false).unwrap(),
        ],
        text: Color::from_rgba8([255, 255, 255, 255]),
    }
}

fn compile(css: &str) -> CompiledTheme {
    let theme = Theme::parse(css).unwrap();
    theme.compile(&environment()).unwrap()
}

fn background(theme: &CompiledTheme, part: Part, states: States) -> [u8; 4] {
    let color = theme.style(part, states).background_color;
    color.map_or([0; 4], Color::to_rgba8)
}

#[test]
fn composer_logical_margin_unset_overrides_physical_defaults() {
    let theme = compile(r#"
        [data-flx="channel.lexical-channel-textarea-content.textarea-outer"] {
            margin: 6px 16px;
            margin-inline: unset !important;
            -webkit-margin-after: unset;
            margin-left: 99px;
        }
    "#);
    let px = |value| Some(Size::Length(Length::px(value)));
    assert_eq!(theme.style(Part::ComposerInput, States::NONE).margin,
        [px(6.0), px(0.0), px(0.0), px(0.0)]);
}

const RED: [u8; 4] = [255, 0, 0, 255];
const LIME: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

#[test]
fn only_what_something_drawn_depends_on_is_used() {
    let theme = compile(&format!(
        "body {{ container-name: body; --a: 4px; --b: 1px; --c: 2px; --d: on;
             --twice: calc(var(--b) * 2) }}
         {GUILD} {{ border-radius: var(--twice); float: var(--c) }}
         @container body style(--d: off) {{ {GUILD} {{ opacity: .5 }} }}"
    ));
    let used = ["--a", "--b", "--c", "--d"].map(|name| theme.uses(name));
    assert_eq!(used, [false, true, false, true]);
}

#[test]
fn a_silent_theme_changes_nothing() {
    let theme = compile("");
    for &part in Part::ALL {
        assert_eq!(theme.style(part, States::HOVER), &Style::default());
    }
    assert_eq!(theme.replaced().count(), 0);
    assert!(theme.coverage.entries.is_empty());
}

#[test]
fn importance_then_specificity_then_order() {
    let body = |css: &str| background(&compile(css), Part::Body, States::NONE);
    assert_eq!(
        body("body { background: red } body { background: lime }"),
        LIME
    );
    assert_eq!(
        body("html body { background: red } body { background: lime }"),
        RED
    );
    assert_eq!(
        body("body { background: red !important } html body { background: lime }"),
        RED
    );
    assert_eq!(
        body(":where(html) body { background: red } body { background: blue }"),
        BLUE
    );
    assert_eq!(body("body { background: red; background: oops }"), RED);
}

#[test]
fn nested_rules_and_states() {
    let theme = compile(&format!(
        "{DM} {{ background: red; &:hover {{ background: lime }}
           &[class*='dmItemSelected_'] {{ background: blue }} }}"
    ));
    assert_eq!(background(&theme, Part::DmItem, States::NONE), RED);
    assert_eq!(background(&theme, Part::DmItem, States::HOVER), LIME);
    let selected = States::SELECTED.union(States::HOVER);
    assert_eq!(background(&theme, Part::DmItem, selected), BLUE);
    assert_eq!(background(&theme, Part::DmList, States::NONE), [0; 4]);
}

#[test]
fn obsolete_dm_row_module_does_not_override_current_hover() {
    let theme = compile(
        "[class*='DMList.module__dmItem_']:hover { background: purple !important } \
        [class*='DMList.module__dmItemSelected_'] { background: purple !important } \
        [class*='DirectMessageList.module__dmItem_']:hover { background: lime }",
    );
    assert_eq!(background(&theme, Part::DmItem, States::HOVER), LIME);
    assert_eq!(background(&theme, Part::DmItem, States::SELECTED), [0; 4]);
}

#[test]
fn relationships_and_negation() {
    let theme = compile(&format!(
        "body > {GUILD} {{ background: red }}
         body {GUILD}:not(.other):is(div, span) {{ background: lime }}
         {GUILD} + div {{ background: blue }}"
    ));
    assert_eq!(background(&theme, Part::GuildNavbar, States::NONE), LIME);
    assert_eq!(theme.coverage.count(Status::Unsupported), 1);
}

#[test]
fn a_name_the_client_does_not_know_selects_nothing() {
    let theme = compile("[class^='GuildNavbar.module__guildNavbarContainer_x7'] { color: red }");
    assert_eq!(theme.style(Part::GuildNavbar, States::NONE).color, None);
    assert_eq!(theme.coverage.count(Status::NoCounterpart), 1);
}

#[test]
fn theme_font_variables_resolve_families() {
    let theme =
        compile(":root { --font-sans: 'DM Sans', sans-serif; --font-mono: 'DM Mono', monospace; }");
    assert_eq!(
        theme.font_families(Part::Body, "--font-sans"),
        ["DM Sans", "sans-serif"]
    );
    assert_eq!(
        theme.font_families(Part::Body, "--font-mono"),
        ["DM Mono", "monospace"]
    );
}

#[test]
fn variables_are_inherited_and_fall_back() {
    let theme = compile(&format!(
        ":root {{ --a: red; --b: var(--a) }} body {{ --a: blue }}
         {GUILD} {{ background: var(--b) }}
         {DM} {{ background: var(--missing, var(--a)) }}"
    ));
    // `--b` was computed on the root, before `body` changed `--a`.
    assert_eq!(background(&theme, Part::GuildNavbar, States::NONE), RED);
    assert_eq!(background(&theme, Part::DmItem, States::NONE), BLUE);
}

#[test]
fn a_failing_variable_unsets_instead_of_leaving_the_rule_before() {
    let theme = compile(
        ":root { --rgb: rgb(1, 2, 3) }
         body { background: red; background: rgba(var(--rgb), .8) }
         html { background: red; background: var(--missing) }",
    );
    for part in [Part::Body, Part::Html] {
        assert_eq!(
            theme.style(part, States::NONE).background_color,
            Some(Color::TRANSPARENT)
        );
    }
    assert_eq!(theme.coverage.count(Status::Invalid), 2);
}

#[test]
fn cycles_are_invalid_and_what_reads_them_can_fall_back() {
    let theme = compile(
        ":root { --a: var(--b); --b: var(--c, var(--a)); --c: 1px; --d: var(--a, lime);
           --e: var(--e) }
         body { background: var(--d) }",
    );
    for name in ["--a", "--b", "--e"] {
        assert_eq!(theme.variable(Part::Body, name), None, "{name}");
    }
    assert_eq!(background(&theme, Part::Body, States::NONE), LIME);
}

#[test]
fn variables_cannot_explode() {
    let mut css = String::from(":root { --v0: 1px 1px 1px 1px; --d0: 1px;");
    for i in 1..200 {
        let v = i - 1;
        write!(css, "--v{i}: var(--v{v}) var(--v{v}) var(--v{v});").unwrap();
        write!(css, "--d{i}: calc((((((((var(--d{v})))))))));").unwrap();
    }
    css.push_str("} body { width: var(--d199) }");
    let theme = compile(&css);
    assert!(theme.variable(Part::Body, "--v3").is_some());
    assert!(theme.variable(Part::Body, "--d3").is_some());
    assert_eq!(theme.variable(Part::Body, "--v199"), None);
    assert_eq!(theme.variable(Part::Body, "--d199"), None);
}

#[test]
fn a_long_chain_of_variables_gives_the_same_each_time() {
    let mut css = String::from(":root { --c0: 1px;");
    for i in 1..200 {
        write!(css, "--c{i}: var(--c{});", i - 1).unwrap();
    }
    css.push('}');
    for _ in 0..8 {
        let theme = compile(&css);
        for i in 0..200 {
            let name = format!("--c{i}");
            assert!(theme.variable(Part::Body, &name).is_some(), "{name}");
        }
    }
}

#[test]
fn registered_toggles_drive_container_queries() {
    let option = |value: &str| {
        let theme = compile(&format!(
            "@property --Round {{ syntax: 'on | off'; inherits: true; initial-value: on }}
             body {{ container-name: body; --Round: {value} }}
             @container body style(--Round: off) {{
                 {GUILD} {{ background: red }}
                 body, :root {{ background: red }}
             }}
             @container body style(--Round: on) {{ {GUILD} {{ background: lime }} }}"
        ));
        assert_eq!(background(&theme, Part::Body, States::NONE), [0; 4]);
        assert_eq!(background(&theme, Part::Html, States::NONE), [0; 4]);
        assert!(theme.coverage.count(Status::Inactive) >= 1);
        background(&theme, Part::GuildNavbar, States::NONE)
    };
    assert_eq!(option("off"), RED);
    assert_eq!(option(" on "), LIME);
    // Outside the syntax, so the initial value stands.
    assert_eq!(option("maybe"), LIME);
}

#[test]
fn a_pseudo_element_exists_only_with_content() {
    let theme = compile(&format!(
        "body {{ container-name: body; --Labels: on }}
         @container body style(--Labels: on) {{ {GUILD}::after {{ content: 'channels'; top: 0 }} }}
         {GUILD}::before {{ background: red }}"
    ));
    let label = theme.pseudo(Part::GuildNavbar, States::NONE, Pseudo::After);
    assert_eq!(
        label.unwrap().content,
        Some(Content::Text("channels".to_owned()))
    );
    let before = theme.pseudo(Part::GuildNavbar, States::NONE, Pseudo::Before);
    assert!(before.is_none());
    let other = theme.pseudo(Part::Body, States::NONE, Pseudo::After);
    assert!(other.is_none());
}

#[test]
fn media_queries_follow_the_window() {
    let theme = Theme::parse("@media (max-width: 840px) { body { background: red } }").unwrap();
    let mut environment = environment();
    let wide = theme.compile(&environment).unwrap();
    assert_eq!(background(&wide, Part::Body, States::NONE), [0; 4]);
    environment.media.viewport.0 = 800.0;
    let narrow = theme.compile(&environment).unwrap();
    assert_eq!(background(&narrow, Part::Body, States::NONE), RED);
}

#[test]
fn font_sizes_feed_relative_lengths() {
    let theme = compile(
        "html { font-size: 20px } body { width: 2em; font-size: 10px; height: 2rem; color: red;
           border: 1px solid currentcolor }",
    );
    let body = theme.style(Part::Body, States::NONE);
    assert_eq!(body.width, Some(Size::Length(Length::px(20.0))));
    assert_eq!(body.height, Some(Size::Length(Length::px(40.0))));
    assert_eq!(body.border(0).unwrap().1.unwrap().to_rgba8(), RED);
    let inside = theme.style(Part::GuildNavbar, States::NONE);
    assert_eq!(inside.font_size, Some(10.0));
}

#[test]
fn native_variables_can_be_read_and_replaced() {
    let theme = compile(
        ":root { --background-primary: color-mix(in srgb, red 100%, blue); --mine: 1px }
         body { background: var(--background-primary) }",
    );
    assert_eq!(
        theme.replaced().collect::<Vec<_>>(),
        ["--background-primary"]
    );
    let color = theme.color(Part::App, "--background-primary").unwrap();
    assert_eq!(color.to_rgba8(), RED);
    let theme = compile("body { background: var(--background-primary) }");
    assert_eq!(
        background(&theme, Part::Body, States::NONE),
        [16, 16, 16, 255]
    );
}

#[test]
fn the_report_says_what_the_client_draws() {
    let status = |css: &str| {
        let coverage = compile(css).coverage;
        assert_eq!(coverage.entries.len(), 1, "{css}");
        coverage.entries[0].status
    };
    let chat = "[data-flx='channel.channel-chat-layout.container']";
    for (css, expected) in [
        (format!("{GUILD} {{ background: red }}"), Status::Applied),
        (
            format!("{GUILD}:hover {{ background: red }}"),
            Status::Applied,
        ),
        (
            format!("{chat}:hover {{ background: red }}"),
            Status::NoCounterpart,
        ),
        (
            format!("body:hover {GUILD} {{ background: red }}"),
            Status::Approximated,
        ),
        (
            format!("{GUILD} {{ border: 1px solid red }}"),
            Status::Applied,
        ),
        (
            format!("{GUILD} {{ border-left: 1px solid red }}"),
            Status::Approximated,
        ),
        (
            format!("{GUILD} {{ box-shadow: 0 1px 2px 3px red }}"),
            Status::Approximated,
        ),
        (
            format!("{GUILD} {{ backdrop-filter: blur(4px) }}"),
            Status::Unsupported,
        ),
        (
            format!("{GUILD} {{ backdrop-filter: blur(0) }}"),
            Status::Applied,
        ),
        (
            format!("{GUILD} {{ letter-spacing: 1px }}"),
            Status::NoCounterpart,
        ),
        (format!("{DM} {{ background: red }}"), Status::Applied),
        (format!("{DM}:hover {{ background: red }}"), Status::Applied),
        (
            format!("{DM}:active {{ background: red }}"),
            Status::NoCounterpart,
        ),
        (
            "[class*='Input.module__input_']:focus { border: 1px solid red }".to_owned(),
            Status::Applied,
        ),
        (
            "[class*='EmbedCard.module__wrapper_'] { border: 1px solid red }".to_owned(),
            Status::Approximated,
        ),
        (
            "[class*='UserProfileShared.module__bioContainer_'] { padding: 4px }".to_owned(),
            Status::Applied,
        ),
        (
            "[class*='Markup.module__blockquoteContainer_'] { background: red }".to_owned(),
            Status::Applied,
        ),
        (
            "[class*='Markup.module__alertTip_'] { background: red }".to_owned(),
            Status::NoCounterpart,
        ),
        (
            "[data-flx='channel.messages.bottom-fade'] { display: none }".to_owned(),
            Status::Applied,
        ),
        (
            "[class*='AppLayout.module__appLayout_'] { background: none }".to_owned(),
            Status::Applied,
        ),
        (
            "[class*='AppLayout.module__appLayout_'] { background: red }".to_owned(),
            Status::Applied,
        ),
        (
            "[class*='GuildsLayout.module__guildsLayoutContainer_'] { background: red }".to_owned(),
            Status::NoCounterpart,
        ),
        (
            "[class*='GuildsLayout.module__guildsLayoutContainer_'] { flex-direction: row-reverse }"
                .to_owned(),
            Status::Applied,
        ),
        (
            "[class*='GuildsLayout.module__guildsLayoutContainer_'] { flex-direction: column }"
                .to_owned(),
            Status::Approximated,
        ),
        (
            "[class*='GuildsLayout.module__guildListScrollContainer_'] { rotate: -90deg }"
                .to_owned(),
            Status::Approximated,
        ),
        (
            "[class*='GuildsLayout.module__guildListScrollContainer_'] { rotate: 45deg }"
                .to_owned(),
            Status::Unsupported,
        ),
        (
            format!("{GUILD} {{ transform: rotate(-90deg) }}"),
            Status::Unsupported,
        ),
        (
            "[class*='DMChannelView.module__callBanner_']:hover { background: red }".to_owned(),
            Status::Applied,
        ),
        (
            "[class*='GuildLayout.module__guildUnavailableContainer_'] { background: red }"
                .to_owned(),
            Status::NoCounterpart,
        ),
        (
            "body::before { background: url(a.png) }".to_owned(),
            Status::Approximated,
        ),
        ("body::before { opacity: 0.5 }".to_owned(), Status::Applied),
        (
            format!("{AVATAR} {{ border-radius: 8px }}"),
            Status::Applied,
        ),
        (
            format!("{AVATAR} {{ outline: 2px solid red }}"),
            Status::Applied,
        ),
        (
            format!("{AVATAR}[data-flx-status='idle'] {{ box-shadow: 0 0 0 2px red }}"),
            Status::Approximated,
        ),
        (
            format!("{AVATAR} {{ box-shadow: 0 0 2px red }}"),
            Status::NoCounterpart,
        ),
        (
            format!("{AVATAR} {{ background: red }}"),
            Status::NoCounterpart,
        ),
        (
            format!("{GUILD} {{ outline: 2px solid red }}"),
            Status::NoCounterpart,
        ),
        (
            format!("{GUILD}::after {{ content: 'channels' }}"),
            Status::Applied,
        ),
        (
            format!("{DM}::after {{ content: 'person' }}"),
            Status::NoCounterpart,
        ),
        (
            "body { font-family: Mine, sans-serif }".to_owned(),
            Status::Approximated,
        ),
        (
            format!("{GUILD} {{ font-family: Mine }}"),
            Status::NoCounterpart,
        ),
        (
            format!("{GUILD}, {DM} {{ background: red }}"),
            Status::Applied,
        ),
        // One of the parts shows it, or shows it exactly, and the other does not.
        (
            format!("{GUILD}, {AVATAR} {{ background: red }}"),
            Status::Approximated,
        ),
        (
            format!("{GUILD}, body {{ background: linear-gradient(red, blue) }}"),
            Status::Approximated,
        ),
        // The other one never exists here.
        (
            format!(
                "{GUILD}, [class*='GuildLayout.module__guildUnavailableContainer_']
                     {{ background: red }}"
            ),
            Status::Applied,
        ),
    ] {
        assert_eq!(status(&css), expected, "{css}");
    }
}

#[test]
fn the_report_tells_the_sizes_that_are_drawn_from_the_others() {
    const RAIL: &str = "[class*='GuildsLayout.module__guildListScrollerWrapper_']";
    const STATUS: &str = "[class*='UserProfilePopout.module__profileCustomStatus_']";
    const SOURCE: &str = "[class*='MessageAttachments.module__forwardedSourceButton_']";
    const BACKDROP: &str = "[class*='Modal.module__modalBackdrop_']";
    for (part, declaration, expected) in [
        (RAIL, "width: 60px", Status::Approximated),
        (RAIL, "max-width: 60px", Status::Approximated),
        (RAIL, "width: 100%", Status::NoCounterpart),
        (RAIL, "width: auto", Status::NoCounterpart),
        // Used until the user drags the edge of the lists.
        (GUILD, "width: 260px", Status::Approximated),
        (GUILD, "width: 50%", Status::NoCounterpart),
        (GUILD, "width: auto", Status::NoCounterpart),
        (STATUS, "width: 200px", Status::Applied),
        (STATUS, "width: 100%", Status::Applied),
        (STATUS, "width: calc(100% - 16px)", Status::Applied),
        (STATUS, "max-width: calc(100% - 16px)", Status::Applied),
        (STATUS, "max-width: none", Status::Applied),
        (STATUS, "width: calc(100% + 16px)", Status::NoCounterpart),
        (STATUS, "width: 50%", Status::NoCounterpart),
        (STATUS, "width: fit-content", Status::NoCounterpart),
        (STATUS, "max-height: 40px", Status::Approximated),
        (STATUS, "max-height: 40%", Status::NoCounterpart),
        (STATUS, "margin-left: 12px", Status::Applied),
        (STATUS, "margin-left: -12px", Status::NoCounterpart),
        (STATUS, "margin-left: auto", Status::NoCounterpart),
        (STATUS, "margin-top: 12px", Status::NoCounterpart),
        (STATUS, "margin: 4px 0 4px 12px", Status::Approximated),
        (STATUS, "transition: all 0.2s ease", Status::Approximated),
        (SOURCE, "background: red", Status::Applied),
        (SOURCE, "border: 1px solid red", Status::Applied),
        (SOURCE, "transition: all 0.2s ease", Status::Approximated),
        (BACKDROP, "opacity: 0.5", Status::Applied),
        (GUILD, "opacity: 0.5", Status::NoCounterpart),
    ] {
        let coverage = compile(&format!("{part} {{ {declaration} }}")).coverage;
        assert_eq!(coverage.entries.len(), 1, "{part} {declaration}");
        assert_eq!(coverage.entries[0].status, expected, "{part} {declaration}");
    }
    for (state, declaration, expected) in [
        (":hover", "background: red", Status::Applied),
        (":hover", "max-height: 80px", Status::NoCounterpart),
        (":active", "background: red", Status::NoCounterpart),
    ] {
        let coverage = compile(&format!("{STATUS}{state} {{ {declaration} }}")).coverage;
        assert_eq!(
            coverage.entries[0].status, expected,
            "{state} {declaration}"
        );
    }
}

#[test]
fn a_variable_is_applied_only_when_all_that_reads_it_is() {
    let status = |rest: &str| {
        let theme = compile(&format!("body {{ --a: red }} {rest}"));
        let mut entries = theme.coverage.entries.iter();
        let entry = entries.find(|entry| entry.declaration.starts_with("--a"));
        entry.unwrap().status
    };
    let drawn = format!("{GUILD} {{ background: var(--a) }}");
    let undrawn = format!("{AVATAR} {{ background: var(--a) }}");
    let waiting = format!("@media (max-width: 1px) {{ {undrawn} }}");
    assert_eq!(status(&drawn), Status::Applied);
    assert_eq!(status(&undrawn), Status::NoCounterpart);
    assert_eq!(status(&waiting), Status::Inactive);
    assert_eq!(status(&format!("{drawn} {undrawn}")), Status::Approximated);
    assert_eq!(status(&format!("{drawn} {waiting}")), Status::Applied);
}

#[test]
fn a_theme_that_does_not_measure_the_window_is_the_same_in_all() {
    let same = |css: &str| {
        let theme = Theme::parse(css).unwrap();
        theme.same_in((1280.0, 720.0), (800.0, 720.0))
    };
    assert!(same("body { width: 50%; height: 10px }"));
    assert!(!same("body { width: calc(1px + 50vw) }"));
    assert!(!same("body { --mine: 1vmin }"));
    assert!(!same("@media (max-width: 840px) { body { color: red } }"));
    assert!(same("@media (max-width: 640px) { body { color: red } }"));
    assert!(same("@keyframes a { to { margin: 1px } }"));
    assert!(!same("@keyframes a { to { margin: 1vw } }"));
}

#[test]
fn keyframes_move_a_part_away_from_its_look_and_back() {
    let theme = compile(&format!(
        "@keyframes pulse {{ 50% {{ --x: 1px; background: var(--strong); }} }}
         {DM} {{ background: red }}
         [class*='dmItemSelected_'] {{ --strong: lime; animation: pulse 2s linear infinite }}"
    ));
    assert!(theme.motion(Part::DmItem, States::NONE).is_none());
    let motion = theme.motion(Part::DmItem, States::SELECTED).unwrap();
    let base = theme.style(Part::DmItem, States::SELECTED);
    let after = |ms| {
        let style = motion.at(base, std::time::Duration::from_millis(ms));
        style.unwrap().background_color.unwrap().to_rgba8()
    };
    assert_eq!(after(0), RED);
    assert_eq!(after(1000), LIME);
    assert_eq!(after(2500), after(500));
    assert_eq!(after(1500), after(500));
    assert!(![RED, LIME].contains(&after(500)));
    assert!(theme.uses("--strong"));
}

#[test]
fn the_report_says_what_becomes_of_an_animation() {
    let status = |part: &str, animation: &str| {
        let coverage = compile(&format!(
            "@keyframes glow {{ to {{ background: red }} }}
             @keyframes slant {{ to {{ background: linear-gradient(20deg, red, lime) }} }}
             @keyframes turn {{ to {{ transform: rotate(1turn) }} }}
             @keyframes half {{ to {{ background: red; transform: rotate(1turn) }} }}
             {part} {{ animation: {animation} }}"
        ))
        .coverage;
        assert_eq!(coverage.entries.len(), 1, "{part} {animation}");
        coverage.entries[0].status
    };
    for (part, animation, expected) in [
        (DM, "glow 1s", Status::Applied),
        (GUILD, "glow 1s", Status::Applied),
        (GUILD, "slant 1s", Status::Approximated),
        (GUILD, "half 1s", Status::Approximated),
        (GUILD, "turn 1s", Status::Unsupported),
        (GUILD, "missing 1s", Status::Invalid),
        (GUILD, "glow 1s, turn 1s", Status::Unsupported),
        (AVATAR, "glow 1s", Status::Unsupported),
        (AVATAR, "none", Status::Applied),
    ] {
        assert_eq!(status(part, animation), expected, "{part} {animation}");
    }
}

#[test]
fn rounding_off_reaches_what_has_no_part_of_its_own() {
    let theme = compile("* { border-radius: 0 !important }");
    assert!(theme.style(Part::Other, States::NONE).is_square());
    assert_eq!(theme.coverage.count(Status::Approximated), 1);
    let theme = compile(&format!("{GUILD} {{ border-radius: 0 }}"));
    assert!(!theme.style(Part::Other, States::NONE).is_square());
}

#[test]
fn a_list_hands_its_marker_to_its_items() {
    let theme = compile("ul { list-style: square } ");
    let item = theme.style(Part::ListItem, States::NONE);
    assert_eq!(item.list_marker, Some(ListMarker::Square));
}

#[test]
fn only_a_blur_behind_a_popup_is_drawn() {
    let blur = |css: &str| {
        let coverage = compile(css).coverage;
        let mut entries = coverage.entries.iter();
        let entry = entries.find(|entry| entry.declaration.starts_with("backdrop-filter"));
        entry.unwrap().status
    };
    let glass = "background: rgb(0 0 0 / 50%); backdrop-filter: blur(8px)";
    let modal = "[class*='Modal.module__root_']";
    assert_eq!(blur(&format!("{modal} {{ {glass} }}")), Status::Applied);
    assert_eq!(
        blur(&format!("{modal} {{ backdrop-filter: blur(8px) }}")),
        Status::Applied
    );
    assert_eq!(
        blur(&format!("{modal}:hover {{ {glass} }}")),
        Status::Unsupported
    );
    assert_eq!(blur(&format!("{GUILD} {{ {glass} }}")), Status::Unsupported);
    // The menu of a community never opens from its header here.
    let menu = "[data-flx='guild.guild-header-popout.container']";
    assert_eq!(
        blur(&format!("{menu} {{ {glass} }}")),
        Status::NoCounterpart
    );
    assert_eq!(
        blur(&format!("{menu}, {modal} {{ {glass} }}")),
        Status::Applied
    );
}

#[test]
fn addresses_are_kept_from_the_report() {
    let theme = compile(
        "@import 'https://example.invalid/secret.css';
         body { background: url(https://example.invalid/secret.png);
           --x: url('https://example.invalid/secret.png'); color: url(https://example.invalid/) }",
    );
    assert!(
        theme
            .image_addresses()
            .contains("https://example.invalid/secret.png")
    );
    let written = format!("{:?}", theme.coverage);
    assert!(!written.contains("example.invalid"), "{written}");
}

#[test]
fn selectors_that_multiply_are_refused() {
    let mut css = "&, & &, :is(&, & &) {".repeat(12);
    css.push_str("color: red");
    css.push_str(&"}".repeat(12));
    let theme = Theme::parse(&css).unwrap();
    assert_eq!(
        theme.compile(&environment()).unwrap_err(),
        ThemeCssError::TooComplex
    );
}
