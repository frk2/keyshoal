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

    /// The setup QR the Linux app shows for the spec's test vault, rendered by
    /// `Matrix::draw`. The phone tests read it (mobile/tests/scan-setup.test.js
    /// and, on macOS, Apple's QR reader in mobile/tests/ios/read-qr.swift).
    /// Rewrite it with `KEYSHOAL_UPDATE_FIXTURES=1 cargo test -p keyshoal-gtk`.
    const FIXTURE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/linux-setup-qr"
    );
    /// The spec's test vector vault (docs/spec.md, "Test vectors"): public, disposable.
    const SPEC_PASSPHRASE: &str = "correct horse battery staple";
    const SIZE: i32 = 400;

    /// Renders through the same cairo path as the app.
    fn render(text: &str) -> cairo::ImageSurface {
        let matrix = Matrix::new(text).unwrap();
        let surface = cairo::ImageSurface::create(cairo::Format::Rgb24, SIZE, SIZE).unwrap();
        {
            let cr = cairo::Context::new(&surface).unwrap();
            matrix.draw(&cr, 0.0, 0.0, SIZE as f64);
        }
        surface.flush();
        surface
    }

    /// One byte per pixel: black or white, as `draw` paints them.
    fn grey(surface: &mut cairo::ImageSurface) -> Vec<u8> {
        let (width, height, stride) = (
            surface.width() as usize,
            surface.height() as usize,
            surface.stride() as usize,
        );
        let data = surface.data().unwrap();
        // Rgb24 is stored as native-endian 32-bit pixels; any channel will do.
        (0..height)
            .flat_map(|y| (0..width).map(move |x| (y, x)))
            .map(|(y, x)| data[y * stride + x * 4])
            .collect()
    }

    fn decode(surface: &mut cairo::ImageSurface) -> String {
        let size = surface.width() as usize;
        let pixels = grey(surface);
        let mut image =
            rqrr::PreparedImage::prepare_from_greyscale(size, size, |x, y| pixels[y * size + x]);
        let grids = image.detect_grids();
        assert_eq!(grids.len(), 1);
        grids[0].decode().unwrap().1
    }

    fn render_and_decode(text: &str) -> String {
        decode(&mut render(text))
    }

    fn data_dir(dir: &tempfile::TempDir) -> String {
        dir.path().join("vault").to_str().unwrap().to_owned()
    }

    /// Joins a fresh, empty device with what was read from the QR.
    fn join(scanned: &str, passphrase: &str) -> String {
        keyshoal_ffi::check_setup_code(scanned.to_owned()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let device = keyshoal_ffi::Keyshoal::new(data_dir(&dir)).unwrap();
        device
            .join(scanned.to_owned(), passphrase.to_owned())
            .unwrap();
        device.setup_code().unwrap()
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

    /// A new vault's setup code, shown as the Devices dialog draws it, reads
    /// back unchanged and joins another device to the same vault.
    #[test]
    fn a_shown_setup_qr_joins_another_device() {
        let pass = "Disposable test vault passphrase";
        let dir = tempfile::tempdir().unwrap();
        let linux = keyshoal_ffi::Keyshoal::new(data_dir(&dir)).unwrap();
        linux
            .create(pass.to_owned(), "Disposable".to_owned())
            .unwrap();
        let code = linux.setup_code().unwrap();
        let scanned = render_and_decode(&code);
        assert_eq!(scanned, code);
        // The joined device holds the same vault ID and wrap.
        assert_eq!(join(&scanned, pass), code);
    }

    /// The fixture is what this code draws today, and it joins the spec vault.
    #[test]
    fn the_phone_fixture_is_the_linux_setup_qr() {
        let text_path = format!("{FIXTURE}.txt");
        let png_path = format!("{FIXTURE}.png");
        let code = std::fs::read_to_string(&text_path)
            .unwrap()
            .trim()
            .to_owned();
        let mut rendered = render(&code);
        if std::env::var_os("KEYSHOAL_UPDATE_FIXTURES").is_some() {
            rendered
                .write_to_png(&mut std::fs::File::create(&png_path).unwrap())
                .unwrap();
        }
        let mut saved =
            cairo::ImageSurface::create_from_png(&mut std::fs::File::open(&png_path).unwrap())
                .unwrap();
        assert_eq!((saved.width(), saved.height()), (SIZE, SIZE));
        assert!(
            grey(&mut saved) == grey(&mut rendered),
            "{png_path} is out of date"
        );
        assert_eq!(decode(&mut saved), code);
        assert_eq!(join(&code, SPEC_PASSPHRASE), code);
    }
}
