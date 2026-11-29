//! QR codes for the Emergency Kit (the recovery key only) and for the setup
//! code, drawn with cairo so the screen and the printed kit share one path.

use gtk::cairo;
use qrcode::{EcLevel, QrCode};

/// Dark modules of a QR code, row by row, without the quiet zone.
pub struct Matrix {
    pub width: usize,
    dark: Vec<bool>,
}

impl Matrix {
    pub fn new(text: &str) -> Option<Matrix> {
        let code = QrCode::with_error_correction_level(text.as_bytes(), EcLevel::M).ok()?;
        let width = code.width();
        let dark = code
            .to_colors()
            .into_iter()
            .map(|c| c == qrcode::Color::Dark)
            .collect();
        Some(Matrix { width, dark })
    }

    pub fn dark(&self, x: usize, y: usize) -> bool {
        self.dark[y * self.width + x]
    }

    /// Draws the code black on white in a `size`-point square at (`x`, `y`),
    /// with a 4-module quiet zone.
    pub fn draw(&self, cr: &cairo::Context, x: f64, y: f64, size: f64) {
        let total = (self.width + 8) as f64;
        // Whole units per module keep the edges sharp on screen and paper.
        let module = (size / total).floor().max(1.0);
        let inset = ((size - module * total) / 2.0).max(0.0);
        let (x, y) = (x + inset, y + inset);
        cr.save().ok();
        cr.set_antialias(cairo::Antialias::None);
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.rectangle(x, y, module * total, module * total);
        let _ = cr.fill();
        cr.set_source_rgb(0.0, 0.0, 0.0);
        for row in 0..self.width {
            for col in 0..self.width {
                if self.dark(col, row) {
                    cr.rectangle(
                        x + (col + 4) as f64 * module,
                        y + (row + 4) as f64 * module,
                        module,
                        module,
                    );
                }
            }
        }
        let _ = cr.fill();
        cr.restore().ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders through the same cairo path as the app and reads it back.
    fn render_and_decode(text: &str) -> String {
        let matrix = Matrix::new(text).unwrap();
        let size = 400;
        let mut surface = cairo::ImageSurface::create(cairo::Format::Rgb24, size, size).unwrap();
        {
            let cr = cairo::Context::new(&surface).unwrap();
            matrix.draw(&cr, 0.0, 0.0, size as f64);
        }
        surface.flush();
        let stride = surface.stride() as usize;
        let data = surface.data().unwrap();
        let mut image =
            rqrr::PreparedImage::prepare_from_greyscale(size as usize, size as usize, |x, y| {
                // Rgb24 is stored as native-endian 32-bit pixels; any channel will do.
                data[y * stride + x * 4]
            });
        let grids = image.detect_grids();
        assert_eq!(grids.len(), 1);
        grids[0].decode().unwrap().1
    }

    #[test]
    fn recovery_qr_round_trips() {
        let payload = "keyshoal-recovery:0123456789ABCDEFGHJKMNPQRSTVWXYZ0123456789ABCDEFGHJKMNPQ";
        assert_eq!(render_and_decode(payload), payload);
    }

    #[test]
    fn long_setup_codes_fit() {
        // Setup codes are a few hundred characters.
        let payload = format!("keyshoal-v3:{}", "A1b2".repeat(90));
        assert_eq!(render_and_decode(&payload), payload);
    }
}
