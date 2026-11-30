//! Text read off a picture of the screen (PowerToys' Text Extractor, macOS's Live Text, the
//! ii shell's OCR): ocrs, a pure-Rust engine (no tesseract library or process), with its two
//! models from the package (`/usr/share/kestrel/ocr`). Loaded for each reading and let go
//! after (about 12 MB of models, used now and then). Blocking: call off the UI thread.

use std::path::PathBuf;

/// Where the models are: kestrel's package's, or `KESTREL_OCR_MODELS` (a build not installed).
fn models() -> PathBuf {
    std::env::var_os("KESTREL_OCR_MODELS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/usr/share/kestrel/ocr"))
}

/// Screen text is small for a model made on pages: pictures narrower than this are enlarged
/// (by a whole factor, smoothly) before reading.
const READABLE_W: u32 = 1600;

/// The text in an opaque RGBA picture `w` × `h`, line by line, or why there is none.
pub fn read(rgba: &[u8], w: u32, h: u32) -> Result<String, String> {
    use ocrs::{ImageSource, OcrEngine, OcrEngineParams};
    let dir = models();
    let load = |name: &str| {
        rten::Model::load_file(dir.join(name))
            .map_err(|e| format!("{}: {e}", dir.join(name).display()))
    };
    let engine = OcrEngine::new(OcrEngineParams {
        detection_model: Some(load("text-detection.onnx")?),
        recognition_model: Some(load("text-recognition.onnx")?),
        ..Default::default()
    })
    .map_err(|e| e.to_string())?;
    let img = image::RgbaImage::from_raw(w, h, rgba.to_vec()).ok_or("a broken picture")?;
    let k = (READABLE_W / w.max(1)).clamp(1, 3);
    let img = if k > 1 {
        image::imageops::resize(&img, w * k, h * k, image::imageops::FilterType::CatmullRom)
    } else {
        img
    };
    let rgb = image::DynamicImage::ImageRgba8(img).into_rgb8();
    let source =
        ImageSource::from_bytes(rgb.as_raw(), rgb.dimensions()).map_err(|e| e.to_string())?;
    let input = engine.prepare_input(source).map_err(|e| e.to_string())?;
    let words = engine.detect_words(&input).map_err(|e| e.to_string())?;
    let lines = engine.find_text_lines(&input, &words);
    let texts = engine
        .recognize_text(&input, &lines)
        .map_err(|e| e.to_string())?;
    let text = texts
        .iter()
        .flatten()
        .map(|l| l.to_string())
        .map(|l| l.trim().to_string())
        // A single mark is noise more often than text (ocrs' own advice).
        .filter(|l| l.chars().count() > 1)
        .collect::<Vec<_>>()
        .join("\n");
    Ok(text)
}
