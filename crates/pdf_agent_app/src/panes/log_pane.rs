use crate::message::Message;
use crate::theme::BOLD_FONT;
use iced::widget::{column, container, scrollable, text, Space};
use iced::{Color, Element, Length};

pub fn view<'a>(logs: &'a [String]) -> Element<'a, Message> {
    let mut log_column = column![].spacing(4);
    if logs.is_empty() {
        log_column = log_column.push(
            text("No activity logs yet.")
                .size(12)
                .style(Color::from_rgb(0.6, 0.6, 0.65)),
        );
    } else {
        for entry in logs.iter().rev() {
            log_column = log_column.push(
                text(entry)
                    .size(12)
                    .style(Color::from_rgb(0.75, 0.78, 0.85)),
            );
        }
    }

    container(
        column![
            text("Activity Log (newest first)").size(13).font(BOLD_FONT),
            Space::with_height(4),
            scrollable(log_column)
                .width(Length::Fill)
                .height(Length::Fixed(110.0)),
        ]
        .padding(8),
    )
    .width(Length::Fill)
    .into()
}
