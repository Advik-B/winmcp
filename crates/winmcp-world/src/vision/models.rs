//! Finding and loading ONNX Runtime and the three vision models.
//!
//! Nothing loads until the first vision map, because the models take a few
//! hundred megabytes and most apps never need them.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use oar_ocr::oarocr::{OAROCR, OAROCRBuilder};
use oar_ocr::predictors::TextDetectionConfig;
use ort::environment::Environment;
use ort::session::Session;

/// Where the files sit, relative to each search root. The first entry is the
/// layout next to a shipped winmcp.exe, the second is the dev `.tools/`.
const ORT_DLL: [&str; 2] = ["onnxruntime.dll", "onnxruntime/lib/onnxruntime.dll"];
const DET: [&str; 2] = [
    "PP-OCRv6_det_small.onnx",
    "paddleocr-det/PP-OCRv6_det_small.onnx",
];
const REC: [&str; 2] = [
    "PP-OCRv6_rec_small.onnx",
    "paddleocr-rec/PP-OCRv6_rec_small.onnx",
];
const DICT: [&str; 2] = ["ppocrv6_dict.txt", "paddleocr-dict/ppocrv6_dict.txt"];
const DETECTOR: [&str; 2] = [
    "icon_detect_v3.onnx",
    "omniparser-detect/icon_detect_v3.onnx",
];

#[derive(Debug, Clone, thiserror::Error)]
pub enum VisionError {
    #[error(
        "the vision models are missing ({0} not found). Run `uv run tools/fetch.py` and \
         `uv run tools/export_detector.py`, or set WINMCP_MODELS to their folder"
    )]
    NoModels(&'static str),
    #[error("could not load ONNX Runtime: {0}")]
    Runtime(String),
    #[error("could not load a vision model: {0}")]
    Load(String),
    #[error("the vision model failed: {0}")]
    Run(String),
}

/// The loaded models. One at a time runs each, because ONNX Runtime sessions
/// are not safe to run from two threads at once.
pub struct Engine {
    pub ocr: Mutex<OAROCR>,
    pub detector: Mutex<Session>,
}

/// The folders to search, in order.
fn roots() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(dir) = std::env::var_os("WINMCP_MODELS") {
        out.push(PathBuf::from(dir));
    }
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        out.push(exe_dir.join("models"));
        out.push(exe_dir);
    }
    // a dev build finds the pinned tools in the checkout it was built from
    out.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.tools"));
    out
}

fn find(candidates: [&'static str; 2]) -> Result<PathBuf, VisionError> {
    roots()
        .iter()
        .flat_map(|root| candidates.iter().map(move |rel| root.join(rel)))
        .find(|path| path.is_file())
        .ok_or(VisionError::NoModels(candidates[0]))
}

/// ONNX Runtime allows one environment per process, and its DLL loads once,
/// so a failure here sticks until the server restarts.
fn environment() -> Result<Environment, VisionError> {
    static ENV: OnceLock<Result<Environment, VisionError>> = OnceLock::new();
    ENV.get_or_init(|| {
        let dll = find(ORT_DLL)?;
        let env = ort::init_from(&dll)
            .map_err(|e| VisionError::Runtime(format!("{}: {e}", dll.display())))?
            .with_name("winmcp")
            .build()
            .map_err(|e| VisionError::Runtime(e.to_string()))?;
        oar_ocr::core::inference::set_ort_environment(env.clone())
            .map_err(|e| VisionError::Runtime(e.to_string()))?;
        Ok(env)
    })
    .clone()
}

fn load() -> Result<Engine, VisionError> {
    // look for every file first, so a missing model fails fast and by name
    let (det, rec, dict, detector) = (find(DET)?, find(REC)?, find(DICT)?, find(DETECTOR)?);
    let env = environment()?;

    let ocr = OAROCRBuilder::new(det, rec, dict)
        .text_detection_config(TextDetectionConfig::pp_ocrv6())
        .build()
        .map_err(|e| VisionError::Load(format!("OCR: {e}")))?;
    let detector = Session::builder(&env)
        .and_then(|mut b| b.commit_from_file(&detector))
        .map_err(|e| VisionError::Load(format!("{}: {e}", detector.display())))?;
    Ok(Engine {
        ocr: Mutex::new(ocr),
        detector: Mutex::new(detector),
    })
}

/// The models, loaded on first use. A missing file is tried again on the
/// next call, so fetching the models needs no restart.
pub fn engine() -> Result<Arc<Engine>, VisionError> {
    static ENGINE: Mutex<Option<Arc<Engine>>> = Mutex::new(None);
    let mut slot = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(engine) = slot.as_ref() {
        return Ok(engine.clone());
    }
    let engine = Arc::new(load()?);
    *slot = Some(engine.clone());
    Ok(engine)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_names_the_fix() {
        let err = find(["no-such-model.onnx", "nowhere/no-such-model.onnx"]).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("no-such-model.onnx"), "{msg}");
        assert!(msg.contains("tools/fetch.py"), "{msg}");
    }

    #[test]
    fn dev_tools_are_found() {
        // the pinned files, fetched by tools/fetch.py
        for files in [ORT_DLL, DET, REC, DICT] {
            find(files).unwrap_or_else(|e| panic!("{e}"));
        }
    }
}
