use crate::error::{Error, Result};
use pdf_agent_core::providers::traits::{PageContentSummary, PageImage};
use pdf_agent_core::schema::line::Line;
use pdfium_render::prelude::*;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, OnceLock};
use std::time::SystemTime;

const MAX_CACHED_OPEN_DOCS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
struct DocCacheKey {
    path: PathBuf,
    password: Option<String>,
    file_len: u64,
    modified: Option<SystemTime>,
}

impl DocCacheKey {
    fn from_path(path: &Path, password: Option<&str>) -> Self {
        let meta = std::fs::metadata(path).ok();
        let file_len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let modified = meta.and_then(|m| m.modified().ok());
        Self {
            path: path.to_path_buf(),
            password: password.map(str::to_string).filter(|s| !s.is_empty()),
            file_len,
            modified,
        }
    }
}

enum WorkerRequest {
    Ping {
        reply: mpsc::SyncSender<bool>,
    },
    LoadPageSizes {
        key: DocCacheKey,
        reply: mpsc::SyncSender<Result<Vec<(f64, f64)>>>,
    },
    RenderPage {
        key: DocCacheKey,
        page_index: usize,
        dpi: u32,
        reply: mpsc::SyncSender<Result<PageImage>>,
    },
    ExtractNativeText {
        key: DocCacheKey,
        page_index: usize,
        reply: mpsc::SyncSender<Result<Vec<Line>>>,
    },
    PageContentSummary {
        key: DocCacheKey,
        page_index: usize,
        reply: mpsc::SyncSender<Result<PageContentSummary>>,
    },
}

static PDFIUM_WORKER: OnceLock<std::result::Result<mpsc::Sender<WorkerRequest>, String>> =
    OnceLock::new();

fn candidate_pdfium_paths() -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    if let Ok(env_path) = std::env::var("PDFIUM_DYNAMIC_LIB_PATH") {
        let trimmed = env_path.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_dir() {
                candidates.push(Pdfium::pdfium_platform_library_name_at_path(&p));
            } else {
                candidates.push(p);
            }
        }
    }

    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            candidates.push(Pdfium::pdfium_platform_library_name_at_path(exe_dir));
        }
    }

    candidates.push(Pdfium::pdfium_platform_library_name_at_path(Path::new("./")));

    if let Some(app_lib_dir) = platform_app_lib_dir() {
        candidates.push(Pdfium::pdfium_platform_library_name_at_path(&app_lib_dir));
    }

    #[cfg(target_os = "macos")]
    {
        candidates.push(Pdfium::pdfium_platform_library_name_at_path(Path::new(
            "/opt/homebrew/lib",
        )));
        candidates.push(Pdfium::pdfium_platform_library_name_at_path(Path::new(
            "/usr/local/lib",
        )));
    }

    candidates
}

fn platform_app_lib_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("pdf-agent-rust")
                .join("lib")
        })
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("APPDATA"))
            .map(|base| PathBuf::from(base).join("pdf-agent-rust").join("lib"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
            Some(PathBuf::from(xdg).join("pdf-agent-rust").join("lib"))
        } else {
            std::env::var_os("HOME").map(|home| {
                PathBuf::from(home)
                    .join(".local")
                    .join("share")
                    .join("pdf-agent-rust")
                    .join("lib")
            })
        }
    }
}

/// Executes `f` against an open PDFium document handle on the dedicated worker thread.
/// Unencrypted PDFs (`password == None`) are cached in the 4-slot LRU cache (`PdfDocument<'static>`)
/// so multi-page extraction & rendering open each PDF only once. Encrypted PDFs open with a
/// short-lived local handle so user passwords are never retained beyond the active request.
fn with_pdfium_doc<T, F>(
    pdfium: &'static Pdfium,
    cache: &mut VecDeque<(DocCacheKey, PdfDocument<'static>)>,
    key: &DocCacheKey,
    f: F,
) -> Result<T>
where
    F: FnOnce(&PdfDocument<'_>) -> Result<T>,
{
    if let Some(ref pw) = key.password {
        let doc = pdfium
            .load_pdf_from_file(&key.path, Some(pw.as_str()))
            .map_err(|e| {
                let msg = format!("{:?}", e);
                if msg.to_ascii_lowercase().contains("password") {
                    Error::Processing(
                        "PDF is password-protected or password is incorrect.".to_string(),
                    )
                } else {
                    Error::Processing(format!("PDFium load error: {}", msg))
                }
            })?;
        return f(&doc);
    }

    if let Some(pos) = cache.iter().position(|(k, _)| k == key) {
        if pos != 0 {
            if let Some(entry) = cache.remove(pos) {
                cache.push_front(entry);
            }
        }
        let doc = cache
            .front()
            .map(|(_, d)| d)
            .ok_or_else(|| Error::Processing("PDFium cache invariant violated".to_string()))?;
        return f(doc);
    }

    let doc = pdfium
        .load_pdf_from_file(&key.path, None)
        .map_err(|e| {
            let msg = format!("{:?}", e);
            if msg.to_ascii_lowercase().contains("password") {
                Error::Processing("PDF is password-protected or password is incorrect.".to_string())
            } else {
                Error::Processing(format!("PDFium load error: {}", msg))
            }
        })?;

    if cache.len() >= MAX_CACHED_OPEN_DOCS {
        cache.pop_back();
    }
    cache.push_front((key.clone(), doc));
    let cached_doc = cache
        .front()
        .map(|(_, d)| d)
        .ok_or_else(|| Error::Processing("PDFium cache invariant violated".to_string()))?;
    f(cached_doc)
}

/// Initializes a single dedicated OS thread owning the PDFium binding and a small
/// open-document LRU cache. This guarantees 100% single-threaded safety for `libpdfium`
/// while eliminating redundant file open, xref parse, and AES decryption per page.
fn pdfium_worker() -> std::result::Result<&'static mpsc::Sender<WorkerRequest>, String> {
    let init_res = PDFIUM_WORKER.get_or_init(|| {
        let (init_tx, init_rx) = mpsc::sync_channel::<std::result::Result<(), String>>(1);
        let (req_tx, req_rx) = mpsc::channel::<WorkerRequest>();

        std::thread::Builder::new()
            .name("pdfium-worker".to_string())
            .spawn(move || {
                let pdfium_owned = match get_pdfium() {
                    Ok(p) => p,
                    Err(e) => {
                        let _ = init_tx.send(Err(e));
                        return;
                    }
                };
                // Single process-lifetime PDFium instance owned exclusively by this worker thread.
                let pdfium: &'static Pdfium = Box::leak(Box::new(pdfium_owned));
                let _ = init_tx.send(Ok(()));

                let mut cache: VecDeque<(DocCacheKey, PdfDocument<'static>)> =
                    VecDeque::with_capacity(MAX_CACHED_OPEN_DOCS);

                while let Ok(req) = req_rx.recv() {
                    match req {
                        WorkerRequest::Ping { reply } => {
                            let _ = reply.send(true);
                        }
                        WorkerRequest::LoadPageSizes { key, reply } => {
                            let res = with_pdfium_doc(pdfium, &mut cache, &key, |doc| {
                                let pages = doc.pages();
                                let mut sizes = Vec::with_capacity(pages.len() as usize);
                                for idx in 0..pages.len() {
                                    if let Ok(p) = pages.get(idx) {
                                        sizes.push((p.width().value as f64, p.height().value as f64));
                                    }
                                }
                                Ok(sizes)
                            });
                            let _ = reply.send(res);
                        }
                        WorkerRequest::RenderPage {
                            key,
                            page_index,
                            dpi,
                            reply,
                        } => {
                            let res = with_pdfium_doc(pdfium, &mut cache, &key, |doc| {
                                let pages = doc.pages();
                                if page_index >= pages.len() as usize {
                                    return Err(Error::PageOutOfBounds(page_index));
                                }
                                let page = pages.get(page_index as u16).map_err(|e| {
                                    Error::Processing(format!("Failed to get page: {:?}", e))
                                })?;
                                crate::page_render::render_pdfium_page(&page, dpi)
                            });
                            let _ = reply.send(res);
                        }
                        WorkerRequest::ExtractNativeText {
                            key,
                            page_index,
                            reply,
                        } => {
                            let res = with_pdfium_doc(pdfium, &mut cache, &key, |doc| {
                                let pages = doc.pages();
                                if page_index >= pages.len() as usize {
                                    return Err(Error::PageOutOfBounds(page_index));
                                }
                                let page = pages.get(page_index as u16).map_err(|e| {
                                    Error::Processing(format!("PDFium page error: {:?}", e))
                                })?;
                                crate::native_text::NativeTextExtractor::extract_lines_from_pdfium_page(&page)
                            });
                            let _ = reply.send(res);
                        }
                        WorkerRequest::PageContentSummary {
                            key,
                            page_index,
                            reply,
                        } => {
                            let res = with_pdfium_doc(pdfium, &mut cache, &key, |doc| {
                                let pages = doc.pages();
                                if page_index >= pages.len() as usize {
                                    return Err(Error::PageOutOfBounds(page_index));
                                }
                                let page = pages.get(page_index as u16).map_err(|e| {
                                    Error::Processing(format!("PDFium page error: {:?}", e))
                                })?;
                                let mut summary = PageContentSummary::default();
                                for obj in page.objects().iter() {
                                    match &obj {
                                        PdfPageObject::Image(img) => {
                                            summary.image_objects += 1;
                                            let is_large = img
                                                .bounds()
                                                .map(|r| {
                                                    r.width().value >= 36.0
                                                        && r.height().value >= 36.0
                                                })
                                                .unwrap_or(true);
                                            if is_large {
                                                summary.large_image_objects += 1;
                                            }
                                        }
                                        PdfPageObject::Path(_) => {
                                            summary.path_objects += 1;
                                        }
                                        PdfPageObject::XObjectForm(_) => {
                                            summary.form_objects += 1;
                                        }
                                        _ => {}
                                    }
                                }
                                Ok(summary)
                            });
                            let _ = reply.send(res);
                        }
                    }
                }
            })
            .map_err(|e| format!("Failed to spawn PDFium worker thread: {}", e))?;

        match init_rx.recv() {
            Ok(Ok(())) => Ok(req_tx),
            Ok(Err(e)) => Err(e),
            Err(e) => Err(format!("PDFium worker init channel closed: {}", e)),
        }
    });

    match init_res {
        Ok(tx) => Ok(tx),
        Err(msg) => Err(msg.clone()),
    }
}

pub fn pdfium_load_page_sizes(path: &Path, password: Option<&str>) -> Result<Vec<(f64, f64)>> {
    let tx = pdfium_worker().map_err(Error::Processing)?;
    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    tx.send(WorkerRequest::LoadPageSizes {
        key: DocCacheKey::from_path(path, password),
        reply: reply_tx,
    })
    .map_err(|e| Error::Processing(format!("PDFium worker send error: {}", e)))?;
    reply_rx
        .recv()
        .map_err(|e| Error::Processing(format!("PDFium worker recv error: {}", e)))?
}

pub fn pdfium_render_page(
    path: &Path,
    page_index: usize,
    dpi: u32,
    password: Option<&str>,
) -> Result<PageImage> {
    let tx = pdfium_worker().map_err(Error::Processing)?;
    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    tx.send(WorkerRequest::RenderPage {
        key: DocCacheKey::from_path(path, password),
        page_index,
        dpi,
        reply: reply_tx,
    })
    .map_err(|e| Error::Processing(format!("PDFium worker send error: {}", e)))?;
    reply_rx
        .recv()
        .map_err(|e| Error::Processing(format!("PDFium worker recv error: {}", e)))?
}

pub fn pdfium_extract_native_text(
    path: &Path,
    page_index: usize,
    password: Option<&str>,
) -> Result<Vec<Line>> {
    let tx = pdfium_worker().map_err(Error::Processing)?;
    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    tx.send(WorkerRequest::ExtractNativeText {
        key: DocCacheKey::from_path(path, password),
        page_index,
        reply: reply_tx,
    })
    .map_err(|e| Error::Processing(format!("PDFium worker send error: {}", e)))?;
    reply_rx
        .recv()
        .map_err(|e| Error::Processing(format!("PDFium worker recv error: {}", e)))?
}

pub fn pdfium_page_content_summary(
    path: &Path,
    page_index: usize,
    password: Option<&str>,
) -> Result<PageContentSummary> {
    let tx = pdfium_worker().map_err(Error::Processing)?;
    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    tx.send(WorkerRequest::PageContentSummary {
        key: DocCacheKey::from_path(path, password),
        page_index,
        reply: reply_tx,
    })
    .map_err(|e| Error::Processing(format!("PDFium worker send error: {}", e)))?;
    reply_rx
        .recv()
        .map_err(|e| Error::Processing(format!("PDFium worker recv error: {}", e)))?
}

pub fn is_pdfium_available() -> bool {
    let Ok(tx) = pdfium_worker() else {
        return false;
    };
    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    if tx.send(WorkerRequest::Ping { reply: reply_tx }).is_err() {
        return false;
    }
    reply_rx.recv().unwrap_or(false)
}

pub fn get_pdfium() -> std::result::Result<Pdfium, String> {
    let mut errors = Vec::new();

    for path in candidate_pdfium_paths() {
        if path.exists() {
            match Pdfium::bind_to_library(&path) {
                Ok(bindings) => return Ok(Pdfium::new(bindings)),
                Err(e) => errors.push(format!("{}: {:?}", path.display(), e)),
            }
        }
    }

    match Pdfium::bind_to_system_library() {
        Ok(bindings) => Ok(Pdfium::new(bindings)),
        Err(system_err) => Err(format!(
            "Could not bind to PDFium. System error: {:?}. Tried candidates: {:?}",
            system_err, errors
        )),
    }
}
