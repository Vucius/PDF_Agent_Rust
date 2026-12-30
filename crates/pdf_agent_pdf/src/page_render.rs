use crate::error::{Error, Result};
use crate::pdfium_backend::pdfium_render_page;
use pdf_agent_core::providers::traits::PageImage;
use pdfium_render::prelude::*;
use std::path::Path;

pub fn render_pdf_page<P: AsRef<Path>>(
    file_path: P,
    page_index: usize,
    dpi: u32,
) -> Result<PageImage> {
    render_pdf_page_with_password(file_path, page_index, dpi, None)
}

pub fn render_pdf_page_with_password<P: AsRef<Path>>(
    file_path: P,
    page_index: usize,
    dpi: u32,
    password: Option<&str>,
) -> Result<PageImage> {
    pdfium_render_page(file_path.as_ref(), page_index, dpi, password)
}

/// Renders an already-opened PDFium page without re-opening the PDF file.
pub(crate) fn render_pdfium_page(page: &PdfPage<'_>, dpi: u32) -> Result<PageImage> {
    // Compute target width based on DPI (PDF coordinates are in 1/72 inch points)
    let width_pts = page.width().value;
    let target_width = ((width_pts as f64 * dpi as f64) / 72.0) as u16;

    let render_config = PdfRenderConfig::new()
        .set_target_width(target_width as i32)
        .render_form_data(true)
        .render_annotations(true);

    let bitmap = page
        .render_with_config(&render_config)
        .map_err(|e| Error::Processing(format!("PDFium render error: {:?}", e)))?;

    let dynamic_image = bitmap.as_image();

    let rgba_image = dynamic_image.into_rgba8();
    let width = rgba_image.width();
    let height = rgba_image.height();
    let bytes = rgba_image.into_raw();

    Ok(PageImage {
        width,
        height,
        bytes,
    })
}
