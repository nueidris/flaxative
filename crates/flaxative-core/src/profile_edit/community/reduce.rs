//! The community profile's reducer (Community profiles plan Task 6; spec §5.1, §5.2, §5.6,
//! §5.7, §5.9, §5.11): choosing the scope, loading the community's profile, editing,
//! saving, and following changes made elsewhere.
//!
//! The scope and the community form live in [`ProfileEdit`]; this module is called by
//! [`profile_edit::reduce`](crate::profile_edit) and by the page's actions
//! ([`form::on_action`](crate::profile_edit::form)). It knows nothing of the guilds but
//! what the store passes: whether the user is in a community, and whether they may change
//! their own nickname in the scoped one (plan Decision 7).
//!
//! The profile is asked for with [`ApiRequest::FetchProfile`] directly (plan Decision 6), so
//! the form starts from what the server has now, never from the popouts' cache. Its answer is
//! the keyed [`ApiResult::Profile`]; one for another user or another community is not the
//! form's. While the form is loaded, a later answer for the scope's community (the one asked
//! for after a `GUILD_MEMBER_UPDATE`, or any other) is the server's word and is resynced as a
//! gateway update would be, except while a save is out, whose answer is newer.

use fluxer_proto::errors::ApiFieldError;
use fluxer_proto::{GuildMember, Snowflake, UserProfileResponse};

use super::draft::{self, CommunityRights};
use super::{
    COMMUNITY_AVATAR_NOT_CHANGED, COMMUNITY_PROFILE_UPDATED, CommunityDraft, CommunityEdit,
    CommunityField, CommunityFieldErrors, CommunityLoad, ProfileScope,
};
use crate::admin::form::Form;
use crate::effect::{ApiRequest, Effects};
use crate::error::CoreError;
use crate::ids::EffectId;
use crate::profile_edit::form::refusal_text;
use crate::profile_edit::{ProfileEdit, limits};
use crate::session::Session;

/// What the store tells the reducer about the guilds (plan Decision 7).
pub(crate) struct Inputs<'a> {
    /// Whether the user is a member of this community.
    pub in_guild: &'a dyn Fn(Snowflake) -> bool,
    /// Whether the user may change their own nickname in the scope's community
    /// (`CHANGE_NICKNAME` and not timed out, as the member menu's "Change nickname" decides);
    /// `false` in the global scope.
    pub may_change_nickname: bool,
}

/// Whether a profile form holds a change or a save is out: the scope cannot change then
/// (spec §5.1), and `OpenCommunityProfile` only flashes the bar (spec §5.9).
pub(crate) fn busy(state: &ProfileEdit) -> bool {
    let global = state
        .form
        .as_ref()
        .is_some_and(|form| form.saving || crate::profile_edit::dirty(form));
    global || state.write.is_some() || community_busy(state)
}

/// Whether the community form holds a change or its save is out.
fn community_busy(state: &ProfileEdit) -> bool {
    state.community.as_ref().is_some_and(|community| {
        community.write.is_some()
            || community
                .form
                .as_ref()
                .is_some_and(|form| form.saving || draft::dirty(form))
    })
}

/// Whether the community form is dirty (the guard holds, the bar shows).
pub(crate) fn dirty(state: &ProfileEdit) -> bool {
    state
        .community
        .as_ref()
        .and_then(|community| community.form.as_ref())
        .is_some_and(draft::dirty)
}

/// What the account may edit in the scope's community.
pub(crate) fn rights(session: &Session, may_change_nickname: bool) -> CommunityRights {
    CommunityRights {
        per_guild: limits::per_guild_profiles(session),
        avatar: limits::community_avatar(session),
        nickname: may_change_nickname,
        limits: limits::limits(session),
    }
}

/// The account's global accent colour, which the community's counts from (spec §3.2).
fn global_accent(session: &Session) -> Option<u32> {
    session.user().and_then(|user| user.accent_color)
}

/// "Profile type" (spec §5.1): refused (the bar flashes) while a form is dirty or a save is
/// out; a community the user is not in changes nothing; a community is loaded afresh.
pub(crate) fn select_scope(
    state: &mut ProfileEdit,
    scope: ProfileScope,
    session: &Session,
    inputs: &Inputs<'_>,
    effects: &mut Effects<'_>,
) {
    if scope == state.scope {
        return;
    }
    if let ProfileScope::Community(guild_id) = scope
        && !(inputs.in_guild)(guild_id)
    {
        return;
    }
    if busy(state) {
        state.flash = state.flash.wrapping_add(1);
        return;
    }
    match scope {
        ProfileScope::Global => {
            state.scope = ProfileScope::Global;
            state.community = None;
        }
        ProfileScope::Community(guild_id) => load(state, guild_id, session, effects),
    }
}

/// The scope becomes `guild_id`'s community, whose profile is asked for.
fn load(
    state: &mut ProfileEdit,
    guild_id: Snowflake,
    session: &Session,
    effects: &mut Effects<'_>,
) {
    let Some(me) = session.user().map(|user| user.id) else {
        return;
    };
    let id = fetch(me, guild_id, effects);
    state.scope = ProfileScope::Community(guild_id);
    state.community = Some(CommunityEdit {
        guild_id,
        load: CommunityLoad::Loading(id),
        form: None,
        write: None,
        echo_due: false,
        errors: CommunityFieldErrors::default(),
        notice: None,
    });
}

fn fetch(me: Snowflake, guild_id: Snowflake, effects: &mut Effects<'_>) -> EffectId {
    effects.api(ApiRequest::FetchProfile {
        user_id: me,
        guild_id: Some(guild_id),
    })
}

/// The guild menu's "Edit community profile" (spec §5.9): the tab opens (the UI state does
/// that); the scope becomes the community unless a form is dirty or a save is out, when the
/// waiting draft shows and the bar flashes.
pub(crate) fn open(
    state: &mut ProfileEdit,
    guild_id: Snowflake,
    session: &Session,
    inputs: &Inputs<'_>,
    effects: &mut Effects<'_>,
) {
    if busy(state) {
        state.flash = state.flash.wrapping_add(1);
        return;
    }
    if state.scope == ProfileScope::Community(guild_id) && state.community.is_some() {
        return;
    }
    if !(inputs.in_guild)(guild_id) {
        return;
    }
    load(state, guild_id, session, effects);
}

/// "Try again" after a failed load.
pub(crate) fn retry(state: &mut ProfileEdit, session: &Session, effects: &mut Effects<'_>) {
    let Some(me) = session.user().map(|user| user.id) else {
        return;
    };
    let Some(community) = state.community.as_mut() else {
        return;
    };
    if community.load == CommunityLoad::Failed {
        community.load = CommunityLoad::Loading(fetch(me, community.guild_id, effects));
    }
}

/// A field of the community form changed (spec §5.3, §5.4): within the rights, and a
/// refused picture shows its alert and leaves the draft.
pub(crate) fn edit(
    state: &mut ProfileEdit,
    field: &CommunityField,
    session: &Session,
    inputs: &Inputs<'_>,
) {
    let rights = rights(session, inputs.may_change_nickname);
    let Some(community) = state.community.as_mut() else {
        return;
    };
    let Some(form) = community.form.as_mut() else {
        return;
    };
    match draft::edit(&mut form.draft, field, &rights) {
        Err(notice) => community.notice = Some(notice),
        Ok(()) => {
            clear_error(&mut community.errors, field);
            if matches!(field, CommunityField::Avatar(_) | CommunityField::Banner(_)) {
                community.notice = None;
            }
        }
    }
}

/// Drops the message of the field `edited` changes.
fn clear_error(errors: &mut CommunityFieldErrors, edited: &CommunityField) {
    let slot = match edited {
        CommunityField::Nick(_) => &mut errors.nick,
        CommunityField::Pronouns(_) => &mut errors.pronouns,
        CommunityField::Bio(_) => &mut errors.bio,
        CommunityField::AccentColor(_) => &mut errors.accent_color,
        CommunityField::AvatarMode(_) | CommunityField::Avatar(_) => &mut errors.avatar,
        CommunityField::BannerMode(_) | CommunityField::Banner(_) => &mut errors.banner,
    };
    *slot = None;
}

/// The bar's "Reset": the server's values again, the alert and the messages go. It waits
/// while a save is out.
pub(crate) fn reset(state: &mut ProfileEdit) {
    let Some(community) = state.community.as_mut() else {
        return;
    };
    let Some(form) = community.form.as_mut().filter(|form| !form.saving) else {
        return;
    };
    form.reset();
    community.notice = None;
    community.errors = CommunityFieldErrors::default();
}

/// The refused-picture alert was closed.
pub(crate) fn dismiss_notice(state: &mut ProfileEdit) {
    if let Some(community) = state.community.as_mut() {
        community.notice = None;
    }
}

/// The bar's "Save changes" (spec §5.6): one `UpdateOwnMemberProfile` with only the changed
/// members; nothing while the form is clean or a save is out.
pub(crate) fn save(state: &mut ProfileEdit, session: &Session, effects: &mut Effects<'_>) {
    let Some(community) = state.community.as_mut() else {
        return;
    };
    if community.write.is_some() {
        return;
    }
    let Some(form) = community.form.as_mut() else {
        return;
    };
    if form.saving || !draft::dirty(form) {
        return;
    }
    let (patch, avatar, banner) = draft::request(&form.draft, &form.server, global_accent(session));
    if !form.begin_save() {
        return;
    }
    community.errors = CommunityFieldErrors::default();
    // A later save's echo replaces an earlier one's that never came.
    community.echo_due = true;
    community.write = Some(effects.api(ApiRequest::UpdateOwnMemberProfile {
        guild_id: community.guild_id,
        patch: Box::new(patch),
        avatar,
        banner,
    }));
}

/// The settings screen moved (spec §5.1): leaving the Profile tab or the settings with
/// nothing unsaved and no save out puts the scope back to `Global`; a dirty draft waits.
pub(crate) fn left_tab(state: &mut ProfileEdit) {
    if !community_busy(state) {
        state.scope = ProfileScope::Global;
        state.community = None;
    }
}

/// `GET /users/{me}/profile?guild_id=` answered (spec §5.2).
pub(crate) fn answered(
    state: &mut ProfileEdit,
    user_id: Snowflake,
    guild_id: Option<Snowflake>,
    profile: &UserProfileResponse,
    session: &Session,
) {
    let Some(me) = session.user().map(|user| user.id) else {
        return;
    };
    let Some(community) = state.community.as_mut() else {
        return;
    };
    if user_id != me || guild_id != Some(community.guild_id) {
        return;
    }
    let server = draft::from_profile(profile, global_accent(session));
    match community.load {
        CommunityLoad::Loading(_) => match server {
            Some(server) => {
                community.form = Some(Form::new(server));
                community.load = CommunityLoad::Ready;
            }
            None => community.load = CommunityLoad::Failed,
        },
        CommunityLoad::Ready => {
            // A later answer (asked for after a member update, or by anyone): the server's
            // word, unless a save is out, whose answer is newer.
            if let (Some(server), None) = (server, community.write)
                && let Some(form) = community.form.as_mut()
            {
                resync(form, server);
            }
        }
        CommunityLoad::Failed => {}
    }
}

/// A clean form follows; a dirty one keeps the touched fields.
fn resync(form: &mut Form<CommunityDraft>, server: CommunityDraft) {
    if !form.saving && !draft::dirty(form) {
        // A difference in white space alone is not a change to keep.
        form.draft = form.server.clone();
    }
    form.resync(server);
}

/// `OwnMemberProfileSaved`: the answer to this form's save settles it on the member's
/// nickname, pictures, flags and colour and on the texts just sent (spec §5.6, finding 2),
/// and toasts. An avatar the server left as it was goes back in the form too, with
/// [`COMMUNITY_AVATAR_NOT_CHANGED`]; nothing is sent again. Anything else (another
/// community's, no save out) is not this form's.
pub(crate) fn saved(
    state: &mut ProfileEdit,
    guild_id: Snowflake,
    member: &GuildMember,
    session: &Session,
    toast: &mut Option<String>,
) {
    let Some(community) = state
        .community
        .as_mut()
        .filter(|community| community.guild_id == guild_id && community.write.is_some())
    else {
        return;
    };
    community.write = None;
    community.errors = CommunityFieldErrors::default();
    *toast = Some(COMMUNITY_PROFILE_UPDATED.to_owned());
    let Some(form) = community.form.as_mut() else {
        return;
    };
    let sent = form.sent.clone().unwrap_or_else(|| form.draft.clone());
    // The texts the server now has: those sent (trimmed), or the server's own where they
    // did not travel.
    let text = |sent: &str, server: &str| {
        if sent.trim() == server.trim() {
            server.to_owned()
        } else {
            sent.trim().to_owned()
        }
    };
    let base = CommunityDraft {
        pronouns: text(&sent.pronouns, &form.server.pronouns),
        bio: text(&sent.bio, &form.server.bio),
        ..sent
    };
    let server = draft::with_member(&base, member, global_accent(session));
    if draft::avatar_dropped(
        &form.server.avatar,
        &base.avatar,
        &server.avatar,
        limits::per_guild_profiles(session),
    ) {
        community.errors.avatar = Some(COMMUNITY_AVATAR_NOT_CHANGED.to_owned());
        *toast = Some(COMMUNITY_AVATAR_NOT_CHANGED.to_owned());
        // A save that changed nothing has no echo, which would hide a later change.
        community.echo_due = false;
    }
    form.saved(server);
}

/// The save failed (spec §5.6): the draft stays; a validation refusal naming the form's
/// fields shows under them, anything else in the bar. A failed load shows "Try again".
pub(crate) fn failed(state: &mut ProfileEdit, id: EffectId, error: &CoreError) {
    let Some(community) = state.community.as_mut() else {
        return;
    };
    if community.load == CommunityLoad::Loading(id) {
        community.load = CommunityLoad::Failed;
        return;
    }
    if community.write != Some(id) {
        return;
    }
    community.write = None;
    // A refused save changed nothing, so no echo comes.
    community.echo_due = false;
    let Some(form) = community.form.as_mut() else {
        return;
    };
    if let CoreError::Invalid { fields, .. } = error {
        let (errors, rest) = field_errors(fields);
        if errors != CommunityFieldErrors::default() {
            community.errors = errors;
            match rest {
                Some(rest) => form.failed(rest),
                None => form.abandon(),
            }
            return;
        }
    }
    form.failed(refusal_text(error));
}

/// The refusal's `fields` placed under the community form's fields; the messages of the
/// others, joined, are the rest (the bar's error).
fn field_errors(fields: &[ApiFieldError]) -> (CommunityFieldErrors, Option<String>) {
    let mut errors = CommunityFieldErrors::default();
    let mut rest: Option<String> = None;
    for field in fields {
        let message = field.message.trim();
        if message.is_empty() {
            continue;
        }
        // A nested path (`body.bio`) names its last member.
        let slot = match field.path.rsplit('.').next().unwrap_or_default() {
            "nick" => &mut errors.nick,
            "pronouns" => &mut errors.pronouns,
            "bio" => &mut errors.bio,
            "accent_color" => &mut errors.accent_color,
            "avatar" => &mut errors.avatar,
            "banner" => &mut errors.banner,
            _ => &mut rest,
        };
        match slot {
            Some(existing) => {
                existing.push(' ');
                existing.push_str(message);
            }
            None => *slot = Some(message.to_owned()),
        }
    }
    (errors, rest)
}

/// `GUILD_MEMBER_UPDATE` for the own member of the scope's community (spec §5.7). The echo of
/// this client's save (the one update [`CommunityEdit::echo_due`] waits for) changes nothing
/// when it says what the form already counts as the server's; while the save is out nothing
/// is done either, its answer being newer. Anything else is a change from elsewhere: the
/// member's fields are resynced and the profile is asked for again for the bio and the
/// pronouns, which the event does not carry, even when the member's fields did not change
/// (a change of only the bio or the pronouns).
pub(crate) fn member_updated(
    state: &mut ProfileEdit,
    guild_id: Snowflake,
    member: &GuildMember,
    session: &Session,
    effects: &mut Effects<'_>,
) {
    let Some(me) = session.user().map(|user| user.id) else {
        return;
    };
    if member.user.id() != me {
        return;
    }
    let Some(community) = state
        .community
        .as_mut()
        .filter(|community| community.guild_id == guild_id)
    else {
        return;
    };
    let echo = std::mem::take(&mut community.echo_due);
    if community.write.is_some() {
        return;
    }
    let Some(form) = community.form.as_mut() else {
        return;
    };
    let server = draft::with_member(&form.server, member, global_accent(session));
    let unchanged = server == form.server;
    if echo && unchanged {
        return;
    }
    if !unchanged {
        resync(form, server);
    }
    fetch(me, guild_id, effects);
}

/// The global accent colour changed from `old` to `new` (a `USER_UPDATE`, a global save):
/// a community colour that was the global one follows it (spec §5.7).
pub(crate) fn global_accent_changed(state: &mut ProfileEdit, old: Option<u32>, new: Option<u32>) {
    if old == new {
        return;
    }
    let Some(form) = state
        .community
        .as_mut()
        .and_then(|community| community.form.as_mut())
    else {
        return;
    };
    if form.server.accent_color != old {
        return;
    }
    let server = CommunityDraft {
        accent_color: new,
        ..form.server.clone()
    };
    resync(form, server);
}

/// The user left the community, or it is gone (spec §5.1): the scope goes back to `Global`
/// and the draft goes, dirty or not.
pub(crate) fn left_community(state: &mut ProfileEdit, guild_id: Snowflake) {
    if state.scope == ProfileScope::Community(guild_id)
        || state
            .community
            .as_ref()
            .is_some_and(|community| community.guild_id == guild_id)
    {
        state.scope = ProfileScope::Global;
        state.community = None;
    }
}
