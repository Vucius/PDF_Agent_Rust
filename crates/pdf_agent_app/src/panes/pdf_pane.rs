use crate::message::Message;
use crate::state::preview_state::pdf_scroll_id;
use crate::theme::BOLD_FONT;
use iced::widget::{button, column, row, scrollable, text, Space};
use iced::{Color, Element, Length};

pub fn view<'a>(
    total_pages: usize,
    current_page: usize,
    is_loading_image: bool,
    image_error: Option<&'a str>,
    cached_handle: Option<&'a iced::widget::image::Handle>,
    zoom_level: f32,
) -> Element<'a, Message> {
    if total_pages == 0 {
        return column![
            text("Source PDF Preview").size(20).font(BOLD_FONT),
            Space::with_height(20),
            text("Drop a PDF here or click 'Open PDF' to select a document.")
        ]
        .width(Length::Fill)
        .into();
    }

    let preview_widget: Element<'a, Message> = if is_loading_image {
        column![Space::with_height(100), text("Rendering page...").size(16)]
            .align_items(iced::Alignment::Center)
            .width(Length::Fill)
            .into()
    } else if let Some(handle) = cached_handle {
        let img_width = if (zoom_level - 1.0).abs() < 0.01 {
            Length::Fill
        } else {
            Length::Fixed((540.0 * zoom_level).clamp(240.0, 1600.0))
        };
        let image_widget = iced::widget::Image::new(handle.clone()).width(img_width);
        let scroll_view = scrollable(image_widget)
            .id(pdf_scroll_id())
            .on_scroll(Message::PdfScrolled)
            .height(Length::Fill);
        if let Some(err) = image_error {
            column![
                text(format!("Notice: {}", err))
                    .style(Color::from_rgb(1.0, 0.45, 0.35))
                    .size(13),
                Space::with_height(6),
                scroll_view,
            ]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
        } else {
            scroll_view.into()
        }
    } else if let Some(err) = image_error {
        column![
            Space::with_height(100),
            text(format!("Notice: {}", err))
                .style(Color::from_rgb(1.0, 0.3, 0.3))
                .size(15),
        ]
        .align_items(iced::Alignment::Center)
        .width(Length::Fill)
        .into()
    } else {
        column![Space::with_height(100), text("Page not rendered.").size(16)]
            .align_items(iced::Alignment::Center)
            .width(Length::Fill)
            .into()
    };

    let prev_btn = if current_page > 0 {
        button("Previous").on_press(Message::PageChanged(current_page - 1))
    } else {
        button("Previous")
    };

    let next_btn = if current_page + 1 < total_pages {
        button("Next").on_press(Message::PageChanged(current_page + 1))
    } else {
        button("Next")
    };

    let zoom_pct = (zoom_level * 100.0).round() as u32;
    let page_controls = row![
        prev_btn,
        Space::with_width(10),
        text(format!("Page {} / {}", current_page + 1, total_pages)).size(14),
        Space::with_width(10),
        next_btn,
        Space::with_width(Length::Fill),
        button(text("-").size(13)).on_press(Message::ZoomOutClicked),
        Space::with_width(4),
        button(text(format!("{}%", zoom_pct)).size(12)).on_press(Message::ZoomResetClicked),
        Space::with_width(4),
        button(text("+").size(13)).on_press(Message::ZoomInClicked),
    ]
    .align_items(iced::Alignment::Center);

    column![
        text("Source PDF Preview").size(20).font(BOLD_FONT),
        Space::with_height(10),
        preview_widget,
        Space::with_height(10),
        page_controls,
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}
