//! What the selected account's public status page announces (an incident or maintenance),
//! as a strip above its screen that links to it. Nothing to announce takes no room.

use flaxative_core::App;
use flaxative_core::status_page::StatusNotice;
use iced::widget::{button, column, container, text};
use iced::{Color, Fill, border};

use crate::Element;
use crate::message::UiMessage;
use crate::theme::Theme;

/// `screen` with the shown account's status notice above it, if there is one.
pub fn over<'a>(screen: Element<'a, UiMessage>, app: &App) -> Element<'a, UiMessage> {
    let banner: Element<'a, UiMessage> = match app.session.status_page.notice() {
        Some(notice) => {
            let url = notice.link.clone();
            button(
                container(text(event_label(notice)).size(14).width(Fill))
                    .padding([8, 16])
                    .width(Fill)
                    .style(|theme: &Theme| {
                        let colors = theme.colors();
                        let background = Color {
                            a: 0.16,
                            ..colors.status_warning
                        };
                        container::Style {
                            background: Some(background.into()),
                            border: border::width(0),
                            text_color: Some(colors.text_primary),
                            ..container::Style::default()
                        }
                    }),
            )
            .on_press(UiMessage::Core(flaxative_core::CoreEvent::User(
                flaxative_core::UserAction::OpenUrl(url),
            )))
            .width(Fill)
            .padding(0)
            .style(crate::theme::palette::button::secondary)
            .into()
        }
        // Not `height(0)`: a column drops such a child, moving the screen to its place.
        None => iced::widget::space().into(),
    };
    // Keep the screen as the second child as the banner appears or clears.
    column![banner, screen].into()
}

fn event_label(notice: StatusNotice<'_>) -> String {
    use fluxer_proto::models::{StatusEventKind as Kind, StatusEventPhase as Phase, StatusImpact};

    let state = match (notice.event.kind, notice.event.phase) {
        (Kind::Incident, Phase::Ongoing) => "Ongoing incident",
        (Kind::Incident, Phase::Scheduled) => "Scheduled incident",
        (Kind::Maintenance, Phase::Ongoing) => "Maintenance in progress",
        (Kind::Maintenance, Phase::Scheduled) => "Scheduled maintenance",
    };
    let impact = match notice.event.impact {
        StatusImpact::Unstated => None,
        StatusImpact::Minor => Some("Minor"),
        StatusImpact::Major => Some("Major"),
        StatusImpact::Critical => Some("Critical"),
    };
    let mut label = match impact {
        Some(impact) => format!("{state} · {impact} · {}", notice.event.name),
        None => format!("{state} · {}", notice.event.name),
    };
    if notice.more > 0 {
        label.push_str(&format!(" · +{} more", notice.more));
    }
    label
}

#[cfg(test)]
mod tests {
    use super::*;
    use fluxer_proto::models::{StatusEvent, StatusEventKind, StatusEventPhase, StatusImpact};

    #[test]
    fn the_notice_names_kind_phase_impact_and_other_events() {
        let event = StatusEvent {
            kind: StatusEventKind::Incident,
            phase: StatusEventPhase::Ongoing,
            impact: StatusImpact::Major,
            name: "API trouble".to_owned(),
            starts: None,
            ends: None,
            url: None,
        };
        let url = url::Url::parse("https://status.example.org/").expect("status URL");
        let notice = StatusNotice {
            event: &event,
            link: &url,
            more: 2,
        };
        assert_eq!(
            event_label(notice),
            "Ongoing incident · Major · API trouble · +2 more"
        );
    }
}
