//! EXIF orientation: read the tag and apply it to decoded pixels.
//!
//! The output formats are WebP and AVIF, so rotating the decoded pixels is
//! lossless; there is no need for jpegtran-style DCT-domain transforms.

/// Reads the EXIF `Orientation` tag (0x0112) from a TIFF-structured EXIF
/// payload (starting at the `II`/`MM` byte order mark, as zune-jpeg returns
/// it; a leading `Exif\0\0` is tolerated). Returns 1..=8, or 1 when absent or
/// malformed.
pub fn exif_orientation(exif: &[u8]) -> u16 {
    let tiff = exif.strip_prefix(b"Exif\0\0").unwrap_or(exif);
    read_orientation(tiff).filter(|o| (1..=8).contains(o)).unwrap_or(1)
}

fn read_orientation(t: &[u8]) -> Option<u16> {
    let le = match t.get(0..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |off: usize| -> Option<u16> {
        let b = t.get(off..off + 2)?;
        Some(if le {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        })
    };
    let u32_at = |off: usize| -> Option<u32> {
        let b = t.get(off..off + 4)?;
        let a = [b[0], b[1], b[2], b[3]];
        Some(if le {
            u32::from_le_bytes(a)
        } else {
            u32::from_be_bytes(a)
        })
    };
    if u16_at(2)? != 42 {
        return None;
    }
    let ifd = u32_at(4)? as usize;
    let count = u16_at(ifd)? as usize;
    for i in 0..count.min(512) {
        let entry = ifd.checked_add(2 + i * 12)?;
        if u16_at(entry)? == 0x0112 {
            // type SHORT (3), count 1: the value sits in the first 2 bytes.
            if u16_at(entry + 2)? != 3 {
                return None;
            }
            return u16_at(entry + 8);
        }
    }
    None
}

/// Applies an EXIF orientation to a packed pixel buffer and returns the new
/// buffer with its dimensions. `channels` is the number of bytes per pixel.
pub fn apply(
    pixels: Vec<u8>,
    width: usize,
    height: usize,
    channels: usize,
    orientation: u16,
) -> (Vec<u8>, usize, usize) {
    if orientation <= 1 || orientation > 8 {
        return (pixels, width, height);
    }
    // Orientations 5..=8 swap the axes.
    let (ow, oh) = if orientation >= 5 {
        (height, width)
    } else {
        (width, height)
    };
    let mut out = vec![0u8; pixels.len()];
    for y in 0..height {
        for x in 0..width {
            // Destination coordinates for source pixel (x, y), per the EXIF
            // definition of each orientation (how to display the stored image).
            let (dx, dy) = match orientation {
                2 => (width - 1 - x, y),              // mirror horizontal
                3 => (width - 1 - x, height - 1 - y), // rotate 180
                4 => (x, height - 1 - y),             // mirror vertical
                5 => (y, x),                          // transpose
                6 => (height - 1 - y, x),             // rotate 90 CW
                7 => (height - 1 - y, width - 1 - x), // transverse
                8 => (y, width - 1 - x),              // rotate 270 CW
                _ => unreachable!(),
            };
            let s = (y * width + x) * channels;
            let d = (dy * ow + dx) * channels;
            out[d..d + channels].copy_from_slice(&pixels[s..s + channels]);
        }
    }
    (out, ow, oh)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiff(le: bool, orientation: u16) -> Vec<u8> {
        let mut v = Vec::new();
        let w16 = |v: &mut Vec<u8>, x: u16| v.extend(if le { x.to_le_bytes() } else { x.to_be_bytes() });
        let w32 = |v: &mut Vec<u8>, x: u32| v.extend(if le { x.to_le_bytes() } else { x.to_be_bytes() });
        v.extend(if le { b"II" } else { b"MM" });
        w16(&mut v, 42);
        w32(&mut v, 8);
        w16(&mut v, 1);
        w16(&mut v, 0x0112);
        w16(&mut v, 3);
        w32(&mut v, 1);
        w16(&mut v, orientation);
        w16(&mut v, 0);
        w32(&mut v, 0);
        v
    }

    #[test]
    fn reads_both_byte_orders() {
        for o in 1..=8 {
            assert_eq!(exif_orientation(&tiff(true, o)), o);
            assert_eq!(exif_orientation(&tiff(false, o)), o);
        }
        let mut with_header = b"Exif\0\0".to_vec();
        with_header.extend(tiff(true, 6));
        assert_eq!(exif_orientation(&with_header), 6);
    }

    #[test]
    fn malformed_is_normal() {
        assert_eq!(exif_orientation(b""), 1);
        assert_eq!(exif_orientation(b"II*\0\xff\xff\xff\xff"), 1);
        assert_eq!(exif_orientation(&tiff(true, 9)), 1);
    }

    #[test]
    fn rotates_2x3() {
        // 2x3 image, one byte per pixel:
        //   1 2
        //   3 4
        //   5 6
        let px = vec![1, 2, 3, 4, 5, 6];
        assert_eq!(apply(px.clone(), 2, 3, 1, 6), (vec![5, 3, 1, 6, 4, 2], 3, 2));
        assert_eq!(apply(px.clone(), 2, 3, 1, 8), (vec![2, 4, 6, 1, 3, 5], 3, 2));
        assert_eq!(apply(px.clone(), 2, 3, 1, 3), (vec![6, 5, 4, 3, 2, 1], 2, 3));
        assert_eq!(apply(px.clone(), 2, 3, 1, 2), (vec![2, 1, 4, 3, 6, 5], 2, 3));
        assert_eq!(apply(px.clone(), 2, 3, 1, 4), (vec![5, 6, 3, 4, 1, 2], 2, 3));
        assert_eq!(apply(px.clone(), 2, 3, 1, 5), (vec![1, 3, 5, 2, 4, 6], 3, 2));
        assert_eq!(apply(px.clone(), 2, 3, 1, 7), (vec![6, 4, 2, 5, 3, 1], 3, 2));
        assert_eq!(apply(px, 2, 3, 1, 1), (vec![1, 2, 3, 4, 5, 6], 2, 3));
    }
}
