//! Byte-level compatibility with 0.2 RawFormats and ClipboardCodec.
//! All buffers are untrusted. No OS calls or metadata propagation.
use crate::store::Payload;
use image::{ImageEncoder, RgbaImage, codecs::png::PngEncoder};
use sha2::{Digest, Sha256};

const MAX_TEXT: usize = 64 * 1024;
pub const MAX_TEXT_BUFFER: usize = (MAX_TEXT + 1) * 2 + 16;
pub const MAX_PNG: usize = 10 * 1024 * 1024;
pub const MAX_DIB: usize = 68 * 1024 * 1024;

pub fn read_text(bytes: &[u8]) -> Option<Payload> {
    if bytes.len() > MAX_TEXT_BUFFER {
        return None;
    }
    let mut words = Vec::new();
    // GlobalSize includes allocation padding; stop at the first whole NUL.
    for &pair in bytes.as_chunks::<2>().0 {
        let word = u16::from_le_bytes(pair);
        if word == 0 {
            let data = String::from_utf16(&words).ok()?.into_bytes();
            return (1..=MAX_TEXT).contains(&data.len()).then_some(Payload {
                data,
                ..Default::default()
            });
        }
        words.push(word);
    }
    None
}

pub fn write_text(data: &[u8]) -> Option<Vec<u8>> {
    if data.is_empty() || data.len() > MAX_TEXT || data.contains(&0) {
        return None;
    }
    Some(
        std::str::from_utf8(data)
            .ok()?
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect(),
    )
}

fn valid_size(width: u32, height: u32) -> bool {
    (1..=16_000_000).contains(&(width as u64 * height as u64))
}

pub(super) fn read_png(bytes: &[u8]) -> Option<RgbaImage> {
    if !(33..=MAX_PNG).contains(&bytes.len())
        || !bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
    {
        return None;
    }
    let w = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    if !valid_size(w, h) {
        return None;
    }
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .ok()?
        .into_rgba8();
    (image.dimensions() == (w, h)).then_some(image)
}

fn encode(image: &RgbaImage, cap: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgba8,
        )
        .ok()?;
    (bytes.len() <= cap).then_some(bytes)
}

fn swap_rb(image: &mut RgbaImage) {
    for p in image.pixels_mut() {
        p.0.swap(0, 2)
    }
}

pub fn read_image(bytes: &[u8], png: bool) -> Option<Payload> {
    let mut image = if png {
        read_png(bytes)?
    } else {
        read_dib(bytes)?
    };
    let (width, height) = image.dimensions();
    let data = encode(&image, MAX_PNG)?;
    let edge = width.max(height);
    let thumbnail = if edge <= 224 {
        data.clone()
    } else {
        let side = |s: u32| ((s as f64 * 224. / edge as f64).round_ties_even() as u32).max(1);
        encode(
            &image::imageops::thumbnail(&image, side(width), side(height)),
            256 * 1024,
        )?
    };
    // The v0.2 HMAC input is SHA256(width LE || height LE || top-down BGRA).
    swap_rb(&mut image);
    let identity = Sha256::new()
        .chain_update(width.to_le_bytes())
        .chain_update(height.to_le_bytes())
        .chain_update(image.as_raw())
        .finalize()
        .into();
    Some(Payload {
        data,
        width,
        height,
        thumbnail,
        identity: Some(identity),
    })
}

// Only packed uncompressed Windows DIBs with known BGR masks. Unknown palettes,
// embedded profiles overlapping pixels and truncated rows never fall back to text.
fn read_dib(bytes: &[u8]) -> Option<RgbaImage> {
    if !(40..=MAX_DIB).contains(&bytes.len()) {
        return None;
    }
    let dword = |at| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let header = dword(0) as usize;
    let width = dword(4);
    let signed_height = dword(8) as i32;
    let height = signed_height.unsigned_abs();
    let bits = (dword(12) >> 16) as usize;
    let compression = dword(16);
    let mut colors = dword(32) as usize;
    if !matches!(header, 40 | 108 | 124)
        || header > bytes.len()
        || !valid_size(width, height)
        || dword(12) & 0xffff != 1
        || !matches!(bits, 1 | 4 | 8 | 16 | 24 | 32)
        || !matches!(compression, 0 | 3)
    {
        return None;
    }
    let mut palette = header;
    let mut alpha = false;
    let mut rgb565 = false;
    if compression == 3 {
        if header == 40 {
            palette += 12;
        }
        if palette > bytes.len() {
            return None;
        }
        match (bits, dword(40), dword(44), dword(48)) {
            (32, 0xff0000, 0xff00, 0xff) => {
                if header >= 108 {
                    alpha = match dword(52) {
                        0xff000000 => true,
                        0 => false,
                        _ => return None,
                    };
                }
            }
            (16, 0xf800, 0x7e0, 31) => rgb565 = true,
            (16, 0x7c00, 0x3e0, 31) => {}
            _ => return None,
        }
    }
    if bits <= 8 {
        if colors == 0 {
            colors = 1 << bits;
        }
        if colors > 1 << bits {
            return None;
        }
    }
    let offset = palette.checked_add(colors.checked_mul(4)?)?;
    let stride = (width as usize * bits).div_ceil(32) * 4;
    let end = offset.checked_add(stride * height as usize)?;
    if end > bytes.len() || (header == 124 && dword(116) != 0 && (dword(112) as usize) < end) {
        return None;
    }
    let mut image = RgbaImage::new(width, height);
    for (y, line) in image.rows_mut().enumerate() {
        let row = offset
            + (if signed_height < 0 {
                y
            } else {
                height as usize - 1 - y
            }) * stride;
        for (x, pixel) in line.enumerate() {
            let mut src = row + x * bits / 8;
            if bits <= 8 {
                let index = (bytes[src] as usize >> (8 - bits - x * bits % 8)) & ((1 << bits) - 1);
                if index >= colors {
                    return None;
                }
                src = palette + index * 4;
            }
            pixel.0 = if bits == 16 {
                let word = u16::from_le_bytes([bytes[src], bytes[src + 1]]);
                let (shift, green) = if rgb565 { (11, 63) } else { (10, 31) };
                [
                    (((word >> shift) & 31) * 255 / 31) as u8,
                    (((word >> 5) & green) * 255 / green) as u8,
                    ((word & 31) * 255 / 31) as u8,
                    255,
                ]
            } else {
                [
                    bytes[src + 2],
                    bytes[src + 1],
                    bytes[src],
                    if alpha { bytes[src + 3] } else { 255 },
                ]
            }
        }
    }
    Some(image)
}

pub fn prepare_dib(payload: &Payload) -> Option<Vec<u8>> {
    let image = read_png(&payload.data)?;
    (image.dimensions() == (payload.width, payload.height)).then(|| write_dib(image))
}

fn write_dib(mut image: RgbaImage) -> Vec<u8> {
    let (w, h) = image.dimensions();
    swap_rb(&mut image);
    let mut out = vec![0u8; 124];
    // CF_DIBV5: top-down, BGRA masks, sRGB, LCS_GM_IMAGES.
    for (at, value) in [
        (0, 124),
        (4, w),
        (8, h.wrapping_neg()),
        (12, (32 << 16) | 1),
        (16, 3),
        (20, w * h * 4),
        (40, 0xff0000),
        (44, 0xff00),
        (48, 0xff),
        (52, 0xff000000),
        (56, 0x73524742),
        (108, 4),
    ] {
        out[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(image.as_raw());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_utf16_is_strict_and_only_allocator_padding_is_ignored() {
        for original in ["  \t你好\r\n🌍 è \r", " ", &"x".repeat(MAX_TEXT)] {
            let mut bytes = write_text(original.as_bytes()).unwrap();
            bytes.extend([0, 0xd8, 8]);
            assert_eq!(read_text(&bytes).unwrap().data, original.as_bytes());
        }
        for bad in [&[0, 0][..], &[32, 0, 0], &[0, 0xd8, 0, 0]] {
            assert!(read_text(bad).is_none())
        }
        let oversized = "字".repeat(MAX_TEXT / 3 + 1);
        assert!(
            read_text(
                &oversized
                    .encode_utf16()
                    .chain([0])
                    .flat_map(u16::to_le_bytes)
                    .collect::<Vec<_>>()
            )
            .is_none()
        );
        for bad in [&[0x80][..], b"a\0b", oversized.as_bytes()] {
            assert!(write_text(bad).is_none())
        }
    }

    #[test]
    fn png_dib_share_legacy_bgra_identity_and_transparency() {
        let bgra = [10, 20, 30, 40, 0, 0, 0, 0, 55, 91, 17, 255, 93, 31, 12, 128];
        let mut image = RgbaImage::from_raw(2, 2, bgra.to_vec()).unwrap();
        swap_rb(&mut image);
        let mut dib = write_dib(image);
        let clip = read_image(&dib, false).unwrap();
        assert_eq!(prepare_dib(&clip).unwrap(), dib);
        let expected: [u8; 32] =
            Sha256::digest([&[2, 0, 0, 0, 2, 0, 0, 0][..], &bgra].concat()).into();
        assert_eq!(clip.identity, Some(expected));
        assert_eq!(
            read_image(&clip.data, true).unwrap().identity,
            clip.identity
        );
        for (at, bad) in [(8, i32::MIN), (32, i32::MAX), (48, 0), (52, 1), (116, 1)] {
            let original = dib.clone();
            dib[at..at + 4].copy_from_slice(&bad.to_le_bytes());
            assert!(read_dib(&dib).is_none());
            dib = original;
        }
        let big = write_dib(RgbaImage::new(1024, 3));
        assert_eq!(
            read_png(&read_image(&big, false).unwrap().thumbnail)
                .unwrap()
                .dimensions(),
            (224, 1)
        );
        assert!(!valid_size(4001, 4000));
    }

    #[test]
    fn bottom_up_padded_and_palette_formats() {
        let mut rgb = vec![0u8; 48];
        for (i, n) in [(0, 40), (4, 1), (8, 2), (12, 1), (14, 24), (40, 1), (46, 2)] {
            rgb[i] = n;
        }
        assert_eq!(
            read_dib(&rgb).unwrap().as_raw(),
            &[2, 0, 0, 255, 0, 0, 1, 255]
        );
        rgb[14] = 16;
        rgb[40] = 31;
        assert_eq!(read_dib(&rgb).unwrap().as_raw()[6], 255);
        rgb.resize(52, 0);
        rgb[8] = 1;
        rgb[14] = 1;
        rgb[48] = 0x80;
        assert_eq!(read_dib(&rgb).unwrap().as_raw()[0], 2);
        rgb[14] = 8;
        assert!(read_dib(&rgb).is_none());
    }

    #[test]
    fn randomized_dibv5_roundtrips_and_rejects_truncation() {
        let mut seed = 14u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed >> 8
        };
        for _ in 0..1000 {
            let image = RgbaImage::from_fn(next() % 19 + 1, next() % 19 + 1, |_, _| {
                image::Rgba(std::array::from_fn(|_| next() as u8))
            });
            let packed = write_dib(image.clone());
            assert_eq!(read_dib(&packed).unwrap(), image);
            assert!(read_dib(&packed[..next() as usize % packed.len()]).is_none());
        }
    }
}
