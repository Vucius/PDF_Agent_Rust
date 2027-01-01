use crate::message::Message;
use iced::Command;
use std::path::PathBuf;

pub fn load_pdf_cmd(path: PathBuf) -> Command<Message> {
    load_pdf_with_password_cmd(path, None)
}

pub fn load_pdf_with_password_cmd(path: PathBuf, password: Option<String>) -> Command<Message> {
    let is_pdf = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("pdf"))
        .unwrap_or(false);

    if !is_pdf {
        return Command::perform(
            async move { format!("Unsupported file type (expected .pdf): {}", path.display()) },
            Message::PdfLoadFailed,
        );
    }

    let path_for_err = path.clone();
    Command::perform(
        async move {
            tokio::task::spawn_blocking(move || {
                let provider =
                    pdf_agent_pdf::PdfProvider::open_with_password(&path, password.as_deref())
                        .map_err(|e| e.to_string())?;
                use pdf_agent_core::providers::traits::DocumentProvider;
                let page_count = provider.page_count().unwrap_or(0);
                Ok::<(PathBuf, usize), String>((path, page_count))
            })
            .await
            .map_err(|e| e.to_string())?
        },
        move |result| match result {
            Ok((path, page_count)) => Message::PdfLoaded { path, page_count },
            Err(e) if e.to_ascii_lowercase().contains("password") => {
                Message::PdfPasswordRequired(path_for_err)
            }
            Err(e) => Message::PdfLoadFailed(e),
        },
    )
}

pub fn pick_batch_files_cmd(
    config: pdf_agent_core::config::PipelineConfig,
    api_key: String,
) -> Command<Message> {
    Command::perform(
        async move {
            let files = rfd::AsyncFileDialog::new()
                .add_filter("PDF files", &["pdf"])
                .pick_files()
                .await;

            let Some(handles) = files else {
                return Err("Batch conversion cancelled (no files selected).".to_string());
            };
            if handles.is_empty() {
                return Err("No PDF files selected.".to_string());
            }

            let out_dir = rfd::AsyncFileDialog::new()
                .set_title("Select Output Folder for Batch Conversion")
                .pick_folder()
                .await;
            let Some(out_handle) = out_dir else {
                return Err("Batch conversion cancelled (no output folder selected).".to_string());
            };
            let output_dir = out_handle.path().to_path_buf();
            let paths: Vec<PathBuf> = handles.into_iter().map(|h| h.path().to_path_buf()).collect();

            run_batch_conversion(paths, output_dir, config, api_key).await
        },
        Message::BatchCompleted,
    )
}

async fn run_batch_conversion(
    paths: Vec<PathBuf>,
    output_dir: PathBuf,
    config: pdf_agent_core::config::PipelineConfig,
    api_key: String,
) -> Result<String, String> {
    use pdf_agent_core::context::{PipelineContext, ServiceRegistry};
    use pdf_agent_core::pipeline::cancel_token::CancelToken;
    use pdf_agent_core::pipeline::converter::PdfConverter;
    use std::sync::Arc;

    let pool_cfg = pdf_agent_core::runtime::worker_pool::WorkerPoolConfig::default();
    let max_parallel = pool_cfg.max_concurrent_jobs.clamp(1, 2);
    let semaphore = Arc::new(tokio::sync::Semaphore::new(max_parallel));
    let model_manager = Arc::new(pdf_agent_inference::ModelManager::from_config(
        config.models.clone(),
    ));

    let ext = match config.output_format.trim().to_ascii_lowercase().as_str() {
        "json" => "json",
        "html" => "html",
        _ => "md",
    };

    let mut tasks = Vec::with_capacity(paths.len());
    let mut stems = std::collections::HashSet::new();
    for path in &paths {
        let stem = path.file_stem().ok_or("Missing PDF filename")?.to_string_lossy();
        if !stems.insert(stem.to_lowercase()) {
            return Err(format!("Duplicate batch output name: {stem}"));
        }
    }
    for pdf_path in paths {
        let sem = semaphore.clone();
        let cfg = config.clone();
        let key = api_key.clone();
        let out_dir = output_dir.clone();
        let mgr = model_manager.clone();
        let ext_str = ext.to_string();

        tasks.push(tokio::spawn(async move {
            let _permit = sem.acquire_owned().await.map_err(|e| e.to_string())?;
            tokio::task::spawn_blocking(move || {
                let provider =
                    pdf_agent_pdf::PdfProvider::open(&pdf_path).map_err(|e| e.to_string())?;

                let mut registry = ServiceRegistry::new();
                let ocr = Arc::new(pdf_agent_inference::predictors::OcrPredictor::with_manager(
                    mgr.clone(),
                ));
                registry.register(Arc::new(
                    pdf_agent_core::providers::traits::OcrService::new(ocr),
                ));
                let layout = Arc::new(
                    pdf_agent_inference::predictors::LayoutPredictor::with_manager(mgr),
                );
                registry.register(Arc::new(
                    pdf_agent_core::providers::traits::LayoutService::new(layout),
                ));
                let llm = pdf_agent_llm::create_llm_service(
                    &cfg.llm.provider,
                    key,
                    cfg.llm.base_url.clone(),
                    cfg.llm.model_name.clone(),
                );
                registry.register(Arc::new(
                    pdf_agent_core::providers::traits::LlmServiceWrapper::new(llm),
                ));

                let ctx = PipelineContext::new(cfg, registry);
                let cancel = CancelToken::new();
                let job_id = format!(
                    "batch_{}_{}",
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis())
                        .unwrap_or(0),
                    pdf_path
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "doc".to_string())
                );

                let converter = PdfConverter::new();
                let (rendered, document) = tokio::runtime::Handle::current()
                    .block_on(converter.convert(&job_id, &provider, &ctx, &cancel, None))
                    .map_err(|e| format!("{}: {}", pdf_path.display(), e))?;

                let stem = pdf_path
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "document".to_string());
                // Image filenames are page-local. Keep each document's assets separate.
                let doc_dir = out_dir.join(format!("{stem}_output"));
                std::fs::create_dir_all(&doc_dir).map_err(|e| e.to_string())?;
                let out_file = doc_dir.join(format!("{}.{}", stem, ext_str));
                pdf_agent_pdf::export_document_images(&provider, &document, &doc_dir, 150)
                    .map_err(|e| e.to_string())?;
                std::fs::write(&out_file, &rendered).map_err(|e| e.to_string())?;

                crate::commands::settings_commands::persist_conversion_job(
                    &job_id,
                    &pdf_path,
                    document.pages.len(),
                    Some(&rendered),
                    None,
                );
                Ok::<(), String>(())
            })
            .await
            .map_err(|e| e.to_string())?
        }));
    }

    let mut succeeded = 0usize;
    let mut failed = 0usize;
    for t in tasks {
        match t.await {
            Ok(Ok(())) => succeeded += 1,
            _ => failed += 1,
        }
    }

    let _ = opener::open(&output_dir);
    Ok(format!(
        "Batch complete: {} succeeded, {} failed -> {}",
        succeeded,
        failed,
        output_dir.display()
    ))
}

pub fn pick_file_cmd() -> Command<Message> {
    Command::perform(
        async {
            let file = rfd::AsyncFileDialog::new()
                .add_filter("PDF files", &["pdf"])
                .pick_file()
                .await;
            let handle = file?;
            let path = handle.path().to_path_buf();
            let path_for_err = path.clone();
            let open_res = tokio::task::spawn_blocking(move || {
                let provider = pdf_agent_pdf::PdfProvider::open(&path).map_err(|e| e.to_string())?;
                use pdf_agent_core::providers::traits::DocumentProvider;
                let page_count = provider.page_count().unwrap_or(0);
                Ok::<(PathBuf, usize), String>((path, page_count))
            })
            .await;

            Some(match open_res {
                Ok(Ok((path, page_count))) => Ok((path, page_count)),
                Ok(Err(e)) => Err((path_for_err, e)),
                Err(e) => Err((path_for_err, e.to_string())),
            })
        },
        |opt| match opt {
            None => Message::NoOp,
            Some(Ok((path, page_count))) => Message::PdfLoaded { path, page_count },
            Some(Err((path, e))) if e.to_ascii_lowercase().contains("password") => {
                Message::PdfPasswordRequired(path)
            }
            Some(Err((_, e))) => Message::PdfLoadFailed(e),
        },
    )
}

pub fn render_page_cmd(path: PathBuf, page_index: usize, dpi: u32) -> Command<Message> {
    render_page_with_password_cmd(path, page_index, dpi, None)
}

pub fn render_page_with_password_cmd(
    path: PathBuf,
    page_index: usize,
    dpi: u32,
    password: Option<String>,
) -> Command<Message> {
    Command::perform(
        async move {
            tokio::task::spawn_blocking(move || {
                let provider =
                    pdf_agent_pdf::PdfProvider::open_with_password(&path, password.as_deref())
                        .map_err(|e| pdf_agent_core::error::Error::Pdf(e.to_string()))?;
                use pdf_agent_core::providers::traits::DocumentProvider;
                provider.render_page(page_index, dpi)
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())
        },
        move |result| match result {
            Ok(img) => Message::PageImageLoaded { page_index, image: img },
            Err(e) => Message::PageImageLoadFailed(e),
        }
    )
}

pub fn export_markdown_cmd(
    markdown: String,
    document: pdf_agent_core::schema::document::Document,
    source_pdf: Option<PathBuf>,
    pdf_password: Option<String>,
    default_filename: String,
) -> Command<Message> {
    Command::perform(
        async move {
            let file = rfd::AsyncFileDialog::new()
                .set_file_name(&default_filename)
                .add_filter("Markdown files", &["md"])
                .save_file()
                .await;

            if let Some(file_handle) = file {
                let path = file_handle.path().to_path_buf();
                let has_images = document.pages.iter().flat_map(|p| &p.blocks)
                    .any(|b| b.block_type == pdf_agent_core::schema::block_type::BlockType::Image);
                if has_images {
                    let pdf_path = source_pdf.ok_or("Cannot export images without the source PDF")?;
                    let parent = path.parent().ok_or("Missing export directory")?.to_path_buf();
                    tokio::task::spawn_blocking(move || {
                        let provider = pdf_agent_pdf::PdfProvider::open_with_password(
                            &pdf_path, pdf_password.as_deref(),
                        ).map_err(|e| e.to_string())?;
                        pdf_agent_pdf::export_document_images(&provider, &document, &parent, 150)
                            .map_err(|e| e.to_string())
                    }).await.map_err(|e| e.to_string())??;
                }
                tokio::fs::write(&path, markdown)
                    .await
                    .map_err(|e| e.to_string())?;

                if let Some(parent) = path.parent() {
                    let _ = opener::open(parent);
                }

                Ok(path.to_string_lossy().to_string())
            } else {
                Err("Export cancelled by user".to_string())
            }
        },
        Message::ExportCompleted,
    )
}

pub fn export_html_cmd(
    document: pdf_agent_core::schema::document::Document,
    config: pdf_agent_core::config::PipelineConfig,
    source_pdf: Option<PathBuf>,
    pdf_password: Option<String>,
    default_filename: String,
) -> Command<Message> {
    Command::perform(
        async move {
            let file = rfd::AsyncFileDialog::new()
                .set_file_name(&default_filename)
                .add_filter("HTML files", &["html", "htm"])
                .save_file()
                .await;

            if let Some(file_handle) = file {
                let path = file_handle.path().to_path_buf();
                let ctx = pdf_agent_core::context::PipelineContext::new(
                    config,
                    pdf_agent_core::context::ServiceRegistry::new(),
                );
                use pdf_agent_core::renderers::traits::DocumentRenderer;
                let html = pdf_agent_core::renderers::html_renderer::HtmlRenderer
                    .render(&document, &ctx)
                    .map_err(|e| e.to_string())?;
                tokio::fs::write(&path, html)
                    .await
                    .map_err(|e| e.to_string())?;

                if let (Some(pdf_path), Some(parent)) = (source_pdf, path.parent()) {
                    let parent_owned = parent.to_path_buf();
                    let _ = tokio::task::spawn_blocking(move || {
                        if let Ok(provider) = pdf_agent_pdf::PdfProvider::open_with_password(
                            &pdf_path,
                            pdf_password.as_deref(),
                        ) {
                            let _ = pdf_agent_pdf::export_document_images(
                                &provider,
                                &document,
                                &parent_owned,
                                150,
                            );
                        }
                    })
                    .await;
                }

                if let Some(parent) = path.parent() {
                    let _ = opener::open(parent);
                }

                Ok(path.to_string_lossy().to_string())
            } else {
                Err("Export cancelled by user".to_string())
            }
        },
        Message::ExportCompleted,
    )
}

pub fn export_json_cmd(document: pdf_agent_core::schema::document::Document, default_filename: String) -> Command<Message> {
    Command::perform(
        async move {
            let file = rfd::AsyncFileDialog::new()
                .set_file_name(&default_filename)
                .add_filter("JSON files", &["json"])
                .save_file()
                .await;
            
            if let Some(file_handle) = file {
                let path = file_handle.path().to_path_buf();
                let json = serde_json::to_string_pretty(&document).map_err(|e| e.to_string())?;
                tokio::fs::write(&path, json).await.map_err(|e| e.to_string())?;
                
                // Open the folder
                if let Some(parent) = path.parent() {
                    let _ = opener::open(parent);
                }
                
                Ok(path.to_string_lossy().to_string())
            } else {
                Err("Export cancelled by user".to_string())
            }
        },
        Message::ExportCompleted
    )
}
