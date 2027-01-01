use crate::context::pipeline_context::PipelineContext;
use crate::pipeline::cancel_token::CancelToken;
use crate::pipeline::converter::PdfConverter;
use crate::pipeline::job_event::JobEvent;
use crate::providers::traits::DocumentProvider;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

pub struct ActiveJob {
    pub cancel_token: CancelToken,
}

pub struct JobManager {
    active_jobs: Arc<Mutex<HashMap<String, ActiveJob>>>,
    converter: Arc<PdfConverter>,
}

impl JobManager {
    pub fn new() -> Self {
        Self {
            active_jobs: Arc::new(Mutex::new(HashMap::new())),
            converter: Arc::new(PdfConverter::new()),
        }
    }

    pub fn start_job(
        &self,
        job_id: String,
        provider: Arc<dyn DocumentProvider>,
        ctx: Arc<PipelineContext>,
    ) -> UnboundedReceiver<JobEvent> {
        let (tx, rx) = unbounded_channel();
        let cancel_token = CancelToken::new();

        {
            let mut active = self.active_jobs.lock().unwrap_or_else(|e| e.into_inner());
            active.insert(
                job_id.clone(),
                ActiveJob {
                    cancel_token: cancel_token.clone(),
                },
            );
        }

        let active_jobs_clone = self.active_jobs.clone();
        let converter_clone = self.converter.clone();
        let job_id_clone = job_id.clone();
        let tx_clone = tx.clone();

        tokio::spawn(async move {
            let start_time = std::time::Instant::now();
            let _ = tx_clone.send(JobEvent::Started {
                job_id: job_id_clone.clone(),
            });

            let blocking_job_id = job_id_clone.clone();
            let blocking_tx = tx_clone.clone();
            let blocking_converter = converter_clone.clone();
            let blocking_provider = provider.clone();
            let blocking_ctx = ctx.clone();
            let blocking_cancel = cancel_token.clone();

            let result = tokio::task::spawn_blocking(move || {
                blocking_converter.convert_local(
                    &blocking_job_id,
                    &*blocking_provider,
                    &blocking_ctx,
                    &blocking_cancel,
                    Some(blocking_tx),
                )
            })
            .await;

            match result {
                Ok(Ok((mut markdown, mut document))) => {
                    match converter_clone
                        .refine_with_vlm(
                            &job_id_clone,
                            &*provider,
                            &ctx,
                            &cancel_token,
                            Some(tx_clone.clone()),
                            &mut document,
                            start_time,
                        )
                        .await
                    {
                        Ok(true) => {
                            if let Ok(re_rendered) = converter_clone.render_output(&document, &ctx) {
                                markdown = re_rendered;
                            }
                            let _ = tx_clone.send(JobEvent::Finished {
                                job_id: job_id_clone.clone(),
                                markdown,
                                document,
                            });
                        }
                        Ok(false) => {
                            let _ = tx_clone.send(JobEvent::Finished {
                                job_id: job_id_clone.clone(),
                                markdown,
                                document,
                            });
                        }
                        Err(e) => {
                            let _ = tx_clone.send(JobEvent::Failed {
                                job_id: job_id_clone.clone(),
                                error: e.to_string(),
                            });
                        }
                    }
                }
                Ok(Err(e)) => {
                    let _ = tx_clone.send(JobEvent::Failed {
                        job_id: job_id_clone.clone(),
                        error: e.to_string(),
                    });
                }
                Err(join_err) => {
                    let _ = tx_clone.send(JobEvent::Failed {
                        job_id: job_id_clone.clone(),
                        error: format!("Conversion worker terminated unexpectedly: {}", join_err),
                    });
                }
            }

            let mut active = active_jobs_clone.lock().unwrap_or_else(|e| e.into_inner());
            active.remove(&job_id_clone);
        });

        rx
    }

    pub fn cancel_job(&self, job_id: &str) -> bool {
        let mut active = self.active_jobs.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(job) = active.remove(job_id) {
            job.cancel_token.cancel();
            true
        } else {
            false
        }
    }
}

impl Default for JobManager {
    fn default() -> Self {
        Self::new()
    }
}
