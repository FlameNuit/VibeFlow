//! Pages of PDF documents drawn as pictures, for the models that read images
//! (`RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` §3, §5): the scanned pages, and every page when
//! « Use page images » is chosen. They are drawn at 150 dpi by `hayro`, written in Rust.

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, GrayImage, RgbImage};

/// Asks the PDF loader for the pictures of the pages without text; its value is the largest
/// number of pictures. The documents then hold them, in base64 JPEG.
pub const IMAGES: &str = "__images";
/// With [`IMAGES`]: every page is drawn, also those which have text.
pub const ALL_PAGES: &str = "__allPages";
const DPI: f32 = 150.0;
/// Longest side of a picture: an A4 page at 150 dpi. Larger pages are drawn smaller.
const MAX_SIDE: f32 = 1754.0;
const QUALITY: u8 = 85;
/// A pixel this light is paper.
const PAPER: u8 = 245;

pub struct Pages {
    pdf: Pdf,
}

impl Pages {
    pub fn open(data: Vec<u8>) -> Result<Self, String> {
        Pdf::new(data).map(|pdf| Self { pdf }).map_err(|e| match e {
            LoadPdfError::Decryption(_) => "it is protected by a password".to_string(),
            LoadPdfError::Invalid => "its pages cannot be drawn".to_string(),
        })
    }

    /// Number of pages.
    pub fn count(&self) -> usize {
        self.pdf.pages().len()
    }

    /// JPEG picture of a page, counted from 0; `None` for a blank page.
    pub fn draw(&self, index: usize) -> Option<Vec<u8>> {
        self.picture(index, false)
    }

    /// JPEG picture of a page, also when it is blank.
    pub fn show(&self, index: usize) -> Option<Vec<u8>> {
        self.picture(index, true)
    }

    fn picture(&self, index: usize, even_blank: bool) -> Option<Vec<u8>> {
        let page = self.pdf.pages().get(index)?;
        let (w, h) = page.render_dimensions();
        let scale = (DPI / 72.0).min(MAX_SIDE / w.max(h));
        let settings = PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        };
        let cache = RenderCache::new();
        let pixmap = hayro::render(
            page,
            &cache,
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &settings,
        );
        let (pw, ph) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
        // The background is opaque: the colours are not premultiplied.
        let pixels = pixmap.data_as_u8_slice();
        let (mut blank, mut grey) = (true, true);
        let mut rgb = Vec::with_capacity(pixels.len() / 4 * 3);
        for p in pixels.chunks_exact(4) {
            let (r, g, b) = (p[0], p[1], p[2]);
            blank &= r.min(g).min(b) >= PAPER;
            grey &= r == g && g == b;
            rgb.extend_from_slice(&p[..3]);
        }
        if blank && !even_blank {
            return None;
        }
        let img = if grey {
            let luma = rgb.iter().step_by(3).copied().collect();
            DynamicImage::ImageLuma8(GrayImage::from_raw(pw, ph, luma)?)
        } else {
            DynamicImage::ImageRgb8(RgbImage::from_raw(pw, ph, rgb)?)
        };
        let mut out = vec![];
        img.write_with_encoder(JpegEncoder::new_with_quality(&mut out, QUALITY))
            .ok()?;
        Some(out)
    }
}
