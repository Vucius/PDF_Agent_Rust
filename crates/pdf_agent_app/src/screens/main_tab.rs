use crate::commands::settings_commands::HistorySummary;
use crate::components;
use crate::message::Message;
use crate::panes;
use crate::state::main_state::MainState;
use crate::state::PreviewState;
use crate::theme::BOLD_FONT;
use iced::widget::{button, column, row, scrollable, text, text_editor, text_input, Space};
use iced::{Color, Element, Length};

#[allow(clippy::too_many_arguments)]
pub fn view<'a>(
    state: &'a MainState,
    feedback_input: &'a str,
    current_page: usize,
    total_pages: usize,
    cached_pdf_handle: Option<&'a iced::widget::image::Handle>,
    is_loading_image: bool,
    image_error: Option<&'a str>,
    selected_block_id: Option<&'a str>,
    block_editor: &'a text_editor::Content,
    diff_mode: bool,
    patch_preview: Option<&'a str>,
    history_index: usize,
    history_len: usize,
    config: &'a pdf_agent_core::config::PipelineConfig,
    preview: &'a PreviewState,
    recent_history: &'a [HistorySummary],
    logs: &'a [String],
    locked_pdf_path: Option<&'a std::path::Path>,
    pdf_password: &'a str,
) -> Element<'a, Message> {
    // 1. Build the left panel (PDF Preview & Navigation using cached BBox Overlay handle)
    let left_content = panes::pdf_pane::view(
        total_pages,
        current_page,
        is_loading_image,
        image_error,
        cached_pdf_handle,
        preview.zoom_level,
    );
    let left = column![left_content]
        .width(Length::FillPortion(1))
        .height(Length::Fill)
        .padding(20);

    // Version History Controls (shared for right panel)
    let mut undo_btn = button(text("Undo").size(12)).padding([5, 10]);
    if history_index > 0 {
        undo_btn = undo_btn.on_press(Message::UndoClicked);
    }
    let mut redo_btn = button(text("Redo").size(12)).padding([5, 10]);
    if history_index + 1 < history_len {
        redo_btn = redo_btn.on_press(Message::RedoClicked);
    }
    let history_controls = row![
        undo_btn,
        Space::with_width(6),
        text(format!("v{} / {}", history_index + 1, history_len)).size(13),
        Space::with_width(6),
        redo_btn,
    ]
    .align_items(iced::Alignment::Center);

    // 2. Build the right panel based on App state
    let right: Element<'a, Message> = match state {
        MainState::Empty => {
            let mut empty_col = column![
                text("Markdown Output").size(20).font(BOLD_FONT),
                Space::with_height(14),
                text("Drop a PDF anywhere, click 'Open PDF', or run 'Batch PDFs'."),
            ];
            if let Some(ref bmsg) = preview.batch_status {
                empty_col = empty_col
                    .push(Space::with_height(10))
                    .push(text(bmsg).size(13).style(Color::from_rgb(0.18, 0.80, 0.44)));
            }
            if !recent_history.is_empty() {
                empty_col = empty_col
                    .push(Space::with_height(20))
                    .push(text("Recent Conversions").size(16).font(BOLD_FONT))
                    .push(Space::with_height(8));
                let mut hist_list = column![].spacing(6);
                for item in recent_history.iter().take(8) {
                    let label = format!(
                        "{}  ({} pages · {})",
                        item.file_name, item.total_pages, item.status
                    );
                    let mut entry_row = row![text(label).size(13).width(Length::Fill)]
                        .spacing(8)
                        .align_items(iced::Alignment::Center);
                    if item.status == "completed" {
                        entry_row = entry_row.push(
                            button(text("Open").size(12))
                                .on_press(Message::OpenHistoryJobClicked(item.job_id.clone())),
                        );
                    }
                    hist_list = hist_list.push(entry_row);
                }
                empty_col = empty_col.push(scrollable(hist_list).height(Length::Fill));
            }
            empty_col.width(Length::FillPortion(1)).padding(20).into()
        }

        MainState::PdfLoaded {
            file_path,
            page_count,
        } => column![
            text("Markdown Output").size(20).font(BOLD_FONT),
            Space::with_height(10),
            text(format!(
                "Loaded: {:?}",
                file_path.file_name().unwrap_or_default()
            )),
            text(format!("Total pages: {}", page_count)),
            Space::with_height(20),
            text("PDF loaded. Click 'Convert' to extract Markdown.")
        ]
        .width(Length::FillPortion(1))
        .padding(20)
        .into(),

        MainState::Converting {
            file_path,
            progress,
        } => {
            let smoothed = preview.progress_tween.value_at(preview.anim_now);
            let pulse = preview.conversion_pulse_phase();
            components::progress_view::view(file_path, progress, smoothed, pulse)
        }

        MainState::Converted {
            markdown, document, ..
        } => {
            if diff_mode {
                if let Some(patch_md) = patch_preview {
                    panes::diff_pane::view(markdown, patch_md, history_controls.into())
                } else {
                    panes::markdown_pane::view(
                        markdown,
                        document,
                        current_page,
                        selected_block_id,
                        block_editor,
                        preview,
                        history_controls.into(),
                    )
                }
            } else {
                panes::markdown_pane::view(
                    markdown,
                    document,
                    current_page,
                    selected_block_id,
                    block_editor,
                    preview,
                    history_controls.into(),
                )
            }
        }

        MainState::Failed { error, .. } => {
            let mut fail_col = column![
                text("Notice / Load Error").size(20).font(BOLD_FONT),
                Space::with_height(14),
                text(error.clone()).style(Color::from_rgb(1.0, 0.35, 0.35)),
            ];
            if let Some(locked_path) = locked_pdf_path {
                fail_col = fail_col
                    .push(Space::with_height(16))
                    .push(
                        text(format!(
                            "Enter password to unlock: {}",
                            locked_path
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_default()
                        ))
                        .size(14),
                    )
                    .push(Space::with_height(8))
                    .push(
                        row![
                            text_input("PDF Password...", pdf_password)
                                .secure(true)
                                .on_input(Message::PdfPasswordChanged)
                                .on_submit(Message::UnlockPdfClicked)
                                .width(Length::Fixed(260.0)),
                            Space::with_width(8),
                            button("Unlock PDF").on_press(Message::UnlockPdfClicked),
                        ]
                        .align_items(iced::Alignment::Center),
                    );
            }
            fail_col.width(Length::FillPortion(1)).padding(20).into()
        }
    };

    let main_content = row![left, right]
        .spacing(20)
        .width(Length::Fill)
        .height(Length::Fill);

    let is_pdf_loaded = !matches!(
        state,
        MainState::Empty
            | MainState::Converting { .. }
            | MainState::Failed {
                file_path: None,
                ..
            }
    ) && locked_pdf_path.is_none();
    let is_converting = matches!(state, MainState::Converting { .. });
    let is_converted = matches!(state, MainState::Converted { .. });

    let actions = components::toolbar::view(
        is_pdf_loaded,
        is_converting,
        is_converted,
        preview.is_batch_running,
    );
    let feedback =
        components::feedback_box::view(feedback_input, selected_block_id, preview.is_patching);

    // Status bar at the very bottom (ui-interaction-spec §2.4)
    let estimated_tokens = if let MainState::Converted { document, .. } = state {
        Some(pdf_agent_core::pipeline::cost_estimator::estimate_cost(document).estimated_tokens)
    } else {
        None
    };
    let status_bar = components::status_bar::view(
        state,
        &config.ocr_mode,
        &config.output_format,
        preview.tokens_used_today,
        config.llm.daily_limit,
        preview.sync_enabled,
        estimated_tokens,
    );

    let mut root = column![
        main_content,
        Space::with_height(10),
        row![actions, Space::with_width(20), feedback]
            .padding(10)
            .align_items(iced::Alignment::Center),
    ];

    if preview.show_logs {
        root = root.push(panes::log_pane::view(logs));
    }

    root.push(status_bar)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
