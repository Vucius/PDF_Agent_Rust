use crate::commands::settings_commands::{
    load_persisted_config, load_recent_history, HistorySummary, RuntimeReadiness,
};
use crate::message::{Message, Route};
use crate::screens::{main_tab, settings_tab};
use crate::state::{MainState, PreviewState};
use iced::widget::{button, column, row, text_editor, Space};
use iced::{executor, Application, Command, Element, Length, Subscription, Theme};
use pdf_agent_core::pipeline::job_event::JobEvent;
use pdf_agent_core::runtime::JobManager;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedReceiver;

pub struct App {
    pub smoke: bool,
    pub route: Route,
    pub main_state: MainState,
    pub feedback_input: String,
    pub job_manager: Arc<JobManager>,
    pub current_job_id: Option<String>,
    pub current_file_path: Option<PathBuf>,
    pub event_receiver: Arc<tokio::sync::Mutex<Option<UnboundedReceiver<JobEvent>>>>,
    pub current_page_index: usize,
    pub total_pages: usize,
    pub rendered_page_image: Option<pdf_agent_core::providers::traits::PageImage>,
    /// Pre-composited PDF preview handle with low-confidence & selected block overlays,
    /// rebuilt only on page/selection/document changes instead of every UI frame.
    pub cached_pdf_handle: Option<iced::widget::image::Handle>,
    pub is_loading_image: bool,
    pub image_error: Option<String>,
    pub selected_block_id: Option<String>,
    pub block_editor: text_editor::Content,
    pub diff_mode: bool,
    pub patch_preview: Option<String>,
    pub history: Vec<(pdf_agent_core::schema::document::Document, String)>,
    pub history_index: usize,
    pub config: pdf_agent_core::config::PipelineConfig,
    pub api_key: String,
    pub pdf_password: String,
    pub locked_pdf_path: Option<PathBuf>,
    pub preview: PreviewState,
    pub runtime_readiness: RuntimeReadiness,
    pub recent_history: Vec<HistorySummary>,
    pub logs: Vec<String>,
    pub last_window_size_saved: (u32, u32),
    pub last_window_save_at: Option<std::time::Instant>,
}

impl App {
    pub fn push_log(&mut self, entry: impl Into<String>) {
        self.logs.push(entry.into());
        if self.logs.len() > 200 {
            let overflow = self.logs.len() - 200;
            self.logs.drain(0..overflow);
        }
    }
}

impl Application for App {
    type Executor = executor::Default;
    type Message = Message;
    type Theme = Theme;
    type Flags = bool;

    fn new(smoke: bool) -> (Self, Command<Self::Message>) {
        let config = if smoke { Default::default() } else { load_persisted_config() };
        let runtime_readiness = RuntimeReadiness::probe(&config);
        let api_key = if smoke {
            String::new()
        } else {
            pdf_agent_storage::KeyringStore::new()
                .get_api_key(&config.llm.provider)
                .unwrap_or_default()
        };
        let mut preview = PreviewState::default();
        if let Some(db) = (!smoke).then(|| pdf_agent_storage::DbConnection::open_default().ok()).flatten() {
            let today = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| format!("day_{}", d.as_secs() / 86400))
                .unwrap_or_else(|_| "today".to_string());
            preview.tokens_used_today = db.get_tokens_used(&today).unwrap_or(0);
        }
        let recent_history = if smoke { Vec::new() } else { load_recent_history(15) };
        let startup = if smoke {
            let math = crate::commands::model_download::formula_available(&runtime_readiness.models_dir);
            Command::perform(async move {
                let sample = if math { "scanned_equation.pdf" } else { "scanned_image_only.pdf" };
                PathBuf::from("crates/pdf_agent_pdf/tests/fixtures").join(sample)
            }, Message::FileDropped)
        } else {
            Command::none()
        };
        preview.recent_jobs_count = recent_history.len();

        (
            Self {
                smoke,
                route: Route::Main,
                main_state: MainState::Empty,
                feedback_input: String::new(),
                job_manager: Arc::new(JobManager::new()),
                current_job_id: None,
                current_file_path: None,
                event_receiver: Arc::new(tokio::sync::Mutex::new(None)),
                current_page_index: 0,
                total_pages: 0,
                rendered_page_image: None,
                cached_pdf_handle: None,
                is_loading_image: false,
                image_error: None,
                selected_block_id: None,
                block_editor: text_editor::Content::new(),
                diff_mode: false,
                patch_preview: None,
                history: Vec::new(),
                history_index: 0,
                config,
                api_key,
                pdf_password: String::new(),
                locked_pdf_path: None,
                preview,
                runtime_readiness,
                recent_history,
                logs: vec!["Application initialized.".to_string()],
                last_window_size_saved: (0, 0),
                last_window_save_at: None,
            },
            startup,
        )
    }

    fn title(&self) -> String {
        // Dynamic title per ui-interaction-spec §2.1
        if let Some(ref path) = self.current_file_path {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            format!("PDF_Agent_Rust — {}", name)
        } else {
            "PDF_Agent_Rust - PDF to Markdown Converter".to_string()
        }
    }

    fn update(&mut self, message: Self::Message) -> Command<Self::Message> {
        if self.smoke {
            match &message {
                Message::PageImageLoaded { .. } => {
                    let _ = crate::update_handler::handle_message(self, message);
                    return crate::update_handler::handle_message(self, Message::ConvertClicked);
                }
                Message::JobFinished { markdown, .. } => {
                    let math = crate::commands::model_download::formula_available(&self.runtime_readiness.models_dir);
                    let valid = if math {
                        markdown.contains("SCANNED MATH NOTES")
                            && markdown.contains(r"\frac{x^{2}+1}{x+3}")
                            && markdown.contains("assets/p1_formula2.png")
                    } else {
                        markdown.contains("SCANNED DOCUMENT PAGE")
                    };
                    if self.cached_pdf_handle.is_some() && valid {
                        println!("GUI_SMOKE_OK preview + OCR + Markdown (formula OCR: {math})");
                    } else {
                        eprintln!("GUI smoke failed: missing preview or expected scan content");
                    }
                    return iced::window::close(iced::window::Id::MAIN);
                }
                Message::JobFailed { error, .. } | Message::PageImageLoadFailed(error)
                | Message::PdfLoadFailed(error) => {
                    eprintln!("GUI smoke failed: {error}");
                    return iced::window::close(iced::window::Id::MAIN);
                }
                Message::FileDropped(_) | Message::PdfLoaded { .. } | Message::JobProgressUpdate(_)
                | Message::ConvertJobStarted(_) => {}
                _ => return Command::none(),
            }
        }
        crate::update_handler::handle_message(self, message)
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let log_btn_label = if self.preview.show_logs {
            format!("Hide Logs ({})", self.logs.len())
        } else {
            format!("Logs ({})", self.logs.len())
        };
        let nav = row![
            button("Workspace").on_press(Message::TabChanged(Route::Main)),
            Space::with_width(10),
            button("Settings").on_press(Message::TabChanged(Route::Settings)),
            Space::with_width(Length::Fill),
            button(iced::widget::text(log_btn_label).size(13)).on_press(Message::ToggleLogsClicked),
        ]
        .padding(10)
        .align_items(iced::Alignment::Center)
        .width(Length::Fill);

        let content: Element<'_, Self::Message> = match self.route {
            Route::Main => main_tab::view(
                &self.main_state,
                &self.feedback_input,
                self.current_page_index,
                self.total_pages,
                self.cached_pdf_handle.as_ref(),
                self.is_loading_image,
                self.image_error.as_deref(),
                self.selected_block_id.as_deref(),
                &self.block_editor,
                self.diff_mode,
                self.patch_preview.as_deref(),
                self.history_index,
                self.history.len(),
                &self.config,
                &self.preview,
                &self.recent_history,
                &self.logs,
                self.locked_pdf_path.as_deref(),
                &self.pdf_password,
            ),
            Route::Settings => settings_tab::view(
                &self.config,
                &self.api_key,
                &self.runtime_readiness,
                self.preview.settings_status.as_deref(),
                self.preview.is_downloading_models,
                self.preview.model_download_status.as_deref(),
                self.preview.is_probing_ollama,
                &self.preview.ollama_models,
                self.preview.ollama_status.as_deref(),
                &self.recent_history,
            ),
        };

        if let Some(warning) = self.runtime_readiness.warning() {
            column![nav, button(warning).on_press(Message::TabChanged(Route::Settings)), content].into()
        } else {
            column![nav, content].into()
        }
    }

    fn subscription(&self) -> Subscription<Self::Message> {
        let rx_mutex = self.event_receiver.clone();
        let job_sub =
            Subscription::from_recipe(crate::subscriptions::job_events::JobEventsRecipe {
                rx_mutex,
            });
        let events_sub = iced::event::listen_with(|event, status| match event {
            iced::Event::Window(_, iced::window::Event::FileDropped(path)) => {
                Some(Message::FileDropped(path))
            }
            iced::Event::Window(_, iced::window::Event::Resized { width, height }) => {
                Some(Message::WindowResized(width, height))
            }
            iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, .. })
                if status == iced::event::Status::Ignored && modifiers.command() =>
            {
                match key.as_ref() {
                    iced::keyboard::Key::Character("o") => Some(Message::OpenFileClicked),
                    iced::keyboard::Key::Character("s") => Some(Message::ExportMarkdownClicked),
                    iced::keyboard::Key::Character("z") if modifiers.shift() => {
                        Some(Message::RedoClicked)
                    }
                    iced::keyboard::Key::Character("z") => Some(Message::UndoClicked),
                    iced::keyboard::Key::Character("y") => Some(Message::RedoClicked),
                    iced::keyboard::Key::Character("=") | iced::keyboard::Key::Character("+") => {
                        Some(Message::ZoomInClicked)
                    }
                    iced::keyboard::Key::Character("-") => Some(Message::ZoomOutClicked),
                    iced::keyboard::Key::Character("0") => Some(Message::ZoomResetClicked),
                    _ => None,
                }
            }
            _ => None,
        });
        let mut subs = vec![job_sub, events_sub];
        let is_converting = matches!(self.main_state, MainState::Converting { .. });
        if self.preview.has_active_animations(is_converting) {
            subs.push(
                iced::time::every(std::time::Duration::from_millis(33))
                    .map(|_| Message::AnimationTick(std::time::Instant::now())),
            );
        }
        Subscription::batch(subs)
    }
}
