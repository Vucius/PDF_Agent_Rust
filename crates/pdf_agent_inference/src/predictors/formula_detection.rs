use super::formula::inference;
use crate::image_preprocess::decode_page_image;
use image::imageops::{resize, FilterType};
use ort::{session::Session, value::Tensor};
use pdf_agent_core::providers::traits::{FormulaRegion, PageImage};
use pdf_agent_core::schema::bbox::BBox;
use pdf_agent_core::Result;

// YOLOv8 export: letterboxed RGB in [0,1], strides up to 32, output
// [1, 6, anchors] = center x/y, width/height, embedded and isolated scores.
pub(super) fn detect(
    model: &mut Session,
    image: &PageImage,
    width: f64,
    height: f64,
) -> Result<Vec<FormulaRegion>> {
    let rgb = decode_page_image(&image.bytes, image.width, image.height).map_err(inference)?;
    let scale = 1280.0 / f64::from(rgb.width().max(rgb.height()));
    let w = (f64::from(rgb.width()) * scale).round().max(1.) as u32;
    let h = (f64::from(rgb.height()) * scale).round().max(1.) as u32;
    let resized = resize(&rgb, w, h, FilterType::Triangle);
    let (pw, ph) = (w.next_multiple_of(32), h.next_multiple_of(32));
    let (dx, dy) = ((pw - w) / 2, (ph - h) / 2);
    let mut input = ndarray::Array4::from_elem((1, 3, ph as usize, pw as usize), 114.0f32 / 255.);
    for (ch, mut plane) in input
        .index_axis_mut(ndarray::Axis(0), 0)
        .outer_iter_mut()
        .enumerate()
    {
        for (line, row) in plane.outer_iter_mut().skip(dy as usize).zip(resized.rows()) {
            for (v, p) in line.into_iter().skip(dx as usize).zip(row) {
                *v = f32::from(p[ch]) / 255.;
            }
        }
    }
    let input = Tensor::from_array(input).map_err(inference)?;
    let outputs = model.run(ort::inputs![input]).map_err(inference)?;
    let (shape, data) = outputs
        .get("output0")
        .ok_or_else(|| inference("missing MFD output"))?
        .try_extract_tensor::<f32>()
        .map_err(inference)?;
    if shape.len() != 3 || shape[0] != 1 || shape[1] != 6 {
        return Err(inference("invalid MFD shape"));
    }
    let n = data.len() / 6;
    let mut hits = Vec::new();
    for i in 0..n {
        let v = |j: usize| f64::from(data[j * n + i]);
        let score = v(4).max(v(5));
        if !(0.60..=1.).contains(&score) {
            continue;
        }
        let x = |a: f64| ((a - f64::from(dx)) * width / f64::from(w)).clamp(0., width);
        let y = |a: f64| ((a - f64::from(dy)) * height / f64::from(h)).clamp(0., height);
        let bbox = BBox::new(
            x(v(0) - v(2) / 2.),
            y(v(1) - v(3) / 2.),
            x(v(0) + v(2) / 2.),
            y(v(1) + v(3) / 2.),
        );
        if bbox.width() >= 6. && bbox.height() >= 4. {
            hits.push(FormulaRegion {
                bbox,
                inline: v(4) > v(5),
                confidence: score as f32,
            });
        }
    }
    hits.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    let mut kept: Vec<FormulaRegion> = vec![];
    for hit in hits {
        if kept
            .iter()
            .any(|other| hit.bbox.coverage_of_smaller(&other.bbox) > 0.55)
        {
            continue;
        }
        kept.push(hit);
        if kept.len() == 96 {
            break;
        }
    }
    Ok(kept)
}
