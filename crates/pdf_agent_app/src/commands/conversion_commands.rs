use crate::message::Message;
use iced::Command;
use pdf_agent_core::config::PipelineConfig;
use pdf_agent_core::runtime::JobManager;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedReceiver;
use pdf_agent_core::pipeline::job_event::JobEvent;

pub fn start_conversion_cmd(
    job_id: String,
    file_path: PathBuf,
    pdf_password: Option<String>,
    config: PipelineConfig,
    api_key: String,
    job_manager: Arc<JobManager>,
    event_receiver: Arc<tokio::sync::Mutex<Option<UnboundedReceiver<JobEvent>>>>,
) -> Command<Message> {
    let job_id_for_err = job_id.clone();
    Command::perform(
        async move {
            let open_res = tokio::task::spawn_blocking(move || {
                pdf_agent_pdf::PdfProvider::open_with_password(&file_path, pdf_password.as_deref())
                    .map_err(|e| e.to_string())
            })
            .await
            .map_err(|e| e.to_string())?;

            let provider = open_res?;
            let provider_arc = Arc::new(provider);
            let mut registry = pdf_agent_core::context::ServiceRegistry::new();

            let model_manager = Arc::new(pdf_agent_inference::ModelManager::from_config(
                config.models.clone(),
            ));

            let ocr_predictor = Arc::new(
                pdf_agent_inference::predictors::OcrPredictor::with_manager(model_manager.clone()),
            );
            let ocr_service = Arc::new(pdf_agent_core::providers::traits::OcrService::new(
                ocr_predictor,
            ));
            registry.register(ocr_service);

            let layout_predictor = Arc::new(
                pdf_agent_inference::predictors::LayoutPredictor::with_manager(model_manager),
            );
            let layout_service = Arc::new(pdf_agent_core::providers::traits::LayoutService::new(
                layout_predictor,
            ));
            registry.register(layout_service);

            let llm_service = pdf_agent_llm::create_llm_service(
                &config.llm.provider,
                api_key,
                config.llm.base_url.clone(),
                config.llm.model_name.clone(),
            );
            let llm_service_wrapper = Arc::new(
                pdf_agent_core::providers::traits::LlmServiceWrapper::new(llm_service),
            );
            registry.register(llm_service_wrapper);

            let ctx = Arc::new(pdf_agent_core::context::PipelineContext::new(
                config, registry,
            ));
            let rx = job_manager.start_job(job_id, provider_arc, ctx);

            let mut opt = event_receiver.lock().await;
            *opt = Some(rx);
            Ok::<(), String>(())
        },
        move |res| match res {
            Ok(()) => Message::NoOp,
            Err(error) => Message::JobFailed {
                job_id: job_id_for_err.clone(),
                error,
            },
        },
    )
}
