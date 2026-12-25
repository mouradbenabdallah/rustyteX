// Pictures on their way into a project. LaTeX reads PNG, JPEG and PDF, and shows a photo the way the
// camera held it. So pictures of other kinds are converted, and photos are turned the right way up.

use std::fs;
use std::io::Cursor;
use std::path::Path;

use crate::lang;
use crate::store::{guarded, patiently, reason, write};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageReader};

/// The endings of files that are pictures, also of those that LaTeX cannot use.
pub const ENDINGS: [&str; 13] = ["png", "jpg", "jpeg", "jfif", "pdf", "webp", "gif", "bmp", "svg", "heic", "heif", "avif", "tif"];

/// The answer to a file that cannot be read as a picture.
const DAMAGED: &str = later!("The file is damaged. Copy or export the picture again.");

/// What a file really is, whatever its name says.
pub fn kind(file: &[u8]) -> &'static str {
    let text = String::from_utf8_lossy(&file[..file.len().min(300)]).to_ascii_lowercase();
    match file {
        [0x89, b'P', b'N', b'G', ..] => "PNG",
        [0xff, 0xd8, ..] => "JPEG",
        [b'%', b'P', b'D', b'F', ..] => "PDF",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "WebP",
        [b'G', b'I', b'F', ..] => "GIF",
        [b'B', b'M', ..] => "BMP",
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => "TIFF",
        [_, _, _, _, b'f', b't', b'y', b'p', b'a', b'v', b'i', ..] => "AVIF",
        [_, _, _, _, b'f', b't', b'y', b'p', b'h' | b'm', ..] => "HEIC",
        [] => "empty",
        _ if text.contains("<svg") => "SVG",
        _ if text.contains("<html") || text.contains("<!doctype") => "web page",
        _ => "unknown",
    }
}

/// What to do with a file that LaTeX cannot use as a picture.
pub fn advice(kind: &str) -> String {
    match kind {
        "web page" => t!("It is not a picture but a web page. Download the picture itself again.").to_owned(),
        "empty" => t!("The file is empty. Copy the picture again.").to_owned(),
        "SVG" => t!("SVG pictures do not work in LaTeX. Save it as PDF, for example with Inkscape or your browser.").to_owned(),
        "HEIC" => t!(
            "It is a photo in the format of iPhones. Save it as JPEG, or choose Settings, Camera, Formats, Most Compatible on the phone."
        )
        .to_owned(),
        "AVIF" => t!("It is an AVIF picture. Save it as PNG, JPEG or PDF.").to_owned(),
        "WebP" | "GIF" | "BMP" | "TIFF" => t!("It is a {kind} picture. Save it as PNG, JPEG or PDF.", kind),
        _ => lang::text(DAMAGED).to_owned(),
    }
}

/// How a photo has to be turned. Cameras only write this into the file.
pub fn orientation(file: &[u8]) -> Orientation {
    let mut at = 2;
    while let Some([0xff, kind, high, low]) = file.get(at..at + 4) {
        let len = usize::from(u16::from_be_bytes([*high, *low]));
        match kind {
            // Filling before the next part.
            0xff => {
                at += 1;
                continue;
            }
            // The picture itself.
            0xda => break,
            0xe1 => {
                let part = file.get(at + 4..at + 2 + len);
                if let Some(turn) = part.and_then(|p| p.strip_prefix(b"Exif\0\0")).and_then(Orientation::from_exif_chunk) {
                    return turn;
                }
            }
            _ => {}
        }
        at += 2 + len;
    }
    Orientation::NoTransforms
}

/// Whether a JPEG file has its end. It does not if a download or a copy has stopped.
pub fn has_end(file: &[u8]) -> bool {
    let mut at = 2;
    loop {
        // Inside the picture, 0xff comes before a zero, or before a number from 0xd0 to 0xd7.
        let mark = |two: &[u8]| two[0] == 0xff && !matches!(two[1], 0 | 0xd0..=0xd7 | 0xff);
        let Some(next) = file.get(at..).and_then(|rest| rest.windows(2).position(mark)) else {
            return false;
        };
        at += next;
        match file.get(at + 1..at + 4) {
            Some([0x01 | 0xd8, ..]) => at += 2,
            Some([0xd9, ..]) => return true,
            Some([_, high, low]) => at += 2 + usize::from(u16::from_be_bytes([*high, *low])),
            _ => return file.ends_with(b"\xff\xd9"),
        }
    }
}

/// The picture the right way up, and what its colors mean.
fn decode(file: &[u8]) -> Result<(DynamicImage, Option<Vec<u8>>), String> {
    let damaged = |_| DAMAGED.to_owned();
    guarded(|| {
        let reader = ImageReader::new(Cursor::new(file)).with_guessed_format().map_err(|_| DAMAGED)?;
        let mut decoder = reader.into_decoder().map_err(damaged)?;
        let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        let profile = decoder.icc_profile().ok().flatten();
        let mut picture = DynamicImage::from_decoder(decoder).map_err(damaged)?;
        picture.apply_orientation(turn);
        // The colors for printing are converted here, so their profile does not fit.
        let space: &[u8] = if picture.color().has_color() { b"RGB " } else { b"GRAY" };
        Ok((picture, profile.filter(|p| p.get(16..20) == Some(space))))
    })
    .map_err(|_| lang::text(DAMAGED).to_owned())
}

fn encode(picture: DynamicImage, profile: Option<Vec<u8>>, extension: &str) -> Option<Vec<u8>> {
    let mut file = Vec::new();
    if extension == "png" {
        let mut encoder = PngEncoder::new(&mut file);
        let _ = profile.map(|p| encoder.set_icc_profile(p));
        picture.write_with_encoder(encoder).ok()?;
    } else {
        let mut encoder = JpegEncoder::new_with_quality(&mut file, 90);
        let _ = profile.map(|p| encoder.set_icc_profile(p));
        let picture = if picture.color().has_color() {
            DynamicImage::ImageRgb8(picture.into_rgb8())
        } else {
            DynamicImage::ImageLuma8(picture.into_luma8())
        };
        picture.write_with_encoder(encoder).ok()?;
    }
    Some(file)
}

/// Makes a picture that LaTeX shows the right way. Returns it with the ending for its name, or says
/// what to do.
fn usable(file: Vec<u8>) -> Result<(Vec<u8>, &'static str), String> {
    let kind = kind(&file);
    match kind {
        "PDF" => Ok((file, "pdf")),
        "PNG" => decode(&file).map(|_| (file, "png")),
        "JPEG" if !has_end(&file) => Err(t!("A part of the photo is missing. Copy or download it again.").to_owned()),
        "JPEG" if orientation(&file) == Orientation::NoTransforms => Ok((file, "jpg")),
        "JPEG" => {
            let turned = decode(&file).ok().and_then(|(picture, profile)| encode(picture, profile, "jpg"));
            Ok((turned.unwrap_or(file), "jpg"))
        }
        "WebP" | "GIF" | "BMP" => {
            let (picture, profile) = decode(&file)?;
            // Photos from websites. As PNG, they would be many times larger.
            let photo = kind == "WebP" && !picture.color().has_alpha() && file[..file.len().min(1 << 16)].windows(4).any(|w| w == b"VP8 ");
            let extension = if photo { "jpg" } else { "png" };
            Ok((encode(picture, profile, extension).ok_or_else(|| lang::text(DAMAGED))?, extension))
        }
        other => Err(advice(other)),
    }
}

/// Copies a picture into this folder, so that LaTeX can use it. Returns its name there.
pub fn add(from: &Path, folder: &Path) -> Result<String, String> {
    let shown = from.file_name().unwrap_or_default().to_string_lossy();
    let failed = |e| t!("Could not copy the picture {name}: {reason}.", name = shown, reason = reason(&e));
    let (file, extension) = usable(patiently(|| fs::read(from)).map_err(failed)?)
        .map_err(|e| t!("Could not add {name}. {reason}", name = shown, reason = e))?;
    let keep = |c: char| if c.is_alphanumeric() || "-_".contains(c) { c } else { '-' };
    let stem: String = from.file_stem().unwrap_or_default().to_string_lossy().chars().map(keep).collect();
    fs::create_dir_all(folder).map_err(failed)?;
    let names = std::iter::once(format!("{stem}.{extension}")).chain((2..).map(|n| format!("{stem}-{n}.{extension}")));
    for name in names {
        let path = folder.join(&name);
        // The same picture is only needed once.
        if path.exists() && fs::read(&path).is_ok_and(|there| there == file) {
            return Ok(name);
        }
        if !path.exists() {
            write(&path, &file).map_err(failed)?;
            return Ok(name);
        }
    }
    unreachable!()
}

/// Makes a PNG or JPEG file from another picture, the right way up.
pub fn convert(from: &Path, to: &Path) -> Result<(), String> {
    let failed = |e| t!("Could not convert the picture: {reason}.", reason = reason(&e));
    let (picture, profile) = decode(&fs::read(from).map_err(failed)?)?;
    let extension = to.extension().unwrap_or_default().to_string_lossy();
    write(to, &encode(picture, profile, &extension).ok_or_else(|| lang::text(DAMAGED))?).map_err(failed)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    const WEBP: [u8; 60] = [
        0x52, 0x49, 0x46, 0x46, 0x34, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x20, 0x28, 0x00, 0x00, 0x00, //
        0x70, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0x08, 0x00, 0x08, 0x00, 0x04, 0x00, 0x68, 0x25, 0xa0, 0x02, 0x74, 0x01, 0x40, 0x00, //
        0x00, 0xfe, 0xe8, 0x38, 0xba, 0xe2, 0xe6, 0xc8, 0x8a, 0x3f, 0xf8, 0x87, 0x3f, 0xad, 0xbf, 0xee, 0x53, 0x58, 0x80, 0x00,
    ];

    /// A photo of 80 x 48 pixels, red on the left and blue on the right, with this turn mark.
    pub fn photo(turn: u8) -> Vec<u8> {
        let mut file = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(&mut file, 90);
        let exif = [&b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0"[..], &[turn, 0, 0, 0, 0, 0, 0, 0]].concat();
        encoder.set_exif_metadata(exif).unwrap();
        let side = |x, _| if x < 40 { Rgb([220, 20, 20]) } else { Rgb([20, 20, 220]) };
        RgbImage::from_fn(80, 48, side).write_with_encoder(encoder).unwrap();
        file
    }

    #[test]
    fn pictures_are_made_ready_for_latex() {
        let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-images");
        fs::create_dir_all(&dir).unwrap();
        let images = dir.join("images");
        let put = |name: &str, file: &[u8]| {
            fs::write(dir.join(name), file).unwrap();
            add(&dir.join(name), &images)
        };
        // Held upright, with the top of the picture on the left of the file.
        assert_eq!(orientation(&photo(6)), Orientation::Rotate90);
        assert_eq!(put("my photo.1.JPG", &photo(6)).unwrap(), "my-photo-1.jpg");
        let file = fs::read(images.join("my-photo-1.jpg")).unwrap();
        assert!(has_end(&file) && orientation(&file) == Orientation::NoTransforms);
        let turned = image::load_from_memory(&file).unwrap().into_rgb8();
        assert_eq!(turned.dimensions(), (48, 80));
        assert!(turned.get_pixel(24, 5)[0] > 200 && turned.get_pixel(24, 75)[2] > 200, "it is upside down");
        // Nothing to do, so nothing changes. The same picture is there only once.
        assert_eq!(put("été.jfif", &photo(1)).unwrap(), "été.jpg");
        assert_eq!(fs::read(images.join("été.jpg")).unwrap(), photo(1));
        assert_eq!(put("été.jpg", &photo(1)).unwrap(), "été.jpg");
        assert_eq!(put("été.jpg", &photo(3)).unwrap(), "été-2.jpg");
        // Other kinds, also with a wrong name.
        assert_eq!(put("site.webp", &WEBP).unwrap(), "site.jpg");
        assert_eq!(put("saved.jpg", &WEBP).unwrap(), "saved.jpg");
        assert_eq!(kind(&fs::read(images.join("saved.jpg")).unwrap()), "JPEG");
        for (name, format) in
            [("old.gif", image::ImageFormat::Gif), ("old.bmp", image::ImageFormat::Bmp), ("old.webp", image::ImageFormat::WebP)]
        {
            RgbImage::from_pixel(6, 4, Rgb([0, 128, 0])).save_with_format(dir.join(name), format).unwrap();
            let new = add(&dir.join(name), &images).unwrap();
            assert!(new.starts_with("old") && new.ends_with(".png") && kind(&fs::read(images.join(new)).unwrap()) == "PNG", "{name}");
        }
        assert_eq!(put("plan.pdf", b"%PDF-1.5").unwrap(), "plan.pdf");
        // What does not work is not added.
        let png = fs::read(images.join("old.png")).unwrap();
        let there = fs::read_dir(&images).unwrap().count();
        let refused: [(&str, &[u8], &str); 8] = [
            ("half.png", &png[..png.len() - 20], "The file is damaged."),
            ("half.jpg", &photo(1)[..700], "A part of the photo is missing."),
            ("half.webp", &WEBP[..30], "The file is damaged."),
            ("IMG_1.HEIC", b"\0\0\0\x24ftypheic\0\0\0\0", "It is a photo in the format of iPhones."),
            ("a.avif", b"\0\0\0\x24ftypavif\0\0\0\0", "It is an AVIF picture."),
            ("drawing.svg", b"<svg/>", "SVG pictures do not work in LaTeX."),
            ("page.png", b"<!DOCTYPE html>", "It is not a picture but a web page."),
            ("empty.png", b"", "The file is empty."),
        ];
        for (name, file, why) in refused {
            let answer = put(name, file).unwrap_err();
            assert!(answer.starts_with(&format!("Could not add {name}. {why}")), "{answer}");
        }
        assert!(add(&dir.join("gone.png"), &images).unwrap_err().starts_with("Could not copy the picture gone.png: "));
        assert_eq!(fs::read_dir(&images).unwrap().count(), there);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn damaged_photos_do_no_harm() {
        let good = photo(6);
        for len in 0..good.len() {
            assert!(!has_end(&good[..len]));
            let _ = (orientation(&good[..len]), kind(&good[..len]));
        }
        for at in 0..good.len().min(700) {
            let mut file = good.clone();
            file[at] = 0xff;
            let _ = (orientation(&file), has_end(&file));
        }
        assert!(has_end(&good));
    }
}
