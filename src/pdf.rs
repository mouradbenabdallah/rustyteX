// PDF page inspection and rasterization with hayro (pure Rust, CPU only).

use std::sync::Arc;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use hayro::hayro_syntax::Pdf;

#[derive(Clone, Copy)]
pub struct PageInfo {
    pub width: f32,
    pub height: f32,
}

pub struct RenderedPage {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}

pub fn inspect(bytes: Arc<Vec<u8>>) -> Result<Vec<PageInfo>, String> {
    let pdf = Pdf::new(bytes).map_err(|e| format!("Could not read PDF: {e}"))?;
    let pages: Vec<PageInfo> = pdf
        .pages()
        .iter()
        .map(|p| {
            let (w, h) = p.render_dimensions();
            PageInfo { width: w.max(1.0), height: h.max(1.0) }
        })
        .collect();
    if pages.is_empty() {
        return Err("The PDF has no pages.".into());
    }
    Ok(pages)
}

const MAX_HEIGHT_PX: f32 = 3000.0;

pub fn render_page(bytes: Arc<Vec<u8>>, page_index: usize, target_width: u32) -> Result<RenderedPage, String> {
    let pdf = Pdf::new(bytes).map_err(|e| format!("Could not read PDF: {e}"))?;
    let pages = pdf.pages();
    let page = pages.get(page_index).ok_or_else(|| "Page out of range.".to_string())?;
    let (w, h) = page.render_dimensions();
    let w = w.max(1.0);
    let h = h.max(1.0);
    let mut scale = target_width as f32 / w;
    if h * scale > MAX_HEIGHT_PX {
        scale = MAX_HEIGHT_PX / h;
    }
    // Pages can claim to be huge, so there is no lower limit.
    scale = scale.min(6.0);
    let cache = RenderCache::new();
    let settings = RenderSettings::default();
    let interp = InterpreterSettings::default();
    let pixmap_settings = PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: WHITE,
    };
    let pixmap = render(page, &cache, &interp, &settings, &pixmap_settings);
    let size = [pixmap.width() as usize, pixmap.height() as usize];
    if size[0] == 0 || size[1] == 0 {
        return Err("Rendered page is empty.".into());
    }
    Ok(RenderedPage { size, rgba: pixmap.data_as_u8_slice().to_vec() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn huge_pages_make_small_pictures() {
        for size in ["900000 900000", "900000 1", "1 900000", "0 0", "-5 1e30"] {
            let text = format!(
                "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
                 3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 {size}]>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF"
            );
            if let Ok(page) = render_page(Arc::new(text.into_bytes()), 0, 1400) {
                assert!(page.size[0] <= 1500 && page.size[1] <= 3001, "{size}: {:?}", page.size);
            }
        }
    }
}
