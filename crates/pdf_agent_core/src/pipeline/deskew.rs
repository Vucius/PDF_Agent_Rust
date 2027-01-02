//! Use one page rotation for layout, OCR and math. Export remains in the
//! original PDF coordinate system, including review boxes and source crops.
use crate::providers::traits::{DocumentProvider, PageContentSummary, PageImage};
use crate::schema::{bbox::BBox, document::Document, line::Line};
use crate::Result;
use std::{collections::HashMap, sync::Mutex};

pub(super) struct ScanView<'a> {
    source: &'a dyn DocumentProvider,
    transforms: Mutex<HashMap<usize, Option<Transform>>>,
}

impl<'a> ScanView<'a> {
    pub fn new(source: &'a dyn DocumentProvider) -> Self {
        Self {
            source,
            transforms: Mutex::new(HashMap::new()),
        }
    }

    pub fn restore(&self, doc: &mut Document) {
        let Ok(cache) = self.transforms.lock() else {
            return;
        };
        for page in &mut doc.pages {
            let Some(Some(t)) = cache.get(&page.index) else {
                continue;
            };
            let map = |b: BBox| t.bounds(b, page.width, page.height);
            for b in &mut page.blocks {
                if b.is_scan_source() {
                    continue;
                }
                b.bbox = map(b.bbox);
                for l in &mut b.lines {
                    l.bbox = map(l.bbox);
                    for s in &mut l.spans {
                        s.bbox = map(s.bbox);
                        for c in &mut s.chars {
                            c.bbox = map(c.bbox);
                        }
                    }
                }
            }
        }
    }
}

impl DocumentProvider for ScanView<'_> {
    fn page_count(&self) -> Result<usize> {
        self.source.page_count()
    }
    fn page_size(&self, i: usize) -> Result<(f64, f64)> {
        self.source.page_size(i)
    }
    fn page_content_summary(&self, i: usize) -> Option<PageContentSummary> {
        self.source.page_content_summary(i)
    }
    fn extract_native_text(&self, i: usize) -> Result<Vec<Line>> {
        let lines = self.source.extract_native_text(i)?;
        if !lines.is_empty() {
            if let Ok(mut cache) = self.transforms.lock() {
                cache.insert(i, None);
            }
        }
        Ok(lines)
    }
    fn render_region(&self, i: usize, b: BBox, dpi: u32, pad: f64) -> Result<(PageImage, BBox)> {
        // Regional OCR is only requested for pages with a native text layer.
        self.source.render_region(i, b, dpi, pad)
    }
    fn render_page(&self, i: usize, dpi: u32) -> Result<PageImage> {
        let img = self.source.render_page(i, dpi)?;
        let Ok(mut cache) = self.transforms.lock() else {
            return Ok(img);
        };
        let transform = *cache.entry(i).or_insert_with(|| {
            if self.source.page_content_summary(i)?.large_image_objects == 0
                || !self.source.extract_native_text(i).ok()?.is_empty()
            {
                return None;
            }
            let angle = estimate(&img)?;
            Some(Transform::new(angle, img.width, img.height))
        });
        drop(cache);
        Ok(match transform {
            Some(t) => t.correct(img),
            None => img,
        })
    }
}

// Search for the angle that concentrates ink along common baselines. Sample
// only lower stroke edges and require support in several separated rows so
// one slanted fraction, diagram or handwritten symbol cannot drive rotation.
fn estimate(img: &PageImage) -> Option<f64> {
    let (w, h) = (img.width as usize, img.height as usize);
    if w.min(h) < 160 || w.max(h) > 32000 || img.bytes.len() != w * h * 4 {
        return None;
    }
    let step = w.max(h).div_ceil(1200);
    let mut points = Vec::new();
    for y in (h / 30..h - h / 30 - step).step_by(step) {
        for x in (w / 30..w - w / 30).step_by(step) {
            let p = (y * w + x) * 4 + 1;
            if img.bytes[p] < 150 && img.bytes[p + w * step * 4] > 185 {
                points.push(((x / step) as f64, (y / step) as f64));
                if points.len() > 40000 {
                    return None;
                }
            }
        }
    }
    if points.len() < 240 {
        return None;
    }
    let mut bins = vec![0u32; h / step + 512];
    let mut best = (0., 0u64, 0);
    let mut flat = 0;
    for tick in -40..=40 {
        let degrees = f64::from(tick) / 4.;
        let slope = degrees.to_radians().tan();
        bins.fill(0);
        for &(x, y) in &points {
            bins[(y + 256. - x * slope).round() as usize] += 1;
        }
        let mut score = 0;
        let mut peaks = 0;
        let mut last = 0;
        for (i, row) in bins.windows(3).enumerate() {
            let count = u64::from(row[0] + row[1] + row[2]);
            score += count * count;
            if count >= 35 && i > last + 18 {
                peaks += 1;
                last = i;
            }
        }
        if tick == 0 {
            flat = score;
        }
        if score > best.1 {
            best = (degrees, score, peaks);
        }
    }
    (best.0.abs() >= 0.75 && best.1 * 100 > flat * 125 && best.2 >= 3).then_some(best.0)
}

#[derive(Clone, Copy)]
struct Transform {
    c: f64,
    s: f64,
}

impl Transform {
    fn new(degrees: f64, w: u32, h: u32) -> Self {
        let (s, c) = degrees.to_radians().sin_cos();
        // Fit the entire rotated sheet in its original viewport.
        let zoom = c + s.abs() * f64::from(w.max(h)) / f64::from(w.min(h));
        Self {
            c: c * zoom,
            s: s * zoom,
        }
    }
    fn bounds(self, b: BBox, w: f64, h: f64) -> BBox {
        let (cx, cy) = (w / 2., h / 2.);
        let (x, y) = ((b.x0 + b.x1) / 2. - cx, (b.y0 + b.y1) / 2. - cy);
        let (px, py) = (cx + self.c * x - self.s * y, cy + self.s * x + self.c * y);
        let dx = (self.c * b.width() + self.s.abs() * b.height()) / 2.;
        let dy = (self.s.abs() * b.width() + self.c * b.height()) / 2.;
        BBox::new(
            (px - dx).clamp(0., w),
            (py - dy).clamp(0., h),
            (px + dx).clamp(0., w),
            (py + dy).clamp(0., h),
        )
    }
    fn correct(self, mut img: PageImage) -> PageImage {
        let (w, h) = (img.width as usize, img.height as usize);
        if w.min(h) < 2 || img.bytes.len() != w.saturating_mul(h).saturating_mul(4) {
            return img;
        }
        let src = std::mem::replace(&mut img.bytes, vec![255; w * h * 4]);
        let (cx, cy) = ((w - 1) as f64 / 2., (h - 1) as f64 / 2.);
        for (y, row) in img.bytes.chunks_exact_mut(w * 4).enumerate() {
            let v = y as f64 - cy;
            let mut sx = cx - self.c * cx - self.s * v;
            let mut sy = cy - self.s * cx + self.c * v;
            for pixel in row.chunks_exact_mut(4) {
                if sx >= 0. && sy >= 0. && sx < (w - 1) as f64 && sy < (h - 1) as f64 {
                    let i = (sy as usize * w + sx as usize) * 4;
                    let (a, b) = ((sx.fract() * 256.) as u32, (sy.fract() * 256.) as u32);
                    let mix = |p: usize| u32::from(src[p]) * (256 - a) + u32::from(src[p + 4]) * a;
                    for (ch, value) in pixel.iter_mut().take(3).enumerate() {
                        *value = ((mix(i + ch) * (256 - b) + mix(i + ch + w * 4) * b + 32768) >> 16)
                            as u8;
                    }
                }
                sx += self.c;
                sy += self.s;
            }
        }
        img
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sheet(angle: f64, lines: usize) -> PageImage {
        let mut bytes = vec![255; 600 * 800 * 4];
        for line in 0..lines {
            for x in 60..540 {
                let y = (130. + (line * 80) as f64 + (x as f64 - 300.) * angle.to_radians().tan())
                    .round() as usize;
                if x % 19 < 13 {
                    for i in 0..4 {
                        bytes[((y + i) * 600 + x) * 4..((y + i) * 600 + x) * 4 + 3].fill(0);
                    }
                }
            }
        }
        PageImage {
            width: 600,
            height: 800,
            bytes,
        }
    }
    #[test]
    fn detect_signed_skew_and_restore_source_coordinates() {
        for degrees in [-7., 4.5] {
            let page = sheet(degrees, 7);
            let angle = estimate(&page).unwrap_or_default();
            assert!((angle - degrees).abs() <= 0.25);
            let t = Transform::new(angle, 600, 800);
            let corrected = t.correct(page);
            assert!(estimate(&corrected).is_none());
            let center = t.bounds(BBox::new(280., 390., 320., 410.), 600., 800.);
            assert!((center.x0 + center.x1 - 600.).abs() < 1e-6);
            assert!((center.y0 + center.y1 - 800.).abs() < 1e-6);
            assert!(center.height() > 20.);
        }
    }
    #[test]
    fn skip_upright_sparse_and_non_rgba_inputs() {
        assert_eq!(estimate(&sheet(0., 7)), None);
        assert_eq!(estimate(&sheet(5., 1)), None);
        assert_eq!(estimate(&sheet(0., 0)), None);
        let mut short = sheet(-4., 5);
        short.bytes.truncate(100);
        assert_eq!(estimate(&short), None);
    }
}
