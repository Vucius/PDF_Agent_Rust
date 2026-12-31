use crate::message::Message;
use crate::state::preview_state::{
    extract_page_markdown_section, markdown_scroll_id, PreviewState,
};
use crate::theme::BOLD_FONT;
use iced::widget::{button, column, container, row, scrollable, text, text_editor, Space};
use iced::{Background, Border, Color, Element, Length, Theme};
use pdf_agent_core::schema::block_type::BlockType;

/// Clean card-style button for each block in the unified Interactive Document view.
struct BlockCardButtonStyle {
    selected: bool,
    needs_review: bool,
}

impl button::StyleSheet for BlockCardButtonStyle {
    type Style = Theme;

    fn active(&self, _style: &Self::Style) -> button::Appearance {
        let (bg, border_color, border_w) = if self.selected {
            (
                Color::from_rgb(0.92, 0.96, 1.0),
                Color::from_rgb(0.23, 0.51, 0.96),
                1.5,
            )
        } else if self.needs_review {
            (
                Color::from_rgb(1.0, 0.97, 0.91),
                Color::from_rgb(0.92, 0.58, 0.12),
                1.2,
            )
        } else {
            (
                Color::from_rgb(0.98, 0.98, 0.99),
                Color::from_rgb(0.88, 0.90, 0.93),
                1.0,
            )
        };

        button::Appearance {
            background: Some(Background::Color(bg)),
            text_color: Color::from_rgb(0.11, 0.15, 0.22),
            border: Border {
                color: border_color,
                width: border_w,
                radius: 6.0.into(),
            },
            ..Default::default()
        }
    }

    fn hovered(&self, style: &Self::Style) -> button::Appearance {
        let mut app = self.active(style);
        app.background = Some(Background::Color(if self.selected {
            Color::from_rgb(0.88, 0.93, 1.0)
        } else if self.needs_review {
            Color::from_rgb(1.0, 0.94, 0.84)
        } else {
            Color::from_rgb(0.94, 0.96, 0.98)
        }));
        app
    }
}

/// Segmented tab button style for switching between `Document` and `Raw Markdown` in the single right pane.
struct ModeTabButtonStyle {
    active: bool,
}

impl button::StyleSheet for ModeTabButtonStyle {
    type Style = Theme;

    fn active(&self, _style: &Self::Style) -> button::Appearance {
        if self.active {
            button::Appearance {
                background: Some(Background::Color(Color::from_rgb(0.20, 0.45, 0.92))),
                text_color: Color::WHITE,
                border: Border {
                    color: Color::from_rgb(0.20, 0.45, 0.92),
                    width: 1.0,
                    radius: 5.0.into(),
                },
                ..Default::default()
            }
        } else {
            button::Appearance {
                background: Some(Background::Color(Color::from_rgb(0.94, 0.95, 0.97))),
                text_color: Color::from_rgb(0.25, 0.30, 0.38),
                border: Border {
                    color: Color::from_rgb(0.82, 0.85, 0.90),
                    width: 1.0,
                    radius: 5.0.into(),
                },
                ..Default::default()
            }
        }
    }

    fn hovered(&self, style: &Self::Style) -> button::Appearance {
        let mut app = self.active(style);
        if !self.active {
            app.background = Some(Background::Color(Color::from_rgb(0.89, 0.91, 0.95)));
        }
        app
    }
}

struct InlineEditorBoxStyle;

impl container::StyleSheet for InlineEditorBoxStyle {
    type Style = Theme;

    fn appearance(&self, _style: &Self::Style) -> container::Appearance {
        container::Appearance {
            background: Some(Background::Color(Color::from_rgb(0.95, 0.97, 1.0))),
            border: Border {
                color: Color::from_rgb(0.23, 0.51, 0.96),
                width: 1.2,
                radius: 6.0.into(),
            },
            ..Default::default()
        }
    }
}

fn block_type_label(btype: BlockType) -> &'static str {
    match btype {
        BlockType::Heading1 => "H1",
        BlockType::Heading2 => "H2",
        BlockType::Heading3 => "H3",
        BlockType::Heading4 => "H4",
        BlockType::Heading5 => "H5",
        BlockType::Heading6 => "H6",
        BlockType::Table => "Table",
        BlockType::Equation => "Equation",
        BlockType::Image => "Figure",
        BlockType::ListItem => "List",
        BlockType::Code => "Code",
        BlockType::Text => "Text",
        BlockType::Unknown => "Block",
    }
}

pub fn view<'a>(
    markdown: &'a str,
    document: &'a pdf_agent_core::schema::document::Document,
    current_page: usize,
    selected_block_id: Option<&'a str>,
    block_editor: &'a text_editor::Content,
    preview: &'a PreviewState,
    history_controls: Element<'a, Message>,
) -> Element<'a, Message> {
    let empty_blocks = Vec::new();
    // Match page by `page.index == current_page` so custom PageRange documents also align properly
    let blocks = document
        .pages
        .iter()
        .find(|p| p.index == current_page)
        .or_else(|| document.pages.get(current_page))
        .map(|p| &p.blocks)
        .unwrap_or(&empty_blocks);

    let total_review_blocks: usize = document
        .pages
        .iter()
        .flat_map(|p| p.blocks.iter())
        .filter(|b| b.needs_review)
        .count();

    let sync_label = if preview.sync_enabled {
        "Sync: ON"
    } else {
        "Sync: OFF"
    };
    let scope_label = if preview.page_scope_only {
        format!("Scope: Page {}", current_page + 1)
    } else {
        "Scope: Full Doc".to_string()
    };

    // Row 1: Title + Undo/Redo
    let header_top = row![
        text("Converted Document").size(20).font(BOLD_FONT),
        Space::with_width(Length::Fill),
        history_controls,
    ]
    .align_items(iced::Alignment::Center)
    .width(Length::Fill);

    // Row 2: Single-pane mode switch (`Document` vs `Raw Markdown`) + Sync / Scope / Review
    let mut controls_row = row![
        button(text("Document").size(12))
            .padding([5, 10])
            .style(iced::theme::Button::Custom(Box::new(ModeTabButtonStyle {
                active: !preview.show_raw_markdown,
            })))
            .on_press(Message::ToggleRightViewMode(false)),
        Space::with_width(4),
        button(text("Raw Markdown").size(12))
            .padding([5, 10])
            .style(iced::theme::Button::Custom(Box::new(ModeTabButtonStyle {
                active: preview.show_raw_markdown,
            })))
            .on_press(Message::ToggleRightViewMode(true)),
        Space::with_width(12),
        button(text(sync_label).size(12))
            .padding([5, 10])
            .on_press(Message::ToggleSyncScroll),
    ]
    .align_items(iced::Alignment::Center);

    if preview.show_raw_markdown {
        controls_row = controls_row.push(Space::with_width(6)).push(
            button(text(scope_label).size(12))
                .padding([5, 10])
                .on_press(Message::TogglePageMarkdownScope),
        );
    }

    if total_review_blocks > 0 {
        controls_row = controls_row.push(Space::with_width(6)).push(
            button(
                text(format!("Review ({}) -> Next", total_review_blocks))
                    .size(12)
                    .style(Color::from_rgb(1.0, 0.92, 0.72)),
            )
            .padding([5, 10])
            .on_press(Message::JumpNextReviewBlock),
        );
    }

    // Main unified single display area on the right
    let main_body: Element<'a, Message> = if preview.show_raw_markdown {
        let displayed_markdown = if preview.page_scope_only {
            extract_page_markdown_section(markdown, current_page)
        } else {
            markdown
        };
        scrollable(
            column![text(displayed_markdown.to_string()).size(13)]
                .padding([4, 16, 12, 4])
                .width(Length::Fill),
        )
        .id(markdown_scroll_id())
        .on_scroll(Message::MarkdownScrolled)
        .height(Length::Fill)
        .into()
    } else {
        let mut block_col = column![].spacing(8).padding([4, 16, 12, 2]).width(Length::Fill);

        // Selected block action strip / inline editor right at the top when a block is active
        if let Some(sel_id) = selected_block_id {
            let short_id: String = sel_id.chars().take(16).collect();
            let editor_panel: Element<'a, Message> = if preview.is_direct_editing {
                column![
                    text(format!("Editing Block {}", short_id))
                        .size(12)
                        .font(BOLD_FONT)
                        .style(Color::from_rgb(0.18, 0.45, 0.88)),
                    Space::with_height(6),
                    text_editor(block_editor)
                        .on_action(Message::DirectEditAction)
                        .height(Length::Fixed(130.0)),
                    Space::with_height(6),
                    row![
                        button(text("Save Edit").size(12))
                            .padding([5, 10])
                            .on_press(Message::ApplyDirectEditClicked),
                        Space::with_width(8),
                        button(text("Cancel").size(12))
                            .padding([5, 10])
                            .on_press(Message::CancelDirectEditClicked),
                    ]
                    .align_items(iced::Alignment::Center),
                ]
                .into()
            } else {
                let mut re_ocr_btn = button(
                    text(if preview.is_patching {
                        "Re-OCR Running..."
                    } else {
                        "Tier-2 Re-OCR (192 DPI)"
                    })
                    .size(12),
                )
                .padding([5, 10]);
                if !preview.is_patching {
                    re_ocr_btn = re_ocr_btn.on_press(Message::ReOcrBlockClicked);
                }

                row![
                    text(format!("Selected: {}", short_id))
                        .size(12)
                        .font(BOLD_FONT)
                        .style(Color::from_rgb(0.18, 0.45, 0.88)),
                    Space::with_width(Length::Fill),
                    button(text("Tier-1 Edit").size(12))
                        .padding([5, 10])
                        .on_press(Message::StartDirectEditClicked),
                    Space::with_width(6),
                    re_ocr_btn,
                    Space::with_width(6),
                    button(text("Clear").size(12))
                        .padding([5, 10])
                        .on_press(Message::BlockSelected(None)),
                ]
                .align_items(iced::Alignment::Center)
                .into()
            };

            block_col = block_col.push(
                container(editor_panel)
                    .width(Length::Fill)
                    .padding(10)
                    .style(iced::theme::Container::Custom(Box::new(
                        InlineEditorBoxStyle,
                    ))),
            );
        }

        // Full-width readable interactive blocks for the current page
        for block in blocks {
            let is_selected = selected_block_id == Some(block.id.as_str());
            let type_tag = block_type_label(block.block_type);

            let status_badge = if is_selected {
                Some(("SELECTED", Color::from_rgb(0.15, 0.44, 0.90)))
            } else if block.needs_review {
                Some(("LOW CONF", Color::from_rgb(0.82, 0.45, 0.04)))
            } else {
                None
            };

            let mut meta_row = row![
                text(type_tag)
                    .size(11)
                    .font(BOLD_FONT)
                    .style(Color::from_rgb(0.45, 0.50, 0.58)),
                Space::with_width(Length::Fill),
            ]
            .align_items(iced::Alignment::Center);

            if let Some((badge_txt, badge_color)) = status_badge {
                let badge_full = if block.needs_review && !is_selected {
                    format!("{} {:.0}%", badge_txt, block.confidence * 100.0)
                } else {
                    badge_txt.to_string()
                };
                meta_row = meta_row.push(
                    text(badge_full)
                        .size(11)
                        .font(BOLD_FONT)
                        .style(badge_color),
                );
            }

            let display_text = match block.block_type {
                BlockType::Image => format!("![Figure]({})", block.text.trim()),
                BlockType::Equation => format!("$$ {} $$", block.text.trim()),
                BlockType::ListItem => format!("• {}", block.text.trim()),
                _ => block.text.clone(),
            };

            let body_widget = match block.block_type {
                BlockType::Heading1 => text(display_text).size(18).font(BOLD_FONT),
                BlockType::Heading2 => text(display_text).size(15).font(BOLD_FONT),
                BlockType::Heading3 => text(display_text).size(14).font(BOLD_FONT),
                BlockType::Table | BlockType::Code => text(display_text).size(12),
                _ => text(display_text).size(13),
            };

            let card_content = column![meta_row, Space::with_height(4), body_widget]
                .width(Length::Fill);

            block_col = block_col.push(
                button(card_content)
                    .width(Length::Fill)
                    .padding([8, 12])
                    .style(iced::theme::Button::Custom(Box::new(BlockCardButtonStyle {
                        selected: is_selected,
                        needs_review: block.needs_review,
                    })))
                    .on_press(Message::BlockSelected(if is_selected {
                        None
                    } else {
                        Some(block.id.clone())
                    })),
            );
        }

        scrollable(block_col)
            .id(markdown_scroll_id())
            .on_scroll(Message::MarkdownScrolled)
            .height(Length::Fill)
            .into()
    };

    column![
        header_top,
        Space::with_height(8),
        controls_row,
        Space::with_height(10),
        main_body,
    ]
    .width(Length::FillPortion(1))
    .height(Length::Fill)
    .padding(20)
    .into()
}
