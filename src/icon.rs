//! The same transparent B2 mark is used by the egui and Direct2D headers.
use std::{io::Cursor, sync::LazyLock};

pub const SIDE: u32 = 64;
pub static LOGO: LazyLock<Vec<u8>> =
    LazyLock::new(|| decode(include_bytes!("../assets/brand/app/NekoWatch-64.png"), SIDE));

/// Keep the white eyes and coverage of the embedded mark. Only recolor the
/// in-app branding, leaving Windows and taskbar icons independent.
pub fn panel_mark(theme: u8) -> Vec<u8> {
    let mut rgba = LOGO.clone();
    let c = crate::display::Palette::theme(theme).accent.to_be_bytes();
    for px in rgba.as_chunks_mut::<4>().0 {
        let mix = (i32::from(px[1]) - 84).clamp(0, 171);
        for (ch, tone) in px[..3].iter_mut().zip(&c[1..]) {
            *ch = ((i32::from(*tone) * (171 - mix) + 255 * mix) / 171) as u8;
        }
    }
    rgba
}

pub const WINDOW_SIDE: u32 = 256;
pub fn window_rgba() -> Vec<u8> {
    decode(
        include_bytes!("../assets/brand/app/NekoWatch-256.png"),
        WINDOW_SIDE,
    )
}

// All inputs are embedded at build time. Validate their exact layout before
// passing the pixels to the native renderer.
fn decode(bytes: &[u8], side: u32) -> Vec<u8> {
    let mut reader = png::Decoder::new(Cursor::new(bytes))
        .read_info()
        .expect("NekoWatch PNG");
    let mut rgba = vec![0; (side * side * 4) as usize];
    let frame = reader.next_frame(&mut rgba).expect("NekoWatch RGBA");
    assert_eq!((frame.width, frame.height), (side, side));
    assert_eq!(frame.color_type, png::ColorType::Rgba);
    assert_eq!(frame.bit_depth, png::BitDepth::Eight);
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_marks_have_transparency_and_brand_color() {
        for pixels in [&LOGO[..], &window_rgba()[..]] {
            let pixels = pixels.as_chunks::<4>().0;
            assert!(pixels.iter().any(|p| p[3] == 0));
            assert!(pixels.contains(&[0x68, 0x54, 0xde, 255]));
        }
    }
}
