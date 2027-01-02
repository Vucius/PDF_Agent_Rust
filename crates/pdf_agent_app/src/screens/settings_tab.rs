use crate::commands::settings_commands::{HistorySummary, RuntimeReadiness};
use crate::components::{api_key_editor, provider_selector};
use crate::message::Message;
use crate::theme::BOLD_FONT;
use iced::widget::{button, column, row, scrollable, text, text_input, Space};
use iced::{Color, Element, Length};
use pdf_agent_core::config::PipelineConfig;

fn status_badge<'a>(label: &'a str, ok: bool) -> Element<'a, Message> {
    let (badge, color) = if ok {
        ("[OK]", Color::from_rgb(0.18, 0.80, 0.44))
    } else {
        ("[Missing]", Color::from_rgb(0.95, 0.61, 0.07))
    };
    row![
        text(label).width(Length::Fixed(240.0)).size(13),
        text(badge).size(13).font(BOLD_FONT).style(color),
    ]
    .spacing(10)
    .into()
}

#[allow(clippy::too_many_arguments)]
pub fn view<'a>(
    config: &'a PipelineConfig,
    api_key: &'a str,
    readiness: &'a RuntimeReadiness,
    settings_status: Option<&'a str>,
    is_downloading_models: bool,
    model_download_status: Option<&'a str>,
    is_probing_ollama: bool,
    ollama_models: &'a [String],
    ollama_status: Option<&'a str>,
    recent_history: &'a [HistorySummary],
) -> Element<'a, Message> {
    let title = text("Settings").size(28).font(BOLD_FONT);
    let is_ollama = config.llm.provider.eq_ignore_ascii_case("ollama");

    // LLM Section
    let mut llm_section = column![
        text("LLM / Local Ollama Configuration (Block Patching & VLM Mode)")
            .size(20)
            .font(BOLD_FONT),
        Space::with_height(8),
        provider_selector::view(&config.llm.provider),
        Space::with_height(5),
        row![
            text("Model Name:").width(Length::Fixed(220.0)),
            text_input(
                if is_ollama { "qwen2.5vl:7b" } else { "gpt-4o-mini" },
                &config.llm.model_name
            )
            .on_input(Message::LlmModelChanged)
            .width(Length::Fill),
        ]
        .spacing(10),
        Space::with_height(5),
        row![
            text("API Base URL:").width(Length::Fixed(220.0)),
            text_input(
                if is_ollama {
                    "http://localhost:11434"
                } else {
                    "https://api.openai.com/v1"
                },
                &config.llm.base_url
            )
            .on_input(Message::LlmBaseUrlChanged)
            .width(Length::Fill),
        ]
        .spacing(10),
        Space::with_height(5),
    ]
    .spacing(8);

    if is_ollama {
        let mut detect_btn = button(text(if is_probing_ollama {
            "Detecting Ollama Models..."
        } else {
            "Detect Local Ollama Models"
        }).size(13))
        .padding(7);
        if !is_probing_ollama {
            detect_btn = detect_btn.on_press(Message::DetectOllamaModelsClicked);
        }

        let mut ollama_row = row![
            text("Local Ollama:").width(Length::Fixed(220.0)),
            detect_btn,
        ]
        .spacing(10)
        .align_items(iced::Alignment::Center);

        if let Some(status) = ollama_status {
            let color = if status.starts_with("Ollama connection failed") {
                Color::from_rgb(0.95, 0.35, 0.30)
            } else {
                Color::from_rgb(0.18, 0.80, 0.44)
            };
            ollama_row = ollama_row.push(text(status).size(12).style(color));
        } else {
            ollama_row = ollama_row.push(
                text("No API key required (runs locally).")
                    .size(12)
                    .style(Color::from_rgb(0.18, 0.80, 0.44)),
            );
        }
        llm_section = llm_section.push(ollama_row);

        if !ollama_models.is_empty() {
            let mut pills = row![text("Installed Models:").width(Length::Fixed(220.0)).size(13)]
                .spacing(6)
                .align_items(iced::Alignment::Center);
            for model in ollama_models.iter().take(6) {
                pills = pills.push(
                    button(text(model).size(12))
                        .padding(5)
                        .on_press(Message::SelectOllamaModel(model.clone())),
                );
            }
            llm_section = llm_section.push(pills);
        }
    } else {
        llm_section = llm_section.push(api_key_editor::view(api_key, true));
    }

    llm_section = llm_section.push(Space::with_height(5)).push(
        row![
            text("Daily Token Limit:").width(Length::Fixed(220.0)),
            text_input("50000", &config.llm.daily_limit.to_string())
                .on_input(Message::LlmLimitChanged)
                .width(Length::Fill),
        ]
        .spacing(10),
    );

    // Pipeline & OCR Section
    let models_dir_val = config.models.models_dir.as_deref().unwrap_or("");
    let pipeline_section = column![
        text("Pipeline & Local Engine Settings")
            .size(20)
            .font(BOLD_FONT),
        Space::with_height(8),
        row![
            text("OCR Mode (auto / always / never / vlm / auto+vlm):").width(Length::Fixed(220.0)),
            text_input("auto", &config.ocr_mode)
                .on_input(Message::OcrModeChanged)
                .width(Length::Fill),
        ]
        .spacing(10),
        Space::with_height(5),
        row![
            text("Output Format (markdown / json / html):").width(Length::Fixed(220.0)),
            text_input("markdown", &config.output_format)
                .on_input(Message::OutputFormatChanged)
                .width(Length::Fill),
        ]
        .spacing(10),
        Space::with_height(5),
        row![
            text("Page Range (all, 1-3, 5):").width(Length::Fixed(220.0)),
            text_input("all", &config.page_range_spec)
                .on_input(Message::PageRangeChanged)
                .width(Length::Fill),
        ]
        .spacing(10),
        Space::with_height(5),
        row![
            text("Models Directory (optional override):").width(Length::Fixed(220.0)),
            text_input(
                "Auto-detected from OS App Support / models/",
                models_dir_val,
            )
            .on_input(Message::ModelsDirChanged)
            .width(Length::Fill),
        ]
        .spacing(10),
    ]
    .spacing(8);

    // Local Runtime & Models Readiness Section
    let readiness_section = column![
        text("Local Runtime & Models Status")
            .size(20)
            .font(BOLD_FONT),
        Space::with_height(6),
        text(format!(
            "Resolved Models Dir: {}",
            readiness.models_dir.display()
        ))
        .size(12)
        .style(Color::from_rgb(0.65, 0.65, 0.72)),
        text(format!(
            "Saved Conversion History Records: {}",
            recent_history.len()
        ))
        .size(12)
        .style(Color::from_rgb(0.65, 0.65, 0.72)),
        Space::with_height(4),
        status_badge("PDFium Native Backend", readiness.pdfium_ready),
        status_badge("Layout Model (PP-DocLayout)", readiness.layout_ready),
        status_badge("OCR Detection (PP-OCRv5 Det)", readiness.detection_ready),
        status_badge("OCR Recognition (PP-OCRv5 Rec)", readiness.recognition_ready),
        status_badge("OCR Dictionary (ppocr_keys.txt)", readiness.dict_ready),
        status_badge("Math recognition + detection (optional)",
            crate::commands::model_download::formula_available(&readiness.models_dir)),
        Space::with_height(8),
        {
            let mut dl_btn = button(if is_downloading_models {
                "Downloading & Verifying Models..."
            } else {
                "Download / Verify OCR + Math Models (~188 MB, see models/README.md)"
            })
            .padding(8);
            if !is_downloading_models {
                dl_btn = dl_btn.on_press(Message::DownloadModelsClicked);
            }
            let mut dl_row = row![dl_btn]
                .spacing(10)
                .align_items(iced::Alignment::Center);
            if let Some(msg) = model_download_status {
                let color = if msg.starts_with("Model download failed") {
                    Color::from_rgb(0.95, 0.35, 0.30)
                } else {
                    Color::from_rgb(0.18, 0.80, 0.44)
                };
                dl_row = dl_row.push(text(msg).size(12).style(color));
            }
            dl_row
        },
    ]
    .spacing(4);

    let save_btn = button("Save Settings to Storage")
        .on_press(Message::SaveSettingsClicked)
        .padding(10);

    let mut save_row = row![save_btn]
        .spacing(12)
        .align_items(iced::Alignment::Center);
    if let Some(status) = settings_status {
        save_row = save_row.push(
            text(status)
                .size(13)
                .style(Color::from_rgb(0.18, 0.80, 0.44)),
        );
    }

    let mut history_section = column![
        text("Recent Conversion History").size(20).font(BOLD_FONT),
        Space::with_height(6),
    ]
    .spacing(6);

    if recent_history.is_empty() {
        history_section = history_section.push(
            text("No conversion records saved yet.")
                .size(13)
                .style(Color::from_rgb(0.65, 0.65, 0.72)),
        );
    } else {
        for item in recent_history.iter().take(10) {
            let label = format!(
                "{}  —  {} ({} pages)",
                item.file_name, item.status, item.total_pages
            );
            let mut r = row![text(label).size(13).width(Length::Fill)]
                .spacing(10)
                .align_items(iced::Alignment::Center);
            if item.status == "completed" {
                r = r.push(
                    button(text("Open in Workspace").size(12))
                        .on_press(Message::OpenHistoryJobClicked(item.job_id.clone())),
                );
            }
            history_section = history_section.push(r);
        }
    }

    let content = column![
        title,
        Space::with_height(16),
        llm_section,
        Space::with_height(18),
        pipeline_section,
        Space::with_height(18),
        readiness_section,
        Space::with_height(18),
        history_section,
        Space::with_height(20),
        save_row,
    ]
    .padding(30)
    .width(Length::Fill);

    scrollable(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
