#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod commands;
mod components;
mod easing;
mod message;
mod panes;
mod screens;
mod state;
mod subscriptions;
mod theme;
mod update_handler;

use app::App;
use iced::{window, Application, Settings, Size};

fn prepare_runtime() -> Result<(), Box<dyn std::error::Error>> {
    if !pdf_agent_pdf::is_pdfium_available() {
        return Err("Cannot load PDFium. Check PDFIUM_DYNAMIC_LIB_PATH.".into());
    }
    let dir = std::env::var("PDF_AGENT_MODELS_DIR")?;
    if dir.trim().is_empty() {
        return Err("PDF_AGENT_MODELS_DIR must name a model directory".into());
    }
    let runtime = tokio::runtime::Runtime::new()?;
    println!("{}", runtime.block_on(commands::model_download::prepare_models(dir.clone().into()))?);
    let manager = pdf_agent_inference::ModelManager::new(dir);
    drop(manager.get_layout_session()?);
    manager.release_layout_session();
    drop(manager.get_detection_session()?);
    manager.release_detection_session();
    drop(manager.get_recognition_session()?);
    manager.release_ocr_session();
    let count = manager.get_ocr_dictionary().len();
    if count != 18383 {
        return Err(format!("Unexpected dictionary length: {count}").into());
    }
    println!("PDFium and three ONNX sessions loaded successfully ({count} dictionary entries).");
    Ok(())
}

fn main() -> iced::Result {
    let arg = std::env::args_os().nth(1);
    if arg.as_deref() == Some(std::ffi::OsStr::new("--prepare-runtime")) {
        if let Err(e) = prepare_runtime() {
            eprintln!("Runtime preparation failed: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let smoke = arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-test"));
    let (w, h) = if smoke { (1280., 840.) } else { commands::settings_commands::load_window_size() };
    App::run(Settings {
        flags: smoke,
        window: window::Settings {
            size: Size::new(w, h),
            min_size: Some(Size::new(900.0, 620.0)),
            ..Default::default()
        },
        ..Default::default()
    })
}
