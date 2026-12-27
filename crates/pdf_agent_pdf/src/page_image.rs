use crate::error::{Error, Result};
use image::{DynamicImage, ImageOutputFormat, RgbaImage};
use pdf_agent_core::providers::traits::{DocumentProvider, PageImage};
use pdf_agent_core::schema::block_type::BlockType;
use pdf_agent_core::schema::document::Document;
use std::io::Cursor;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderDpi {
    Layout = 96,
    Preview = 150,
    Ocr = 192,
}

impl RenderDpi {
    pub fn value(&self) -> u32 {
        *self as u32
    }
}

/// Encodes a raw RGBA `PageImage` into PNG bytes for multimodal LLM inspection or asset export.
pub fn encode_page_image_png(page_image: &PageImage) -> Result<Vec<u8>> {
    let rgba = RgbaImage::from_raw(
        page_image.width,
        page_image.height,
        page_image.bytes.clone(),
    )
    .ok_or_else(|| Error::Processing("Invalid RGBA buffer size for PNG encoding".to_string()))?;

    let mut png_bytes = Vec::new();
    DynamicImage::ImageRgba8(rgba)
        .write_to(&mut Cursor::new(&mut png_bytes), ImageOutputFormat::Png)
        .map_err(|e| Error::Processing(format!("PNG encoding error: {}", e)))?;

    Ok(png_bytes)
}

/// Crops and exports all `BlockType::Image` regions referenced in `document` as PNG files
/// under `output_parent_dir` (e.g. `<output_parent_dir>/assets/p1_img1.png`).
/// Returns the number of image files successfully written.
pub fn export_document_images(
    provider: &dyn DocumentProvider,
    document: &Document,
    output_parent_dir: &Path,
    dpi: u32,
) -> Result<usize> {
    let mut exported = 0usize;

    for page in &document.pages {
        for block in &page.blocks {
            if block.block_type != BlockType::Image {
                continue;
            }
            if block.bbox.width() <= 1.0 || block.bbox.height() <= 1.0 {
                continue;
            }

            let rel = block.text.trim();
            if rel.is_empty() || rel.contains("..") || rel.starts_with('/') || rel.starts_with('\\')
            {
                continue;
            }

            let Ok((crop_img, _)) = provider.render_region(page.index, block.bbox, dpi.max(96), 4.0)
            else {
                continue;
            };
            let Ok(png_bytes) = encode_page_image_png(&crop_img) else {
                continue;
            };

            let target_path = output_parent_dir.join(rel);
            if let Some(parent) = target_path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| Error::Processing(e.to_string()))?;
            }
            std::fs::write(&target_path, png_bytes).map_err(|e| Error::Processing(e.to_string()))?;
            exported += 1;
        }
    }

    Ok(exported)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdf_agent_core::schema::{bbox::BBox, block::Block, line::Line, page::Page};

    struct StubImageDocProvider;

    impl DocumentProvider for StubImageDocProvider {
        fn page_count(&self) -> pdf_agent_core::Result<usize> {
            Ok(1)
        }
        fn page_size(&self, _page_index: usize) -> pdf_agent_core::Result<(f64, f64)> {
            Ok((600.0, 800.0))
        }
        fn render_page(&self, _page_index: usize, _dpi: u32) -> pdf_agent_core::Result<PageImage> {
            Ok(PageImage {
                width: 120,
                height: 160,
                bytes: vec![200u8; 120 * 160 * 4],
            })
        }
        fn extract_native_text(&self, _page_index: usize) -> pdf_agent_core::Result<Vec<Line>> {
            Ok(vec![])
        }
    }

    #[test]
    fn test_encode_page_image_png() {
        let img = PageImage {
            width: 8,
            height: 6,
            bytes: vec![255u8; 8 * 6 * 4],
        };
        let png = encode_page_image_png(&img).expect("png encoded");
        // PNG magic header: 89 50 4E 47 0D 0A 1A 0A
        assert!(png.starts_with(&[0x89, 0x50, 0x4E, 0x47]));
    }

    #[test]
    fn test_export_document_images_writes_png_and_rejects_traversal() {
        let tmp = std::env::temp_dir().join(format!(
            "pdf_agent_img_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("mkdir");

        let valid_img = Block::new(
            "p0_b0".to_string(),
            BBox::new(50.0, 50.0, 300.0, 250.0),
            BlockType::Image,
            "assets/p1_img1.png".to_string(),
            vec![],
        );
        let traversal_img = Block::new(
            "p0_b1".to_string(),
            BBox::new(50.0, 300.0, 300.0, 450.0),
            BlockType::Image,
            "../escape.png".to_string(),
            vec![],
        );
        let doc = Document::new(
            "fig.pdf".to_string(),
            vec![Page::new(0, 600.0, 800.0, vec![valid_img, traversal_img])],
        );

        let count = export_document_images(&StubImageDocProvider, &doc, &tmp, 150)
            .expect("export ok");
        assert_eq!(count, 1);

        let exported_file = tmp.join("assets").join("p1_img1.png");
        assert!(exported_file.exists());
        let bytes = std::fs::read(&exported_file).expect("read png");
        assert!(bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
