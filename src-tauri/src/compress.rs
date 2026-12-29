//! Makes a PNG smaller. Screenshots are cut to 256 colours when that can't be
//! seen; anything that would change visibly is only repacked losslessly.
//! Library comparison: `docs/compression-spike.md`.

/// Larger pictures are left alone.
const MAX_PIXELS: usize = 50_000_000;
const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
/// How a picture looks and prints. Copied over to the new file byte for byte.
const KEPT: [&[u8; 4]; 7] = [
    b"iCCP", b"sRGB", b"gAMA", b"cHRM", b"cICP", b"pHYs", b"eXIf",
];
/// NeuQuant looks at one pixel in this many.
const SAMPLE: i32 = 30;
/// The worst 1% of 8×8 blocks must stay at least this alike (SSIM of luma).
const MIN_SIMILARITY: f64 = 0.97;
/// No block's average may move further than this in any channel, so a small
/// patch of a rare colour isn't lost in the average of the whole picture.
const MAX_BLOCK_DRIFT: f64 = 10.0;

/// A smaller PNG of the same size and look, or `None` when there isn't one
/// that saves at least a tenth.
pub fn png(input: &[u8]) -> Option<Vec<u8>> {
    if !input.starts_with(SIGNATURE) || chunks(input).any(|c| &c[4..8] == b"acTL") {
        return None;
    }
    let best = match quantized(input) {
        Some(data) => data,
        None => pack(input)?,
    };
    (best.len() <= input.len() / 10 * 9).then_some(best)
}

fn pack(data: &[u8]) -> Option<Vec<u8>> {
    oxipng::optimize_from_memory(data, &oxipng::Options::from_preset(0)).ok()
}

/// Whole chunks (length, name, data, checksum) after the signature.
fn chunks(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = data.get(SIGNATURE.len()..).unwrap_or_default();
    std::iter::from_fn(move || {
        let length = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize;
        let chunk = rest.get(..length.checked_add(12)?)?;
        rest = &rest[chunk.len()..];
        Some(chunk)
    })
}

/// Width, height and RGBA pixels of an 8-bit RGB or RGBA picture.
fn decode(input: &[u8]) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(input))
        .read_info()
        .ok()?;
    let info = reader.info();
    let (width, height) = (info.width, info.height);
    let channels = match (info.color_type, info.bit_depth, info.trns.is_some()) {
        (png::ColorType::Rgb, png::BitDepth::Eight, false) => 3,
        (png::ColorType::Rgba, png::BitDepth::Eight, _) => 4,
        _ => return None,
    };
    if (width as usize).checked_mul(height as usize)? > MAX_PIXELS {
        return None;
    }
    let mut buffer = vec![0; reader.output_buffer_size()?];
    reader.next_frame(&mut buffer).ok()?;
    let pixels = buffer
        .chunks_exact(channels)
        .map(|p| [p[0], p[1], p[2], p.get(3).copied().unwrap_or(255)])
        .collect();
    Some((width, height, pixels))
}

fn quantized(input: &[u8]) -> Option<Vec<u8>> {
    let (width, height, pixels) = decode(input)?;
    let flat: Vec<u8> = pixels.iter().flatten().copied().collect();
    let network = color_quant::NeuQuant::new(SAMPLE, 256, &flat);
    let palette: Vec<[u8; 4]> = network
        .color_map_rgba()
        .chunks_exact(4)
        .map(|c| [c[0], c[1], c[2], c[3]])
        .collect();
    let mut seen = std::collections::HashMap::new();
    let indices: Vec<u8> = pixels
        .iter()
        .map(|p| *seen.entry(*p).or_insert_with(|| network.index_of(p) as u8))
        .collect();
    // Few colours to begin with: repacking keeps every one of them exactly.
    if seen.len() <= 256 {
        return None;
    }
    let after: Vec<[u8; 4]> = indices.iter().map(|&i| palette[i as usize]).collect();
    if !looks_the_same(width as usize, &pixels, &after) {
        return None;
    }

    let mut data = Vec::new();
    let mut encoder = png::Encoder::new(&mut data, width, height);
    encoder.set_color(png::ColorType::Indexed);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_palette(
        palette
            .iter()
            .flat_map(|c| [c[0], c[1], c[2]])
            .collect::<Vec<_>>(),
    );
    if palette.iter().any(|c| c[3] != 255) {
        encoder.set_trns(palette.iter().map(|c| c[3]).collect::<Vec<_>>());
    }
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(&indices).ok()?;
    writer.finish().ok()?;
    let packed = pack(&data)?;

    // The header chunk comes first, and these must precede the palette.
    let mut output = SIGNATURE.to_vec();
    for (index, chunk) in chunks(&packed).enumerate() {
        if !KEPT.iter().any(|name| chunk[4..8] == name[..]) {
            output.extend_from_slice(chunk);
        }
        if index == 0 {
            chunks(input)
                .filter(|c| KEPT.iter().any(|name| c[4..8] == name[..]))
                .for_each(|c| output.extend_from_slice(c));
        }
    }
    Some(output)
}

/// Compares block by block, as seen over both white and black so that changes
/// in transparency count.
fn looks_the_same(width: usize, before: &[[u8; 4]], after: &[[u8; 4]]) -> bool {
    let transparent = before.iter().any(|p| p[3] != 255);
    let backgrounds: &[f64] = if transparent { &[255.0, 0.0] } else { &[255.0] };
    let height = before.len() / width;
    backgrounds.iter().all(|&background| {
        let over = |p: [u8; 4]| {
            let alpha = p[3] as f64 / 255.0;
            [0, 1, 2].map(|c| p[c] as f64 * alpha + background * (1.0 - alpha))
        };
        let luma = |c: [f64; 3]| 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
        let mut scores = Vec::new();
        for top in (0..height).step_by(8) {
            for left in (0..width).step_by(8) {
                let (mut count, mut p, mut q, mut pp, mut qq, mut pq) =
                    (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
                let mut drift = [0.0; 3];
                for y in top..(top + 8).min(height) {
                    for x in left..(left + 8).min(width) {
                        let (a, b) = (over(before[y * width + x]), over(after[y * width + x]));
                        for c in 0..3 {
                            drift[c] += a[c] - b[c];
                        }
                        let (a, b) = (luma(a), luma(b));
                        count += 1.0;
                        p += a;
                        q += b;
                        pp += a * a;
                        qq += b * b;
                        pq += a * b;
                    }
                }
                if drift
                    .iter()
                    .any(|d: &f64| d.abs() / count > MAX_BLOCK_DRIFT)
                {
                    return false;
                }
                let (mp, mq) = (p / count, q / count);
                let (vp, vq, cov) = (
                    pp / count - mp * mp,
                    qq / count - mq * mq,
                    pq / count - mp * mq,
                );
                let (c1, c2) = (6.5025, 58.5225);
                scores.push(
                    (2.0 * mp * mq + c1) * (2.0 * cov + c2)
                        / ((mp * mp + mq * mq + c1) * (vp + vq + c2)),
                );
            }
        }
        scores.sort_by(f64::total_cmp);
        scores[scores.len() / 100] >= MIN_SIMILARITY
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let mut data = Vec::new();
        let mut encoder = png::Encoder::new(&mut data, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        encoder.set_pixel_dims(Some(png::PixelDimensions {
            xppu: 5669,
            yppu: 5669,
            unit: png::Unit::Meter,
        }));
        let pixels: Vec<u8> = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .flat_map(|(x, y)| pixel(x, y))
            .collect();
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
        data
    }

    /// A soft two-way gradient: more than 256 colours, as a screenshot has.
    fn gradient(x: u32, y: u32) -> [u8; 4] {
        [200 + (x / 16) as u8, 200 + (y / 16) as u8, 235, 255]
    }

    fn pixels_of(data: &[u8]) -> Vec<[u8; 4]> {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
        decoder.set_transformations(png::Transformations::ALPHA | png::Transformations::EXPAND);
        let mut reader = decoder.read_info().unwrap();
        let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut buffer).unwrap();
        buffer
            .chunks_exact(4)
            .map(|p| [p[0], p[1], p[2], p[3]])
            .collect()
    }

    #[test]
    fn a_screenshot_gets_smaller_and_keeps_its_size_and_density() {
        let input = encode(400, 300, gradient);
        let output = png(&input).unwrap();
        assert!(
            output.len() < input.len(),
            "{} of {}",
            output.len(),
            input.len()
        );
        assert_eq!(output[25], 3, "indexed color");
        let reader = png::Decoder::new(std::io::Cursor::new(&output))
            .read_info()
            .unwrap();
        let info = reader.info();
        assert_eq!((info.width, info.height), (400, 300));
        assert_eq!(info.pixel_dims.unwrap().xppu, 5669);
    }

    #[test]
    fn transparency_survives() {
        let input = encode(400, 300, |x, y| {
            let [r, g, b, _] = gradient(x, y);
            [r, g, b, if x < 100 { 0 } else { 255 }]
        });
        let after = pixels_of(&png(&input).unwrap());
        assert_eq!(after[50][3], 0);
        assert_eq!(after[300][3], 255);
    }

    #[test]
    fn a_small_patch_of_a_rare_colour_is_not_washed_out() {
        let red = |x: u32, y: u32| (200..208).contains(&x) && (144..152).contains(&y);
        let input = encode(400, 300, |x, y| {
            if red(x, y) {
                [230, 20, 20, 255]
            } else {
                gradient(x, y)
            }
        });
        let output = png(&input).unwrap_or(input);
        let after = pixels_of(&output)[148 * 400 + 204];
        assert!(
            after[0] > 200 && after[1] < 60 && after[2] < 60,
            "{after:?}"
        );
    }

    #[test]
    fn noise_that_would_change_visibly_is_left_lossless() {
        let input = encode(200, 200, |x, y| {
            let n = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503))
                .wrapping_mul(2_246_822_519);
            [(n >> 24) as u8, (n >> 16) as u8, (n >> 8) as u8, 255]
        });
        if let Some(output) = png(&input) {
            assert_eq!(pixels_of(&output), pixels_of(&input));
        }
    }

    #[test]
    fn anything_but_a_png_is_left_alone() {
        assert!(png(b"MM\0*not a png").is_none());
        assert!(png(SIGNATURE).is_none());
    }
}
