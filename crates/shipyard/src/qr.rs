//! The QR code of the phones' page, for the terminal: two rows of modules
//! a character, dark on light whatever the terminal's colours, with the
//! quiet zone around.

use qrcodegen::{QrCode, QrCodeEcc};

/// Light modules around the code.
const QUIET: i32 = 4;

/// Dark on bright white, then back to the terminal's colours.
const COLOURS: &str = "\x1b[30;107m";
const RESET: &str = "\x1b[0m";

/// `text` as a QR code, as lines for the terminal; why not, when it does
/// not fit one.
pub fn render(text: &str) -> Result<String, String> {
    let code = QrCode::encode_text(text, QrCodeEcc::Medium)
        .map_err(|e| format!("no QR code for {text:?}: {e}"))?;
    let dark = |x: i32, y: i32| code.get_module(x, y);
    let size = code.size();
    let mut out = String::new();
    for y in (-QUIET..size + QUIET).step_by(2) {
        out.push_str(COLOURS);
        for x in -QUIET..size + QUIET {
            out.push(match (dark(x, y), dark(x, y + 1)) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            });
        }
        out.push_str(RESET);
        out.push('\n');
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The modules a rendering shows, quiet zone included.
    fn modules(rendered: &str) -> Vec<Vec<bool>> {
        let mut rows = Vec::new();
        for line in rendered.lines() {
            let line = line
                .strip_prefix(COLOURS)
                .and_then(|l| l.strip_suffix(RESET))
                .expect("coloured lines");
            let (top, bottom): (Vec<bool>, Vec<bool>) = line
                .chars()
                .map(|c| match c {
                    '█' => (true, true),
                    '▀' => (true, false),
                    '▄' => (false, true),
                    _ => (false, false),
                })
                .unzip();
            rows.push(top);
            rows.push(bottom);
        }
        rows
    }

    #[test]
    fn shows_every_module_of_the_code_in_its_quiet_zone() {
        let url = "https://pg.deepcyber.de/dev/0123456789abcdef";
        let code = QrCode::encode_text(url, QrCodeEcc::Medium).expect("it fits");
        let shown = modules(&render(url).expect("it fits"));
        let side = code.size() + 2 * QUIET;
        assert!(shown.len() as i32 >= side);
        for (y, row) in shown.iter().enumerate() {
            assert_eq!(row.len() as i32, side);
            for (x, &dark) in row.iter().enumerate() {
                let (x, y) = (x as i32 - QUIET, y as i32 - QUIET);
                assert_eq!(dark, code.get_module(x, y), "module {x},{y}");
            }
        }
        // The finder pattern's corner, top left, after the quiet zone.
        assert!(!shown[3][3] && shown[4][4]);
    }

    #[test]
    fn too_much_does_not_fit() {
        assert!(render(&"x".repeat(5000)).is_err());
    }
}
