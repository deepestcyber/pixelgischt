//! Colours as Pixelflut draws them: 8-bit RGB, no alpha.

/// A colour as `0x00RRGGBB`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color(u32);

impl Color {
    pub const BLACK: Color = Color(0);

    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Color {
        Color(((r as u32) << 16) | ((g as u32) << 8) | b as u32)
    }

    /// A colour from `0x00RRGGBB`; the top byte is ignored.
    pub const fn from_u32(rgb: u32) -> Color {
        Color(rgb & 0x00FF_FFFF)
    }

    pub const fn to_rgb(self) -> (u8, u8, u8) {
        ((self.0 >> 16) as u8, (self.0 >> 8) as u8, self.0 as u8)
    }

    /// The colour as `0x00RRGGBB`.
    pub const fn to_u32(self) -> u32 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_rgb() {
        let c = Color::from_rgb(0x12, 0x34, 0x56);
        assert_eq!(c.to_u32(), 0x0012_3456);
        assert_eq!(c.to_rgb(), (0x12, 0x34, 0x56));
    }

    #[test]
    fn from_u32_ignores_the_top_byte() {
        assert_eq!(Color::from_u32(0xAB12_3456).to_u32(), 0x0012_3456);
    }
}
