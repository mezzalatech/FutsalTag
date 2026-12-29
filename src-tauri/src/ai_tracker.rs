use crate::ffmpeg;
use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use tauri::Manager;

static ORT_ENV: OnceLock<Environment> = OnceLock::new();
static YOLOX_SESSION_CACHE: OnceLock<Mutex<Option<(PathBuf, Session, u32, u32, &'static str)>>> =
    OnceLock::new();
static AI_TRACK_GEN: AtomicU64 = AtomicU64::new(0);

#[tauri::command]
pub fn cancel_active_ai_tracking() {
    AI_TRACK_GEN.fetch_add(1, Ordering::SeqCst);
}

fn begin_ai_tracking_job() -> u64 {
    AI_TRACK_GEN.fetch_add(1, Ordering::SeqCst) + 1
}

fn is_ai_tracking_cancelled(expected_gen: u64) -> bool {
    AI_TRACK_GEN.load(Ordering::SeqCst) != expected_gen
}

fn assign_exclusive_pairs(cands: &mut [(usize, usize, f32)]) -> Vec<(usize, usize)> {
    cands.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    let mut used_a = Vec::<usize>::new();
    let mut used_b = Vec::<usize>::new();
    let mut out = Vec::new();
    for &(a, b, _) in cands.iter() {
        if !used_a.contains(&a) && !used_b.contains(&b) {
            used_a.push(a);
            used_b.push(b);
            out.push((a, b));
        }
    }
    out
}

pub(crate) fn get_ort_env() -> Result<&'static Environment, String> {
    if let Some(env) = ORT_ENV.get() {
        return Ok(env);
    }
    let env = ort::init()
        .with_name("futsaltag-pro")
        .build()
        .map_err(|e| format!("Gagal menginisialisasi ONNX Runtime Environment: {}", e))?;
    let _ = ORT_ENV.set(env);
    ORT_ENV
        .get()
        .ok_or_else(|| "Gagal menyimpan ONNX Environment".to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiModelStatus {
    pub available: bool,
    pub model_path: Option<String>,
    pub engine: String,
    pub input_size: [u32; 2],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedObject {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub foot_x: f32,
    pub foot_y: f32,
    pub confidence: f32,
    pub class_id: i32,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackingKeyframeDto {
    pub time: f64,
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MultiPlayerTrackDto {
    pub id: String,
    pub label: String,
    pub team: String,
    pub color: String,
    pub keyframes: Vec<TrackingKeyframeDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnnxTrackingResult {
    pub tracks: Vec<MultiPlayerTrackDto>,
    pub frames_processed: usize,
    pub model_used: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameDetectionsDto {
    pub time: f64,
    pub boxes: Vec<DetectedObject>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnchorPinDto {
    pub time: f64,
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SinglePlayerTrackResult {
    pub keyframes: Vec<TrackingKeyframeDto>,
    pub frames_processed: usize,
    pub matched_ai_frames: usize,
    pub fallback_frames: usize,
    pub camera_pan_frames: usize,
    pub engine_info: String,
    pub anchor_box: Option<DetectedObject>,
}

pub fn resolve_yolox_model_path(app: Option<&tauri::AppHandle>) -> Option<PathBuf> {
    resolve_preferred_model(
        app,
        &[
            "yolo26m.onnx",
            "yolo26s.onnx",
            "yolo26n.onnx",
            "yolo11s.onnx",
            "yolo11n.onnx",
            "yolox_s.onnx",
            "yolox_nano.onnx",
        ],
    )
}

pub fn resolve_tracking_model_path(app: Option<&tauri::AppHandle>) -> Option<PathBuf> {
    resolve_preferred_model(
        app,
        &[
            "yolo26m.onnx",
            "yolo26s.onnx",
            "yolo26n.onnx",
            "yolo11s.onnx",
            "yolo11n.onnx",
            "yolox_s.onnx",
            "yolox_nano.onnx",
        ],
    )
}

fn resolve_preferred_model(app: Option<&tauri::AppHandle>, model_names: &[&str]) -> Option<PathBuf> {
    if let Some(handle) = app {
        if let Ok(res_dir) = handle.path().resource_dir() {
            for name in model_names {
                for rel in [
                    format!("resources/models/{}", name),
                    format!("models/{}", name),
                    name.to_string(),
                ] {
                    let p = res_dir.join(rel);
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for name in model_names {
        for p in [
            manifest_dir.join(format!("resources/models/{}", name)),
            PathBuf::from(format!("src-tauri/resources/models/{}", name)),
            PathBuf::from(format!("resources/models/{}", name)),
        ] {
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

fn model_variant_label(path: &Path) -> &'static str {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if name.contains("yolo26m") {
        "YOLO26-M"
    } else if name.contains("yolo26s") {
        "YOLO26-S"
    } else if name.contains("yolo26n") {
        "YOLO26-N"
    } else if name.contains("yolo11s") {
        "YOLO11-S"
    } else if name.contains("yolo11n") {
        "YOLO11-N"
    } else if name.contains("yolox_s") {
        "YOLOX-S"
    } else {
        "YOLOX-Nano"
    }
}

pub(crate) fn recommended_onnx_intra_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(1, 4))
        .unwrap_or(2)
}

pub(crate) fn build_accelerated_session(model_path: &Path) -> Result<(Session, &'static str), String> {
    let env = get_ort_env()?;
    let threads = recommended_onnx_intra_threads();
    let force_cpu = std::env::var("FUTSALTAG_ORT_CPU_ONLY")
        .ok()
        .as_deref()
        == Some("1");

    if !force_cpu {
        #[cfg(target_os = "macos")]
        {
            let coreml_ep = ort::ep::CoreML::default()
                .with_model_format(ort::ep::coreml::ModelFormat::MLProgram)
                .build();
            if let Ok(builder) = Session::builder(env) {
                if let Ok(builder) = builder.with_execution_providers([coreml_ep]) {
                    if let Ok(mut builder) = builder.with_intra_threads(threads) {
                        if let Ok(sess) = builder.commit_from_file(model_path) {
                            return Ok((sess, "CoreML"));
                        }
                    }
                }
            }
        }

        #[cfg(target_os = "windows")]
        {
            let dml_ep = ort::ep::DirectML::default()
                .with_performance_preference(
                    ort::ep::directml::PerformancePreference::HighPerformance,
                )
                .build();
            if let Ok(builder) = Session::builder(env) {
                if let Ok(builder) = builder.with_execution_providers([dml_ep]) {
                    if let Ok(builder) = builder.with_parallel_execution(false) {
                        if let Ok(builder) = builder.with_memory_pattern(false) {
                            if let Ok(mut builder) = builder.with_intra_threads(threads) {
                                if let Ok(sess) = builder.commit_from_file(model_path) {
                                    return Ok((sess, "DirectML"));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let session = Session::builder(env)
        .map_err(|e| format!("Gagal membuat ONNX session builder: {}", e))?
        .with_intra_threads(threads)
        .map_err(|e| format!("Gagal mengatur thread ONNX: {}", e))?
        .commit_from_file(model_path)
        .map_err(|e| format!("Gagal memuat model ONNX '{}': {}", model_path.display(), e))?;

    Ok((session, "CPU"))
}

fn load_yolox_session(model_path: &Path) -> Result<(Session, u32, u32, &'static str), String> {
    let (session, ep_label) = build_accelerated_session(model_path)?;

    let (mut in_h, mut in_w) = (640u32, 640u32);
    if let Some(first_input) = session.inputs().first() {
        if let ort::value::ValueType::Tensor { shape, .. } = first_input.dtype() {
            if shape.len() == 4 {
                if shape[2] > 0 {
                    in_h = shape[2] as u32;
                }
                if shape[3] > 0 {
                    in_w = shape[3] as u32;
                }
            }
        }
    }

    Ok((session, in_w, in_h, ep_label))
}

fn with_yolox_session_meta<T, F>(model_path: &Path, f: F) -> Result<T, String>
where
    F: FnOnce(&mut Session, u32, u32, &'static str) -> Result<T, String>,
{
    let cache_lock = YOLOX_SESSION_CACHE.get_or_init(|| Mutex::new(None));
    let mut guard = cache_lock
        .lock()
        .map_err(|_| "Mutex cache ONNX Runtime terkunci".to_string())?;
    let needs_reload = match guard.as_ref() {
        Some((cached_path, _, _, _, _)) => cached_path != model_path,
        None => true,
    };
    if needs_reload {
        let (sess, in_w, in_h, ep_label) = load_yolox_session(model_path)?;
        *guard = Some((model_path.to_path_buf(), sess, in_w, in_h, ep_label));
    }
    let (_, session, in_w, in_h, ep_label) = guard
        .as_mut()
        .ok_or_else(|| "Gagal mengambil session cache ONNX".to_string())?;
    f(session, *in_w, *in_h, *ep_label)
}

pub(crate) fn with_yolox_session<T, F>(model_path: &Path, f: F) -> Result<T, String>
where
    F: FnOnce(&mut Session, u32, u32) -> Result<T, String>,
{
    with_yolox_session_meta(model_path, |session, in_w, in_h, _| f(session, in_w, in_h))
}

#[derive(Clone)]
struct RawDet {
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    score: f32,
    class_id: i32,
}

fn iou(a: &RawDet, b: &RawDet) -> f32 {
    let ix1 = a.x1.max(b.x1);
    let iy1 = a.y1.max(b.y1);
    let ix2 = a.x2.min(b.x2);
    let iy2 = a.y2.min(b.y2);
    let iw = (ix2 - ix1).max(0.0);
    let ih = (iy2 - iy1).max(0.0);
    let inter = iw * ih;
    let area_a = (a.x2 - a.x1).max(0.0) * (a.y2 - a.y1).max(0.0);
    let area_b = (b.x2 - b.x1).max(0.0) * (b.y2 - b.y1).max(0.0);
    let union = area_a + area_b - inter;
    if union <= 1e-6 { 0.0 } else { inter / union }
}

fn nms(mut dets: Vec<RawDet>, iou_thresh: f32) -> Vec<RawDet> {
    dets.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut keep = Vec::new();
    let mut suppressed = vec![false; dets.len()];
    for i in 0..dets.len() {
        if suppressed[i] {
            continue;
        }
        keep.push(dets[i].clone());
        for j in (i + 1)..dets.len() {
            if !suppressed[j]
                && dets[i].class_id == dets[j].class_id
                && iou(&dets[i], &dets[j]) > iou_thresh
            {
                suppressed[j] = true;
            }
        }
    }
    keep
}

#[cfg(test)]
pub fn detect_rgb_frame(
    session: &mut Session,
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    in_w: u32,
    in_h: u32,
) -> Result<Vec<DetectedObject>, String> {
    detect_rgb_frame_with_thresh(session, rgb, frame_w, frame_h, in_w, in_h, 0.35, 0.25)
}

pub(crate) fn letterbox_bilinear_nchw(
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    in_w: u32,
    in_h: u32,
    bgr_order: bool,
    scale_01: bool,
    center_pad: bool,
    pad_val: f32,
) -> (Vec<f32>, f32, f32, f32) {
    let fw = frame_w as f32;
    let fh = frame_h as f32;
    let iw = in_w as f32;
    let ih = in_h as f32;

    let ratio = (iw / fw).min(ih / fh);
    let resized_w = ((fw * ratio).round() as u32).min(in_w).max(1);
    let resized_h = ((fh * ratio).round() as u32).min(in_h).max(1);
    let pad_x = if center_pad { (in_w - resized_w) / 2 } else { 0 };
    let pad_y = if center_pad { (in_h - resized_h) / 2 } else { 0 };

    let plane_size = (in_w * in_h) as usize;
    let mut nchw = vec![pad_val; plane_size * 3];

    let fw_max = (frame_w.saturating_sub(1)) as f32;
    let fh_max = (frame_h.saturating_sub(1)) as f32;
    let mul = if scale_01 { 1.0 / 255.0 } else { 1.0 };

    for y in 0..resized_h {
        let src_yf = (((y as f32 + 0.5) / ratio) - 0.5).clamp(0.0, fh_max);
        let y0 = src_yf.floor() as u32;
        let y1 = (y0 + 1).min(frame_h - 1);
        let wy = src_yf - y0 as f32;
        let wy0 = 1.0 - wy;
        let dst_y = y + pad_y;
        for x in 0..resized_w {
            let src_xf = (((x as f32 + 0.5) / ratio) - 0.5).clamp(0.0, fw_max);
            let x0 = src_xf.floor() as u32;
            let x1 = (x0 + 1).min(frame_w - 1);
            let wx = src_xf - x0 as f32;
            let wx0 = 1.0 - wx;

            let i00 = ((y0 * frame_w + x0) * 3) as usize;
            let i01 = ((y0 * frame_w + x1) * 3) as usize;
            let i10 = ((y1 * frame_w + x0) * 3) as usize;
            let i11 = ((y1 * frame_w + x1) * 3) as usize;

            let w00 = wy0 * wx0;
            let w01 = wy0 * wx;
            let w10 = wy * wx0;
            let w11 = wy * wx;

            let r = (rgb[i00] as f32 * w00
                + rgb[i01] as f32 * w01
                + rgb[i10] as f32 * w10
                + rgb[i11] as f32 * w11)
                * mul;
            let g = (rgb[i00 + 1] as f32 * w00
                + rgb[i01 + 1] as f32 * w01
                + rgb[i10 + 1] as f32 * w10
                + rgb[i11 + 1] as f32 * w11)
                * mul;
            let b = (rgb[i00 + 2] as f32 * w00
                + rgb[i01 + 2] as f32 * w01
                + rgb[i10 + 2] as f32 * w10
                + rgb[i11 + 2] as f32 * w11)
                * mul;

            let dst_idx = (dst_y * in_w + (x + pad_x)) as usize;
            if bgr_order {
                nchw[dst_idx] = b;
                nchw[plane_size + dst_idx] = g;
                nchw[plane_size * 2 + dst_idx] = r;
            } else {
                nchw[dst_idx] = r;
                nchw[plane_size + dst_idx] = g;
                nchw[plane_size * 2 + dst_idx] = b;
            }
        }
    }

    (nchw, ratio, pad_x as f32, pad_y as f32)
}

#[allow(clippy::too_many_arguments)]
fn decode_yolo26_e2e_rows(
    data: &[f32],
    n: usize,
    in_w: u32,
    in_h: u32,
    fw: f32,
    fh: f32,
    ratio: f32,
    pad_x: f32,
    pad_y: f32,
    person_thresh: f32,
    ball_thresh: f32,
) -> Vec<RawDet> {
    let mut max_coord = 0.0f32;
    for i in 0..n {
        let base = i * 6;
        if data[base + 4] > 0.05 {
            max_coord = max_coord.max(data[base + 2]).max(data[base + 3]);
        }
    }
    let is_norm = max_coord > 0.0 && max_coord <= 1.5;
    let iw = in_w as f32;
    let ih = in_h as f32;
    let mut out = Vec::new();
    for i in 0..n {
        let base = i * 6;
        let conf = data[base + 4];
        let cls = data[base + 5].round() as i32;
        let keep = (cls == 0 && conf >= person_thresh) || (cls == 32 && conf >= ball_thresh);
        if !keep {
            continue;
        }
        let (rx1, ry1, rx2, ry2) = if is_norm {
            (
                data[base] * iw,
                data[base + 1] * ih,
                data[base + 2] * iw,
                data[base + 3] * ih,
            )
        } else {
            (data[base], data[base + 1], data[base + 2], data[base + 3])
        };
        let x1 = ((rx1 - pad_x) / ratio).clamp(0.0, fw);
        let y1 = ((ry1 - pad_y) / ratio).clamp(0.0, fh);
        let x2 = ((rx2 - pad_x) / ratio).clamp(0.0, fw);
        let y2 = ((ry2 - pad_y) / ratio).clamp(0.0, fh);
        if x2 - x1 < 4.0 || y2 - y1 < 4.0 {
            continue;
        }
        out.push(RawDet {
            x1,
            y1,
            x2,
            y2,
            score: conf,
            class_id: cls,
        });
    }
    out
}

pub fn detect_rgb_frame_with_thresh(
    session: &mut Session,
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    in_w: u32,
    in_h: u32,
    person_thresh: f32,
    ball_thresh: f32,
) -> Result<Vec<DetectedObject>, String> {
    let (is_yolo26_e2e, is_yolo11) = session
        .outputs()
        .first()
        .map(|o| {
            if let ort::value::ValueType::Tensor { shape, .. } = o.dtype() {
                if shape.len() == 3 && shape[2] == 6 {
                    (true, false)
                } else if shape.len() == 3 && (shape[1] == 84 || shape[2] == 84) {
                    (false, true)
                } else {
                    (false, false)
                }
            } else {
                (false, false)
            }
        })
        .unwrap_or((false, false));

    let fw = frame_w as f32;
    let fh = frame_h as f32;

    let (nchw, ratio, pad_x, pad_y) = if is_yolo26_e2e || is_yolo11 {
        letterbox_bilinear_nchw(rgb, frame_w, frame_h, in_w, in_h, false, true, true, 114.0 / 255.0)
    } else {
        letterbox_bilinear_nchw(rgb, frame_w, frame_h, in_w, in_h, true, false, false, 114.0)
    };

    let input_tensor = Tensor::from_array((
        [1usize, 3usize, in_h as usize, in_w as usize],
        nchw.into_boxed_slice(),
    ))
    .map_err(|e| format!("Gagal membuat tensor input detektor: {}", e))?;

    let input_name = session
        .inputs()
        .first()
        .map(|i| i.name().to_string())
        .unwrap_or_else(|| "images".to_string());

    let outputs = session
        .run(ort::inputs![input_name.as_str() => input_tensor])
        .map_err(|e| format!("Inferensi detektor ONNX gagal: {}", e))?;

    let (shape, data) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| format!("Gagal ekstrak output tensor detektor: {}", e))?;

    let dims: Vec<usize> = shape.iter().map(|&d| d as usize).collect();
    let mut raw_dets = Vec::new();

    if is_yolo26_e2e {
        raw_dets = decode_yolo26_e2e_rows(
            data,
            dims[1],
            in_w,
            in_h,
            fw,
            fh,
            ratio,
            pad_x,
            pad_y,
            person_thresh,
            ball_thresh,
        );
    } else if is_yolo11 {
        let mut push_yolo11 = |cx: f32, cy: f32, bw: f32, bh: f32, p_score: f32, b_score: f32| {
            let (chosen_cls, chosen_score) =
                if p_score >= person_thresh && p_score >= b_score {
                    (0i32, p_score)
                } else if b_score >= ball_thresh {
                    (32i32, b_score)
                } else {
                    return;
                };
            let x1 = ((cx - bw * 0.5 - pad_x) / ratio).clamp(0.0, fw);
            let y1 = ((cy - bh * 0.5 - pad_y) / ratio).clamp(0.0, fh);
            let x2 = ((cx + bw * 0.5 - pad_x) / ratio).clamp(0.0, fw);
            let y2 = ((cy + bh * 0.5 - pad_y) / ratio).clamp(0.0, fh);
            if x2 - x1 < 4.0 || y2 - y1 < 4.0 {
                return;
            }
            raw_dets.push(RawDet {
                x1,
                y1,
                x2,
                y2,
                score: chosen_score,
                class_id: chosen_cls,
            });
        };

        if dims.len() == 3 && dims[1] == 84 {
            let n = dims[2];
            for i in 0..n {
                push_yolo11(
                    data[i],
                    data[n + i],
                    data[2 * n + i],
                    data[3 * n + i],
                    data[4 * n + i],
                    data[36 * n + i],
                );
            }
        } else if dims.len() == 3 && dims[2] == 84 {
            let n = dims[1];
            for i in 0..n {
                let base = i * 84;
                push_yolo11(
                    data[base],
                    data[base + 1],
                    data[base + 2],
                    data[base + 3],
                    data[base + 4],
                    data[base + 36],
                );
            }
        } else {
            return Err(format!("Bentuk output YOLO11 tidak dikenali: {:?}", dims));
        }
    } else {
        let (num_anchors, feat_dim) = if dims.len() == 3 {
            (dims[1], dims[2])
        } else if dims.len() == 2 {
            (dims[0], dims[1])
        } else {
            return Err(format!("Bentuk output YOLOX tidak dikenali: {:?}", dims));
        };

        if feat_dim < 6 {
            return Err(format!("Dimensi fitur YOLOX terlalu kecil: {}", feat_dim));
        }

        // Build YOLOX grid (x_offset, y_offset, stride) for strides [8, 16, 32]
        let strides = [8usize, 16, 32];
        let mut grid_meta: Vec<(f32, f32, f32)> = Vec::new();
        for s in strides {
            let gh = (in_h as usize) / s;
            let gw = (in_w as usize) / s;
            for gy in 0..gh {
                for gx in 0..gw {
                    grid_meta.push((gx as f32, gy as f32, s as f32));
                }
            }
        }
        let needs_grid_decode = grid_meta.len() == num_anchors;

        for i in 0..num_anchors {
            let base = i * feat_dim;
            let obj_conf = data[base + 4];
            if obj_conf < 0.10 {
                continue;
            }

            let person_cls_idx = 5;
            let ball_cls_idx = 5 + 32;

            let person_score = obj_conf * data[base + person_cls_idx];
            let ball_score = if feat_dim > ball_cls_idx {
                obj_conf * data[base + ball_cls_idx]
            } else {
                0.0
            };

            let (chosen_cls, chosen_score) =
                if person_score >= person_thresh && person_score >= ball_score {
                    (0i32, person_score)
                } else if ball_score >= ball_thresh {
                    (32i32, ball_score)
                } else {
                    continue;
                };

            let (cx, cy, bw, bh) = if needs_grid_decode {
                let (gx, gy, stride) = grid_meta[i];
                let cx = (data[base] + gx) * stride;
                let cy = (data[base + 1] + gy) * stride;
                let bw = data[base + 2].exp() * stride;
                let bh = data[base + 3].exp() * stride;
                (cx, cy, bw, bh)
            } else {
                (data[base], data[base + 1], data[base + 2], data[base + 3])
            };

            let x1 = ((cx - bw * 0.5 - pad_x) / ratio).clamp(0.0, fw);
            let y1 = ((cy - bh * 0.5 - pad_y) / ratio).clamp(0.0, fh);
            let x2 = ((cx + bw * 0.5 - pad_x) / ratio).clamp(0.0, fw);
            let y2 = ((cy + bh * 0.5 - pad_y) / ratio).clamp(0.0, fh);

            if x2 - x1 < 4.0 || y2 - y1 < 4.0 {
                continue;
            }

            raw_dets.push(RawDet {
                x1,
                y1,
                x2,
                y2,
                score: chosen_score,
                class_id: chosen_cls,
            });
        }
    }

    let kept = if is_yolo26_e2e {
        raw_dets.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        raw_dets
    } else {
        nms(raw_dets, 0.45)
    };
    let objects = kept
        .into_iter()
        .map(|d| {
            let x = (d.x1 / fw).clamp(0.0, 1.0);
            let y = (d.y1 / fh).clamp(0.0, 1.0);
            let w = ((d.x2 - d.x1) / fw).clamp(0.0, 1.0 - x);
            let h = ((d.y2 - d.y1) / fh).clamp(0.0, 1.0 - y);
            DetectedObject {
                x,
                y,
                w,
                h,
                foot_x: (x + w * 0.5).clamp(0.0, 1.0),
                foot_y: (y + h).clamp(0.0, 1.0),
                confidence: d.score,
                class_id: d.class_id,
                label: if d.class_id == 32 {
                    "Bola".to_string()
                } else {
                    "Pemain".to_string()
                },
            }
        })
        .collect();

    Ok(objects)
}

fn sample_torso_rgb(rgb: &[u8], frame_w: u32, frame_h: u32, obj: &DetectedObject) -> [f32; 3] {
    let x_start = (((obj.x + obj.w * 0.25) * frame_w as f32) as u32).min(frame_w - 1);
    let x_end = (((obj.x + obj.w * 0.75) * frame_w as f32) as u32)
        .max(x_start + 1)
        .min(frame_w);
    let y_start = (((obj.y + obj.h * 0.18) * frame_h as f32) as u32).min(frame_h - 1);
    let y_end = (((obj.y + obj.h * 0.50) * frame_h as f32) as u32)
        .max(y_start + 1)
        .min(frame_h);

    let mut sum = [0.0f32; 3];
    let mut cnt = 0.0f32;
    for py in y_start..y_end {
        for px in x_start..x_end {
            let idx = ((py * frame_w + px) * 3) as usize;
            sum[0] += rgb[idx] as f32;
            sum[1] += rgb[idx + 1] as f32;
            sum[2] += rgb[idx + 2] as f32;
            cnt += 1.0;
        }
    }
    if cnt > 0.0 {
        [sum[0] / cnt, sum[1] / cnt, sum[2] / cnt]
    } else {
        [128.0, 128.0, 128.0]
    }
}

fn extract_patch_hist64(
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
) -> [f32; 64] {
    let mut bins = [0.0f32; 64];
    if frame_w == 0 || frame_h == 0 || x1 <= x0 || y1 <= y0 {
        return bins;
    }
    let sx0 = x0.min(frame_w - 1);
    let sy0 = y0.min(frame_h - 1);
    let sx1 = x1.max(sx0 + 1).min(frame_w);
    let sy1 = y1.max(sy0 + 1).min(frame_h);

    let pad = ((sx1 - sx0) / 2).max(3);
    let mut count = 0.0f32;
    // Pass 0 skips pixels matching the scanline border (floor/sideline/banner); pass 1 falls back if too sparse.
    for pass in 0..2 {
        bins = [0.0f32; 64];
        count = 0.0f32;
        for py in sy0..sy1 {
            let (bg_l, bg_r) = if pass == 0 {
                let lx = sx0.saturating_sub(pad);
                let rx = (sx1 + pad).min(frame_w - 1);
                let li = ((py * frame_w + lx) * 3) as usize;
                let ri = ((py * frame_w + rx) * 3) as usize;
                let l = if li + 2 < rgb.len() {
                    Some((rgb[li] as i32, rgb[li + 1] as i32, rgb[li + 2] as i32))
                } else {
                    None
                };
                let r = if ri + 2 < rgb.len() {
                    Some((rgb[ri] as i32, rgb[ri + 1] as i32, rgb[ri + 2] as i32))
                } else {
                    None
                };
                (l, r)
            } else {
                (None, None)
            };
            for px in sx0..sx1 {
                let idx = ((py * frame_w + px) * 3) as usize;
                if idx + 2 >= rgb.len() {
                    continue;
                }
                let r_i = rgb[idx] as i32;
                let g_i = rgb[idx + 1] as i32;
                let b_i = rgb[idx + 2] as i32;
                if pass == 0 {
                    let dl = bg_l
                        .map(|(lr, lg, lb)| (r_i - lr).abs() + (g_i - lg).abs() + (b_i - lb).abs())
                        .unwrap_or(i32::MAX);
                    let dr = bg_r
                        .map(|(rr, rg, rb)| (r_i - rr).abs() + (g_i - rg).abs() + (b_i - rb).abs())
                        .unwrap_or(i32::MAX);
                    if dl.min(dr) < 70 {
                        continue;
                    }
                }
                let rf = rgb[idx] as f32 / 255.0;
                let gf = rgb[idx + 1] as f32 / 255.0;
                let bf = rgb[idx + 2] as f32 / 255.0;
                let max = rf.max(gf).max(bf);
                let min = rf.min(gf).min(bf);
                let delta = max - min;
                let sat = if max > 1e-6 { delta / max } else { 0.0 };
                // Separate chromatic hues (48 bins) from neutral white/gray/black (16 bins).
                if sat < 0.14 {
                    let vbin = ((max * 16.0).floor() as usize).min(15);
                    bins[48 + vbin] += 1.0;
                } else {
                    let mut h = if (max - rf).abs() < 1e-6 {
                        ((gf - bf) / delta).rem_euclid(6.0)
                    } else if (max - gf).abs() < 1e-6 {
                        (bf - rf) / delta + 2.0
                    } else {
                        (rf - gf) / delta + 4.0
                    } / 6.0;
                    if h >= 1.0 {
                        h = 0.0;
                    }
                    let hbin = ((h * 12.0).floor() as usize).min(11);
                    let sbin = if sat >= 0.35 { 1 } else { 0 };
                    let vbin = if max >= 0.55 { 1 } else { 0 };
                    let sv = sbin * 2 + vbin;
                    // Spread across adjacent hue bins so lighting shifts near bin edges stay matched.
                    bins[((hbin + 11) % 12) * 4 + sv] += 0.25;
                    bins[hbin * 4 + sv] += 0.50;
                    bins[((hbin + 1) % 12) * 4 + sv] += 0.25;
                }
                count += 1.0;
            }
        }
        if count >= 12.0 {
            break;
        }
    }
    if count > 0.0 {
        let inv = 1.0 / count;
        for bin in &mut bins {
            *bin *= inv;
        }
    }
    bins
}

fn extract_torso_fg_chroma(
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    obj: &DetectedObject,
) -> [f32; 2] {
    if frame_w == 0 || frame_h == 0 {
        return [0.0, 0.0];
    }
    let fw = frame_w as f32;
    let fh = frame_h as f32;
    let sx0 = (((obj.x + obj.w * 0.22) * fw).max(0.0) as u32).min(frame_w - 1);
    let sy0 = (((obj.y + obj.h * 0.16) * fh).max(0.0) as u32).min(frame_h - 1);
    let sx1 = (((obj.x + obj.w * 0.78) * fw).max(0.0) as u32)
        .max(sx0 + 1)
        .min(frame_w);
    let sy1 = (((obj.y + obj.h * 0.56) * fh).max(0.0) as u32)
        .max(sy0 + 1)
        .min(frame_h);
    let pad = ((sx1 - sx0) / 2).max(3);

    let mut sum_rg = 0.0f32;
    let mut sum_gb = 0.0f32;
    let mut count = 0.0f32;
    for pass in 0..2 {
        sum_rg = 0.0;
        sum_gb = 0.0;
        count = 0.0;
        for py in sy0..sy1 {
            let (bg_l, bg_r) = if pass == 0 {
                let lx = sx0.saturating_sub(pad);
                let rx = (sx1 + pad).min(frame_w - 1);
                let li = ((py * frame_w + lx) * 3) as usize;
                let ri = ((py * frame_w + rx) * 3) as usize;
                let l = if li + 2 < rgb.len() {
                    Some((rgb[li] as i32, rgb[li + 1] as i32, rgb[li + 2] as i32))
                } else {
                    None
                };
                let r = if ri + 2 < rgb.len() {
                    Some((rgb[ri] as i32, rgb[ri + 1] as i32, rgb[ri + 2] as i32))
                } else {
                    None
                };
                (l, r)
            } else {
                (None, None)
            };
            for px in sx0..sx1 {
                let idx = ((py * frame_w + px) * 3) as usize;
                if idx + 2 >= rgb.len() {
                    continue;
                }
                let r_i = rgb[idx] as i32;
                let g_i = rgb[idx + 1] as i32;
                let b_i = rgb[idx + 2] as i32;
                if pass == 0 {
                    let dl = bg_l
                        .map(|(lr, lg, lb)| (r_i - lr).abs() + (g_i - lg).abs() + (b_i - lb).abs())
                        .unwrap_or(i32::MAX);
                    let dr = bg_r
                        .map(|(rr, rg, rb)| (r_i - rr).abs() + (g_i - rg).abs() + (b_i - rb).abs())
                        .unwrap_or(i32::MAX);
                    if dl.min(dr) < 70 {
                        continue;
                    }
                }
                sum_rg += r_i as f32 - g_i as f32;
                sum_gb += g_i as f32 - b_i as f32;
                count += 1.0;
            }
        }
        if count >= 12.0 {
            break;
        }
    }
    if count > 0.0 {
        [sum_rg / count, sum_gb / count]
    } else {
        [0.0, 0.0]
    }
}

fn extract_torso_hist64(rgb: &[u8], frame_w: u32, frame_h: u32, obj: &DetectedObject) -> [f32; 64] {
    let fw = frame_w as f32;
    let fh = frame_h as f32;
    let x0 = ((obj.x + obj.w * 0.2) * fw).max(0.0) as u32;
    let x1 = ((obj.x + obj.w * 0.8) * fw).max(0.0) as u32;
    let y0 = ((obj.y + obj.h * 0.15) * fh).max(0.0) as u32;
    let y1 = ((obj.y + obj.h * 0.52) * fh).max(0.0) as u32;
    extract_patch_hist64(
        rgb,
        frame_w,
        frame_h,
        x0,
        y0,
        x1.max(x0 + 1),
        y1.max(y0 + 1),
    )
}

fn extract_lower_hist64(rgb: &[u8], frame_w: u32, frame_h: u32, obj: &DetectedObject) -> [f32; 64] {
    let fw = frame_w as f32;
    let fh = frame_h as f32;
    let x0 = ((obj.x + obj.w * 0.2) * fw).max(0.0) as u32;
    let x1 = ((obj.x + obj.w * 0.8) * fw).max(0.0) as u32;
    let y0 = ((obj.y + obj.h * 0.52) * fh).max(0.0) as u32;
    let y1 = ((obj.y + obj.h * 0.88) * fh).max(0.0) as u32;
    extract_patch_hist64(
        rgb,
        frame_w,
        frame_h,
        x0,
        y0,
        x1.max(x0 + 1),
        y1.max(y0 + 1),
    )
}

fn extract_head_hist64(rgb: &[u8], frame_w: u32, frame_h: u32, obj: &DetectedObject) -> [f32; 64] {
    let fw = frame_w as f32;
    let fh = frame_h as f32;
    let x0 = ((obj.x + obj.w * 0.25) * fw).max(0.0) as u32;
    let x1 = ((obj.x + obj.w * 0.75) * fw).max(0.0) as u32;
    let y0 = (obj.y * fh).max(0.0) as u32;
    let y1 = ((obj.y + obj.h * 0.18) * fh).max(0.0) as u32;
    extract_patch_hist64(rgb, frame_w, frame_h, x0, y0, x1.max(x0 + 1), y1.max(y0 + 1))
}

fn extract_shoes_hist64(rgb: &[u8], frame_w: u32, frame_h: u32, obj: &DetectedObject) -> [f32; 64] {
    let fw = frame_w as f32;
    let fh = frame_h as f32;
    let x0 = ((obj.x + obj.w * 0.15) * fw).max(0.0) as u32;
    let x1 = ((obj.x + obj.w * 0.85) * fw).max(0.0) as u32;
    let y0 = ((obj.y + obj.h * 0.82) * fh).max(0.0) as u32;
    let y1 = ((obj.y + obj.h) * fh).max(0.0) as u32;
    extract_patch_hist64(rgb, frame_w, frame_h, x0, y0, x1.max(x0 + 1), y1.max(y0 + 1))
}

const PAN_GRID_W: usize = 120;
const PAN_GRID_H: usize = 68;

fn downsample_luma_grid(rgb: &[u8], frame_w: u32, frame_h: u32) -> Vec<u8> {
    let mut grid = vec![0u8; PAN_GRID_W * PAN_GRID_H];
    if frame_w == 0 || frame_h == 0 {
        return grid;
    }
    for gy in 0..PAN_GRID_H {
        let sy = (((gy as f32 + 0.5) / PAN_GRID_H as f32) * frame_h as f32)
            .floor()
            .clamp(0.0, (frame_h - 1) as f32) as u32;
        for gx in 0..PAN_GRID_W {
            let sx = (((gx as f32 + 0.5) / PAN_GRID_W as f32) * frame_w as f32)
                .floor()
                .clamp(0.0, (frame_w - 1) as f32) as u32;
            let idx = ((sy * frame_w + sx) * 3) as usize;
            if idx + 2 < rgb.len() {
                let lum =
                    ((rgb[idx] as u32 * 77 + rgb[idx + 1] as u32 * 150 + rgb[idx + 2] as u32 * 29)
                        >> 8) as u8;
                grid[gy * PAN_GRID_W + gx] = lum;
            }
        }
    }
    grid
}

fn estimate_camera_pan(prev_luma: &[u8], curr_luma: &[u8]) -> (f32, f32) {
    if prev_luma.len() < PAN_GRID_W * PAN_GRID_H || curr_luma.len() < PAN_GRID_W * PAN_GRID_H {
        return (0.0, 0.0);
    }

    let sad_at = |dx: i32, dy: i32| -> u64 {
        let mut sad = 0u64;
        for gy in 8..60 {
            let py = (gy as i32 - dy) as usize;
            let curr_row = gy * PAN_GRID_W;
            let prev_row = py * PAN_GRID_W;
            for gx in 18..102 {
                let px = (gx as i32 - dx) as usize;
                let a = curr_luma[curr_row + gx] as i32;
                let b = prev_luma[prev_row + px] as i32;
                sad += (a - b).unsigned_abs() as u64;
            }
        }
        sad
    };

    let zero_sad = sad_at(0, 0);
    let mut best_sad = zero_sad;
    let mut best_dx = 0i32;
    let mut best_dy = 0i32;

    // Coarse-to-fine search cuts SAD work ~3.4x with identical peak precision.
    for dy in (-6..=6).step_by(2) {
        for dx in (-18..=18).step_by(2) {
            if dx == 0 && dy == 0 {
                continue;
            }
            let s = sad_at(dx, dy);
            if s < best_sad {
                best_sad = s;
                best_dx = dx;
                best_dy = dy;
            }
        }
    }
    let cdx = best_dx;
    let cdy = best_dy;
    for dy in (cdy - 1).max(-6)..=(cdy + 1).min(6) {
        for dx in (cdx - 1).max(-18)..=(cdx + 1).min(18) {
            if dx == cdx && dy == cdy {
                continue;
            }
            let s = sad_at(dx, dy);
            if s < best_sad {
                best_sad = s;
                best_dx = dx;
                best_dy = dy;
            }
        }
    }

    // Deadband prevents spurious pan jitter on tripod/static cameras
    if (best_dx == 0 && best_dy == 0) || zero_sad * 100 <= best_sad * 104 {
        return (0.0, 0.0);
    }

    let parabolic_offset = |s_minus: u64, s_center: u64, s_plus: u64| -> f32 {
        let denom = 2.0 * ((s_minus as f32) - 2.0 * (s_center as f32) + (s_plus as f32));
        if denom.abs() < 1e-3 {
            0.0
        } else {
            (((s_minus as f32) - (s_plus as f32)) / denom).clamp(-0.5, 0.5)
        }
    };

    let sub_dx = if best_dx > -18 && best_dx < 18 {
        parabolic_offset(
            sad_at(best_dx - 1, best_dy),
            best_sad,
            sad_at(best_dx + 1, best_dy),
        )
    } else {
        0.0
    };
    let sub_dy = if best_dy > -6 && best_dy < 6 {
        parabolic_offset(
            sad_at(best_dx, best_dy - 1),
            best_sad,
            sad_at(best_dx, best_dy + 1),
        )
    } else {
        0.0
    };

    (
        (best_dx as f32 + sub_dx) / PAN_GRID_W as f32,
        (best_dy as f32 + sub_dy) / PAN_GRID_H as f32,
    )
}

const SPATIAL_W: usize = 16;
const SPATIAL_H: usize = 24;
const SPATIAL_LEN: usize = SPATIAL_W * SPATIAL_H;

#[derive(Clone)]
struct SpatialPatchTemplate {
    r: [f32; SPATIAL_LEN],
    g: [f32; SPATIAL_LEN],
    b: [f32; SPATIAL_LEN],
    r_std: f32,
    g_std: f32,
    b_std: f32,
}

fn sample_spatial_channels(
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    obj: &DetectedObject,
) -> ([f32; SPATIAL_LEN], [f32; SPATIAL_LEN], [f32; SPATIAL_LEN]) {
    let mut r = [0.0f32; SPATIAL_LEN];
    let mut g = [0.0f32; SPATIAL_LEN];
    let mut b = [0.0f32; SPATIAL_LEN];
    if frame_w == 0 || frame_h == 0 || rgb.len() < 3 {
        return (r, g, b);
    }

    let fw = frame_w as f32;
    let fh = frame_h as f32;
    let x0 = (obj.x + obj.w * 0.10) * fw;
    let span_w = (obj.w * 0.80 * fw).max(2.0);
    let y0 = (obj.y + obj.h * 0.05) * fh;
    let span_h = (obj.h * 0.87 * fh).max(2.0);

    let mut k = 0usize;
    for sy_i in 0..SPATIAL_H {
        let fy = (sy_i as f32 + 0.5) / (SPATIAL_H as f32);
        let py = (y0 + fy * span_h).floor().clamp(0.0, fh - 1.0) as u32;
        for sx_i in 0..SPATIAL_W {
            let fx = (sx_i as f32 + 0.5) / (SPATIAL_W as f32);
            let px = (x0 + fx * span_w).floor().clamp(0.0, fw - 1.0) as u32;
            let idx = ((py * frame_w + px) * 3) as usize;
            if idx + 2 < rgb.len() {
                r[k] = rgb[idx] as f32;
                g[k] = rgb[idx + 1] as f32;
                b[k] = rgb[idx + 2] as f32;
            }
            k += 1;
        }
    }
    (r, g, b)
}

fn zero_mean_and_std(arr: &mut [f32; SPATIAL_LEN]) -> f32 {
    let sum: f32 = arr.iter().sum();
    let mean = sum / (SPATIAL_LEN as f32);
    let mut var = 0.0f32;
    for v in arr.iter_mut() {
        *v -= mean;
        var += (*v) * (*v);
    }
    var.sqrt()
}

fn extract_spatial_template(
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    obj: &DetectedObject,
) -> SpatialPatchTemplate {
    let (mut r, mut g, mut b) = sample_spatial_channels(rgb, frame_w, frame_h, obj);
    let r_std = zero_mean_and_std(&mut r);
    let g_std = zero_mean_and_std(&mut g);
    let b_std = zero_mean_and_std(&mut b);
    SpatialPatchTemplate {
        r,
        g,
        b,
        r_std,
        g_std,
        b_std,
    }
}

fn channel_ncc(cand: &mut [f32; SPATIAL_LEN], tmpl: &[f32; SPATIAL_LEN], tmpl_std: f32) -> f32 {
    if tmpl_std <= 1e-4 {
        return 0.0;
    }
    let cand_std = zero_mean_and_std(cand);
    if cand_std <= 1e-4 {
        return 0.0;
    }
    let mut dot = 0.0f32;
    for i in 0..SPATIAL_LEN {
        dot += cand[i] * tmpl[i];
    }
    (dot / (cand_std * tmpl_std)).clamp(0.0, 1.0)
}

fn compute_spatial_ncc(
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    obj: &DetectedObject,
    tmpl: &SpatialPatchTemplate,
) -> f32 {
    let (mut cr, mut cg, mut cb) = sample_spatial_channels(rgb, frame_w, frame_h, obj);
    let nr = channel_ncc(&mut cr, &tmpl.r, tmpl.r_std);
    let ng = channel_ncc(&mut cg, &tmpl.g, tmpl.g_std);
    let nb = channel_ncc(&mut cb, &tmpl.b, tmpl.b_std);
    ((nr + ng + nb) / 3.0).clamp(0.0, 1.0)
}

#[derive(Clone, Debug)]
struct Kalman2D {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    px_pos: f32,
    px_vel: f32,
    px_cov: f32,
    py_pos: f32,
    py_vel: f32,
    py_cov: f32,
}

impl Kalman2D {
    fn new(x: f32, y: f32) -> Self {
        Self {
            x,
            y,
            vx: 0.0,
            vy: 0.0,
            px_pos: 0.001,
            px_vel: 0.004,
            px_cov: 0.0,
            py_pos: 0.001,
            py_vel: 0.004,
            py_cov: 0.0,
        }
    }

    fn predict_axis(
        pos: &mut f32,
        vel: &mut f32,
        p_pos: &mut f32,
        p_vel: &mut f32,
        p_cov: &mut f32,
        cam_delta: f32,
        damp: f32,
    ) {
        *pos += cam_delta + *vel;
        *vel *= damp;
        let q_pos = 0.00022;
        let q_vel = 0.0009;
        let np_pos = *p_pos + 2.0 * *p_cov + *p_vel + q_pos;
        let np_cov = (*p_cov + *p_vel) * damp;
        let np_vel = *p_vel * damp * damp + q_vel;
        *p_pos = np_pos;
        *p_cov = np_cov;
        *p_vel = np_vel;
    }

    fn update_axis(
        pos: &mut f32,
        vel: &mut f32,
        p_pos: &mut f32,
        p_vel: &mut f32,
        p_cov: &mut f32,
        meas: f32,
        r_meas: f32,
        vel_limit: f32,
    ) {
        let s = (*p_pos + r_meas).max(1e-6);
        let k_pos = *p_pos / s;
        let k_vel = *p_cov / s;
        let innov = meas - *pos;
        *pos += k_pos * innov;
        *vel = (*vel + k_vel * innov).clamp(-vel_limit, vel_limit);
        let old_p_pos = *p_pos;
        let old_p_cov = *p_cov;
        *p_pos = ((1.0 - k_pos) * old_p_pos).max(1e-6);
        *p_cov = (1.0 - k_pos) * old_p_cov;
        *p_vel = (*p_vel - k_vel * old_p_cov).max(1e-6);
    }

    fn predict(&mut self, cam_dx: f32, cam_dy: f32, missed: usize) {
        let damp = if missed >= 4 {
            0.55
        } else if missed > 0 {
            0.85
        } else {
            1.0
        };
        Self::predict_axis(
            &mut self.x,
            &mut self.vx,
            &mut self.px_pos,
            &mut self.px_vel,
            &mut self.px_cov,
            cam_dx,
            damp,
        );
        Self::predict_axis(
            &mut self.y,
            &mut self.vy,
            &mut self.py_pos,
            &mut self.py_vel,
            &mut self.py_cov,
            cam_dy,
            damp,
        );
    }

    fn update(&mut self, meas_x: f32, meas_y: f32, r_meas: f32, vel_limit: f32) {
        Self::update_axis(
            &mut self.x,
            &mut self.vx,
            &mut self.px_pos,
            &mut self.px_vel,
            &mut self.px_cov,
            meas_x,
            r_meas,
            vel_limit,
        );
        Self::update_axis(
            &mut self.y,
            &mut self.vy,
            &mut self.py_pos,
            &mut self.py_vel,
            &mut self.py_cov,
            meas_y,
            r_meas,
            vel_limit,
        );
    }
}

const MAX_APPEARANCE_BANK: usize = 4;

#[derive(Clone)]
struct PlayerSignature {
    anchor_upper: [f32; 64],
    anchor_lower: [f32; 64],
    anchor_head: [f32; 64],
    anchor_shoes: [f32; 64],
    anchor_chroma: [f32; 2],
    anchor_spatial: SpatialPatchTemplate,
    running_upper: [f32; 64],
    running_lower: [f32; 64],
    running_head: [f32; 64],
    running_shoes: [f32; 64],
    running_chroma: [f32; 2],
    running_spatial: SpatialPatchTemplate,
    bank: Vec<SpatialPatchTemplate>,
}

fn build_player_signature(
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    obj: &DetectedObject,
) -> PlayerSignature {
    let upper = extract_torso_hist64(rgb, frame_w, frame_h, obj);
    let lower = extract_lower_hist64(rgb, frame_w, frame_h, obj);
    let head = extract_head_hist64(rgb, frame_w, frame_h, obj);
    let shoes = extract_shoes_hist64(rgb, frame_w, frame_h, obj);
    let chroma = extract_torso_fg_chroma(rgb, frame_w, frame_h, obj);
    let spatial = extract_spatial_template(rgb, frame_w, frame_h, obj);
    PlayerSignature {
        anchor_upper: upper,
        anchor_lower: lower,
        anchor_head: head,
        anchor_shoes: shoes,
        anchor_chroma: chroma,
        anchor_spatial: spatial.clone(),
        running_upper: upper,
        running_lower: lower,
        running_head: head,
        running_shoes: shoes,
        running_chroma: chroma,
        running_spatial: spatial.clone(),
        bank: vec![spatial],
    }
}

fn template_ncc(a: &SpatialPatchTemplate, b: &SpatialPatchTemplate) -> f32 {
    let mut cr = a.r;
    let mut cg = a.g;
    let mut cb = a.b;
    let nr = channel_ncc(&mut cr, &b.r, b.r_std);
    let ng = channel_ncc(&mut cg, &b.g, b.g_std);
    let nb = channel_ncc(&mut cb, &b.b, b.b_std);
    ((nr + ng + nb) / 3.0).clamp(0.0, 1.0)
}

fn maybe_push_appearance_bank(bank: &mut Vec<SpatialPatchTemplate>, fresh: &SpatialPatchTemplate) {
    if bank.len() >= MAX_APPEARANCE_BANK {
        return;
    }
    let max_sim = bank
        .iter()
        .map(|existing| template_ncc(fresh, existing))
        .fold(0.0f32, f32::max);
    if max_sim < 0.72 {
        bank.push(fresh.clone());
    }
}

fn blend_spatial_template(
    running: &mut SpatialPatchTemplate,
    fresh: &SpatialPatchTemplate,
    rate: f32,
) {
    let keep = 1.0 - rate;
    for i in 0..SPATIAL_LEN {
        running.r[i] = running.r[i] * keep + fresh.r[i] * rate;
        running.g[i] = running.g[i] * keep + fresh.g[i] * rate;
        running.b[i] = running.b[i] * keep + fresh.b[i] * rate;
    }
    running.r_std = zero_mean_and_std(&mut running.r);
    running.g_std = zero_mean_and_std(&mut running.g);
    running.b_std = zero_mean_and_std(&mut running.b);
}

fn score_appearance(
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    det: &DetectedObject,
    sig: &PlayerSignature,
) -> (f32, f32) {
    let det_upper = extract_torso_hist64(rgb, frame_w, frame_h, det);
    let det_lower = extract_lower_hist64(rgb, frame_w, frame_h, det);
    let det_head = extract_head_hist64(rgb, frame_w, frame_h, det);
    let det_shoes = extract_shoes_hist64(rgb, frame_w, frame_h, det);
    let upper_sim = 0.6 * bhattacharyya_sim(&sig.anchor_upper, &det_upper)
        + 0.4 * bhattacharyya_sim(&sig.running_upper, &det_upper);
    let lower_sim = 0.6 * bhattacharyya_sim(&sig.anchor_lower, &det_lower)
        + 0.4 * bhattacharyya_sim(&sig.running_lower, &det_lower);
    let head_sim = 0.6 * bhattacharyya_sim(&sig.anchor_head, &det_head)
        + 0.4 * bhattacharyya_sim(&sig.running_head, &det_head);
    let shoes_sim = 0.6 * bhattacharyya_sim(&sig.anchor_shoes, &det_shoes)
        + 0.4 * bhattacharyya_sim(&sig.running_shoes, &det_shoes);
    let hist_sim = (0.50 * upper_sim + 0.25 * lower_sim + 0.13 * head_sim + 0.12 * shoes_sim)
        .clamp(0.0, 1.0);
    let det_chroma = extract_torso_fg_chroma(rgb, frame_w, frame_h, det);
    let d_anchor = ((det_chroma[0] - sig.anchor_chroma[0]).powi(2)
        + (det_chroma[1] - sig.anchor_chroma[1]).powi(2))
    .sqrt();
    let d_running = ((det_chroma[0] - sig.running_chroma[0]).powi(2)
        + (det_chroma[1] - sig.running_chroma[1]).powi(2))
    .sqrt();
    let d_eff = 0.65 * d_anchor + 0.35 * d_running;
    // Soft chroma penalty so motion blur / turns stay locked while cross-team is handled by 2-team scoring.
    let chroma_sim = (1.0 - (d_eff - 14.0).max(0.0) / 48.0).clamp(0.0, 1.0);
    let color_sim = hist_sim.min(chroma_sim + 0.12).clamp(0.0, 1.0);
    let ncc_anchor = compute_spatial_ncc(rgb, frame_w, frame_h, det, &sig.anchor_spatial);
    let ncc_running = compute_spatial_ncc(rgb, frame_w, frame_h, det, &sig.running_spatial);
    let best_bank = sig
        .bank
        .iter()
        .map(|t| compute_spatial_ncc(rgb, frame_w, frame_h, det, t))
        .fold(0.0f32, f32::max);
    let spatial_sim = (0.35 * ncc_anchor + 0.65 * ncc_running)
        .max(0.85 * best_bank)
        .clamp(0.0, 1.0);
    (color_sim, spatial_sim)
}

fn detect_in_local_roi(
    session: &mut Session,
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    in_w: u32,
    in_h: u32,
    pred_box: &DetectedObject,
) -> Result<Vec<DetectedObject>, String> {
    detect_in_local_roi_scaled(session, rgb, frame_w, frame_h, in_w, in_h, pred_box, 1.0)
}

fn detect_in_local_roi_scaled(
    session: &mut Session,
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    in_w: u32,
    in_h: u32,
    pred_box: &DetectedObject,
    expand: f32,
) -> Result<Vec<DetectedObject>, String> {
    let cx = pred_box.x + pred_box.w * 0.5;
    let cy = pred_box.y + pred_box.h * 0.5;
    let roi_w = (pred_box.w * 4.5 * expand).clamp(0.24, 0.85);
    let roi_h = (pred_box.h * 3.2 * expand).clamp(0.32, 0.92);

    let rx0 = (cx - roi_w * 0.5).clamp(0.0, (1.0 - roi_w).max(0.0));
    let ry0 = (cy - roi_h * 0.5).clamp(0.0, (1.0 - roi_h).max(0.0));
    let rx1 = (rx0 + roi_w).min(1.0);
    let ry1 = (ry0 + roi_h).min(1.0);

    let px0 = (rx0 * frame_w as f32).floor().max(0.0) as u32;
    let py0 = (ry0 * frame_h as f32).floor().max(0.0) as u32;
    let px1 = (rx1 * frame_w as f32).ceil().min(frame_w as f32) as u32;
    let py1 = (ry1 * frame_h as f32).ceil().min(frame_h as f32) as u32;

    let crop_w = px1.saturating_sub(px0);
    let crop_h = py1.saturating_sub(py0);
    if crop_w < 16 || crop_h < 16 {
        return Ok(Vec::new());
    }

    let mut crop_rgb = vec![0u8; (crop_w * crop_h * 3) as usize];
    for row in 0..crop_h {
        let src_start = (((py0 + row) * frame_w + px0) * 3) as usize;
        let src_end = src_start + (crop_w * 3) as usize;
        let dst_start = (row * crop_w * 3) as usize;
        if src_end <= rgb.len() {
            crop_rgb[dst_start..dst_start + (crop_w * 3) as usize]
                .copy_from_slice(&rgb[src_start..src_end]);
        }
    }

    let crop_dets =
        detect_rgb_frame_with_thresh(session, &crop_rgb, crop_w, crop_h, in_w, in_h, 0.22, 0.99)?;

    let scale_w = (crop_w as f32) / (frame_w as f32);
    let scale_h = (crop_h as f32) / (frame_h as f32);
    let off_x = (px0 as f32) / (frame_w as f32);
    let off_y = (py0 as f32) / (frame_h as f32);

    Ok(crop_dets
        .into_iter()
        .filter(|d| d.class_id == 0)
        .map(|d| {
            let x = (off_x + d.x * scale_w).clamp(0.0, 1.0);
            let y = (off_y + d.y * scale_h).clamp(0.0, 1.0);
            let w = (d.w * scale_w).clamp(0.0, 1.0 - x);
            let h = (d.h * scale_h).clamp(0.0, 1.0 - y);
            DetectedObject {
                x,
                y,
                w,
                h,
                foot_x: (x + w * 0.5).clamp(0.0, 1.0),
                foot_y: (y + h).clamp(0.0, 1.0),
                confidence: d.confidence,
                class_id: 0,
                label: d.label,
            }
        })
        .collect())
}

fn local_spatial_ncc_fallback_search(
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    pred_box: &DetectedObject,
    sig: &PlayerSignature,
    search_rad: f32,
) -> Option<(DetectedObject, f32)> {
    if frame_w < 16 || frame_h < 16 {
        return None;
    }
    let fw = frame_w as f32;
    let fh = frame_h as f32;

    let box_w_px = (pred_box.w * fw).round().max(6.0) as i32;
    let box_h_px = (pred_box.h * fh).round().max(10.0) as i32;
    let base_x = (pred_box.x * fw).round() as i32;
    let base_y = (pred_box.y * fh).round() as i32;

    let rad_x = (search_rad * fw).round().max(4.0) as i32;
    let rad_y = (search_rad * fh).round().max(4.0) as i32;

    let min_x = (base_x - rad_x).max(0);
    let max_x = (base_x + rad_x).min(frame_w as i32 - box_w_px);
    let min_y = (base_y - rad_y).max(0);
    let max_y = (base_y + rad_y).min(frame_h as i32 - box_h_px);
    if max_x < min_x || max_y < min_y {
        return None;
    }

    let coarse_step = ((frame_w / 240) as i32).clamp(2, 4);
    let mut best_obj = f32::NEG_INFINITY;
    let mut best_spatial = 0.0f32;
    let mut best_upper = 0.0f32;
    let mut best_cx = base_x.clamp(min_x, max_x);
    let mut best_cy = base_y.clamp(min_y, max_y);

    let eval_pos = |sx: i32, sy: i32| -> (f32, f32, f32) {
        let cand = DetectedObject {
            x: sx as f32 / fw,
            y: sy as f32 / fh,
            w: pred_box.w,
            h: pred_box.h,
            foot_x: ((sx as f32 / fw) + pred_box.w * 0.5).clamp(0.0, 1.0),
            foot_y: ((sy as f32 / fh) + pred_box.h).clamp(0.0, 1.0),
            confidence: pred_box.confidence,
            class_id: 0,
            label: pred_box.label.clone(),
        };
        let sp_anchor = compute_spatial_ncc(rgb, frame_w, frame_h, &cand, &sig.anchor_spatial);
        let sp_running = compute_spatial_ncc(rgb, frame_w, frame_h, &cand, &sig.running_spatial);
        let spatial_sim = (0.35 * sp_anchor + 0.65 * sp_running).clamp(0.0, 1.0);
        let det_upper = extract_torso_hist64(rgb, frame_w, frame_h, &cand);
        let upper_sim = 0.6 * bhattacharyya_sim(&sig.anchor_upper, &det_upper)
            + 0.4 * bhattacharyya_sim(&sig.running_upper, &det_upper);
        let dist_norm =
            (((sx - base_x) as f32 / fw).powi(2) + ((sy - base_y) as f32 / fh).powi(2)).sqrt();
        let obj = 0.55 * spatial_sim + 0.35 * upper_sim - 1.2 * dist_norm;
        (obj, spatial_sim, upper_sim)
    };

    let mut sy = min_y;
    while sy <= max_y {
        let mut sx = min_x;
        while sx <= max_x {
            let (obj, sp, up) = eval_pos(sx, sy);
            if obj > best_obj {
                best_obj = obj;
                best_spatial = sp;
                best_upper = up;
                best_cx = sx;
                best_cy = sy;
            }
            sx += coarse_step;
        }
        sy += coarse_step;
    }

    let f_min_x = (best_cx - 3).max(min_x);
    let f_max_x = (best_cx + 3).min(max_x);
    let f_min_y = (best_cy - 3).max(min_y);
    let f_max_y = (best_cy + 3).min(max_y);
    for sy in f_min_y..=f_max_y {
        for sx in f_min_x..=f_max_x {
            let (obj, sp, up) = eval_pos(sx, sy);
            if obj > best_obj {
                best_obj = obj;
                best_spatial = sp;
                best_upper = up;
                best_cx = sx;
                best_cy = sy;
            }
        }
    }

    if best_spatial < 0.48 || best_upper < 0.62 {
        return None;
    }

    let dx = (best_cx - base_x) as f32 / fw;
    let dy = (best_cy - base_y) as f32 / fh;
    Some((
        shift_box(pred_box, dx, dy),
        (0.55 * best_spatial + 0.45 * best_upper).clamp(0.0, 1.0),
    ))
}

fn bhattacharyya_sim(h1: &[f32; 64], h2: &[f32; 64]) -> f32 {
    let mut s = 0.0f32;
    for i in 0..64 {
        s += (h1[i] * h2[i]).sqrt();
    }
    s.clamp(0.0, 1.0)
}

fn shift_box(b: &DetectedObject, dx: f32, dy: f32) -> DetectedObject {
    let x = (b.x + dx).clamp(0.0, (1.0 - b.w).max(0.0));
    let y = (b.y + dy).clamp(0.0, (1.0 - b.h).max(0.0));
    DetectedObject {
        x,
        y,
        w: b.w,
        h: b.h,
        foot_x: (x + b.w * 0.5).clamp(0.0, 1.0),
        foot_y: (y + b.h).clamp(0.0, 1.0),
        confidence: b.confidence,
        class_id: b.class_id,
        label: b.label.clone(),
    }
}

fn box_anchor_point(obj: &DetectedObject, anchor_mode: &str) -> (f64, f64) {
    if anchor_mode == "center" {
        (
            (obj.x + obj.w * 0.5).clamp(0.0, 1.0) as f64,
            (obj.y + obj.h * 0.45).clamp(0.0, 1.0) as f64,
        )
    } else {
        (obj.foot_x as f64, obj.foot_y as f64)
    }
}

struct ActiveTrack {
    id: usize,
    class_id: i32,
    last_box: DetectedObject,
    vx: f32,
    vy: f32,
    missed_frames: usize,
    torso_colors: Vec<[f32; 3]>,
    torso_hist: [f32; 64],
    keyframes: Vec<TrackingKeyframeDto>,
}

fn box_iou_norm(a: &DetectedObject, b: &DetectedObject) -> f32 {
    let ix1 = a.x.max(b.x);
    let iy1 = a.y.max(b.y);
    let ix2 = (a.x + a.w).min(b.x + b.w);
    let iy2 = (a.y + a.h).min(b.y + b.h);
    let inter = (ix2 - ix1).max(0.0) * (iy2 - iy1).max(0.0);
    let union = a.w * a.h + b.w * b.h - inter;
    if union <= 1e-6 { 0.0 } else { inter / union }
}

fn split_teams_2means(colors: &[[f32; 3]]) -> Vec<usize> {
    if colors.len() <= 1 {
        return vec![0; colors.len()];
    }

    // Pick furthest pair as initial centroids
    let mut c0 = colors[0];
    let mut c1 = colors[colors.len() - 1];
    let mut max_d = -1.0f32;
    for i in 0..colors.len() {
        for j in (i + 1)..colors.len() {
            let d = (colors[i][0] - colors[j][0]).powi(2)
                + (colors[i][1] - colors[j][1]).powi(2)
                + (colors[i][2] - colors[j][2]).powi(2);
            if d > max_d {
                max_d = d;
                c0 = colors[i];
                c1 = colors[j];
            }
        }
    }

    let mut assign = vec![0usize; colors.len()];
    for _ in 0..8 {
        let mut sum0 = [0.0f32; 3];
        let mut cnt0 = 0.0f32;
        let mut sum1 = [0.0f32; 3];
        let mut cnt1 = 0.0f32;

        for (idx, col) in colors.iter().enumerate() {
            let d0 = (col[0] - c0[0]).powi(2) + (col[1] - c0[1]).powi(2) + (col[2] - c0[2]).powi(2);
            let d1 = (col[0] - c1[0]).powi(2) + (col[1] - c1[1]).powi(2) + (col[2] - c1[2]).powi(2);
            if d0 <= d1 {
                assign[idx] = 0;
                sum0[0] += col[0];
                sum0[1] += col[1];
                sum0[2] += col[2];
                cnt0 += 1.0;
            } else {
                assign[idx] = 1;
                sum1[0] += col[0];
                sum1[1] += col[1];
                sum1[2] += col[2];
                cnt1 += 1.0;
            }
        }
        if cnt0 > 0.0 {
            c0 = [sum0[0] / cnt0, sum0[1] / cnt0, sum0[2] / cnt0];
        }
        if cnt1 > 0.0 {
            c1 = [sum1[0] / cnt1, sum1[1] / cnt1, sum1[2] / cnt1];
        }
    }
    assign
}

fn chroma_dist2(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn split_chroma_2means(chromas: &[[f32; 2]]) -> Option<([f32; 2], [f32; 2])> {
    if chromas.len() < 4 {
        return None;
    }
    let mut c0 = chromas[0];
    let mut c1 = chromas[chromas.len() - 1];
    let mut max_d = -1.0f32;
    for i in 0..chromas.len() {
        for j in (i + 1)..chromas.len() {
            let d = chroma_dist2(chromas[i], chromas[j]);
            if d > max_d {
                max_d = d;
                c0 = chromas[i];
                c1 = chromas[j];
            }
        }
    }
    if max_d < 18.0 {
        return None;
    }
    let mut n0 = 0usize;
    let mut n1 = 0usize;
    for _ in 0..6 {
        let mut s0 = [0.0f32; 2];
        let mut s1 = [0.0f32; 2];
        n0 = 0;
        n1 = 0;
        for &ch in chromas {
            if chroma_dist2(ch, c0) <= chroma_dist2(ch, c1) {
                s0[0] += ch[0];
                s0[1] += ch[1];
                n0 += 1;
            } else {
                s1[0] += ch[0];
                s1[1] += ch[1];
                n1 += 1;
            }
        }
        if n0 > 0 {
            c0 = [s0[0] / n0 as f32, s0[1] / n0 as f32];
        }
        if n1 > 0 {
            c1 = [s1[0] / n1 as f32, s1[1] / n1 as f32];
        }
    }
    if n0 >= 2 && n1 >= 2 && chroma_dist2(c0, c1) >= 18.0 {
        Some((c0, c1))
    } else {
        None
    }
}

fn classify_team_chroma(ch: [f32; 2], centroids: Option<([f32; 2], [f32; 2])>) -> Option<usize> {
    let (c0, c1) = centroids?;
    let d0 = chroma_dist2(ch, c0);
    let d1 = chroma_dist2(ch, c1);
    if d0 + 4.0 < d1 && d0 < 36.0 {
        Some(0)
    } else if d1 + 4.0 < d0 && d1 < 36.0 {
        Some(1)
    } else {
        None
    }
}

fn is_opposite_team_chroma(
    track_team: Option<usize>,
    det_ch: [f32; 2],
    centroids: Option<([f32; 2], [f32; 2])>,
) -> bool {
    match (track_team, classify_team_chroma(det_ch, centroids)) {
        (Some(t), Some(dt)) => t != dt,
        _ => false,
    }
}

fn is_near_frame_edge(b: &DetectedObject) -> bool {
    b.x < 0.035 || (b.x + b.w) > 0.965 || b.y < 0.05 || (b.y + b.h) > 0.965
}

struct ByteTrackTargetOutput {
    keyframes: Vec<TrackingKeyframeDto>,
    matched_ai: usize,
    fallback_hits: usize,
}

#[allow(clippy::too_many_arguments)]
fn track_targets_all_court_bytetrack(
    session: &mut Session,
    frames: &[(f64, Vec<u8>)],
    luma_grids: &[Vec<u8>],
    anchor_idx: usize,
    frame_w: u32,
    frame_h: u32,
    in_w: u32,
    in_h: u32,
    target_boxes: &[DetectedObject],
    anchor_mode: &str,
    dir_mode: &str,
    expected_gen: Option<u64>,
) -> Result<(Vec<ByteTrackTargetOutput>, usize), String> {
    if target_boxes.is_empty() || frames.is_empty() || anchor_idx >= frames.len() {
        return Ok((Vec::new(), 0));
    }

    #[derive(Clone)]
    struct CourtTrackState {
        is_target: bool,
        target_slot: Option<usize>,
        active: bool,
        init_box: DetectedObject,
        init_sig: PlayerSignature,
        last_box: DetectedObject,
        sig: PlayerSignature,
        team_id: Option<usize>,
        kf2d: Kalman2D,
        missed: usize,
        consec_fallback: usize,
    }

    let anchor_rgb = &frames[anchor_idx].1;
    let mut init_tracks: Vec<CourtTrackState> = Vec::new();
    for (slot, tb) in target_boxes.iter().enumerate() {
        let sig = build_player_signature(anchor_rgb, frame_w, frame_h, tb);
        init_tracks.push(CourtTrackState {
            is_target: true,
            target_slot: Some(slot),
            active: true,
            init_box: tb.clone(),
            init_sig: sig.clone(),
            last_box: tb.clone(),
            sig,
            team_id: None,
            kf2d: Kalman2D::new(tb.foot_x, tb.foot_y),
            missed: 0,
            consec_fallback: 0,
        });
    }

    // Seed all other on-court players so crossing opponents keep distinct active tracks.
    let seed_dets = detect_rgb_frame_with_thresh(
        session, anchor_rgb, frame_w, frame_h, in_w, in_h, 0.22, 0.99,
    )
    .unwrap_or_default();
    let mut peer_count = 0usize;
    for d in seed_dets {
        if peer_count >= 14 {
            break;
        }
        if d.class_id != 0 || d.confidence < 0.35 {
            continue;
        }
        if init_tracks.iter().any(|t| box_iou_norm(&t.init_box, &d) >= 0.35) {
            continue;
        }
        let sig = build_player_signature(anchor_rgb, frame_w, frame_h, &d);
        init_tracks.push(CourtTrackState {
            is_target: false,
            target_slot: None,
            active: true,
            init_box: d.clone(),
            init_sig: sig.clone(),
            last_box: d.clone(),
            sig,
            team_id: None,
            kf2d: Kalman2D::new(d.foot_x, d.foot_y),
            missed: 0,
            consec_fallback: 0,
        });
        peer_count += 1;
    }

    let initial_chromas: Vec<[f32; 2]> = init_tracks.iter().map(|t| t.init_sig.anchor_chroma).collect();
    let team_centroids = split_chroma_2means(&initial_chromas);
    for st in &mut init_tracks {
        st.team_id = classify_team_chroma(st.init_sig.anchor_chroma, team_centroids);
    }

    let n_targets = target_boxes.len();
    let mut fwd_kfs: Vec<Vec<TrackingKeyframeDto>> = vec![Vec::new(); n_targets];
    let mut bwd_kfs: Vec<Vec<TrackingKeyframeDto>> = vec![Vec::new(); n_targets];
    let mut matched_ai: Vec<usize> = vec![1; n_targets];
    let mut fallback_hits: Vec<usize> = vec![0; n_targets];
    let mut cam_pan_frames = 0usize;

    let mut step_direction = |indices: &[usize], is_forward: bool| -> Result<(), String> {
        if indices.is_empty() {
            return Ok(());
        }
        let mut tracks = init_tracks.clone();
        let mut prev_idx = anchor_idx;

        for &idx in indices {
            if let Some(g) = expected_gen {
                if is_ai_tracking_cancelled(g) {
                    return Err("Pelacakan AI dibatalkan.".to_string());
                }
            }
            let (t, rgb) = &frames[idx];
            let (cam_dx, cam_dy) = estimate_camera_pan(&luma_grids[prev_idx], &luma_grids[idx]);
            if cam_dx.abs() > 1e-4 || cam_dy.abs() > 1e-4 {
                cam_pan_frames += 1;
            }
            prev_idx = idx;

            let mut pred_boxes: Vec<DetectedObject> = Vec::with_capacity(tracks.len());
            for st in &mut tracks {
                if !st.active {
                    pred_boxes.push(st.last_box.clone());
                    continue;
                }
                if st.is_target && st.missed >= 4 && is_near_frame_edge(&st.last_box) {
                    st.kf2d.vx = 0.0;
                    st.kf2d.vy = 0.0;
                    pred_boxes.push(st.last_box.clone());
                } else {
                    st.kf2d.predict(cam_dx, cam_dy, st.missed);
                    pred_boxes.push(shift_box(
                        &st.last_box,
                        st.kf2d.x - st.last_box.foot_x,
                        st.kf2d.y - st.last_box.foot_y,
                    ));
                }
            }

            let mut dets: Vec<DetectedObject> = detect_rgb_frame_with_thresh(
                session, rgb, frame_w, frame_h, in_w, in_h, 0.18, 0.99,
            )?
            .into_iter()
            .filter(|d| d.class_id == 0)
            .collect();

            // Local-ROI rescue when a target has no nearby high-conf full-frame detection.
            for (ti, st) in tracks.iter().enumerate() {
                if !st.is_target || !st.active || st.missed >= 3 {
                    continue;
                }
                let pb = &pred_boxes[ti];
                let has_near_hi = dets.iter().any(|d| {
                    d.confidence >= 0.40
                        && ((d.foot_x - pb.foot_x).powi(2) + (d.foot_y - pb.foot_y).powi(2)).sqrt()
                            <= 0.10
                });
                if !has_near_hi {
                    let roi_exp = 1.0 + 0.18 * (st.missed.min(4) as f32);
                    let extra = detect_in_local_roi_scaled(
                        session, rgb, frame_w, frame_h, in_w, in_h, pb, roi_exp,
                    )?;
                    for e in extra {
                        if !dets.iter().any(|d| box_iou_norm(d, &e) > 0.55) {
                            dets.push(e);
                        }
                    }
                }
            }

            let mut high_idxs = Vec::new();
            let mut low_idxs = Vec::new();
            for (di, d) in dets.iter().enumerate() {
                if d.confidence >= 0.40 {
                    high_idxs.push(di);
                } else {
                    low_idxs.push(di);
                }
            }

            // Precompute appearance/chroma once per (track, det) only when inside gate.
            struct EvalInfo {
                ti: usize,
                di: usize,
                color_sim: f32,
                spatial_sim: f32,
                dist: f32,
                opp_team: bool,
                det_ch: [f32; 2],
            }

            let mut matched_ti = vec![false; tracks.len()];
            let mut matched_di = vec![false; dets.len()];
            let mut matched_boxes: Vec<DetectedObject> = Vec::new();

            // Stage 1: ByteTrack high-confidence exclusive association across ALL players.
            let mut s1_evals: Vec<EvalInfo> = Vec::new();
            let mut s1_cands: Vec<(usize, usize, f32)> = Vec::new();
            for (ti, st) in tracks.iter().enumerate() {
                if !st.active {
                    continue;
                }
                let pb = &pred_boxes[ti];
                let edge_wait = st.is_target && st.missed >= 4 && is_near_frame_edge(&st.last_box);
                let max_gate = if edge_wait {
                    0.28
                } else if st.missed >= 3 {
                    (0.09 + 0.015 * st.missed as f32).min(0.24)
                } else {
                    (0.08 + 0.015 * st.missed as f32).min(0.18)
                };
                for &di in &high_idxs {
                    let det = &dets[di];
                    let dist = ((det.foot_x - pb.foot_x).powi(2)
                        + (det.foot_y - pb.foot_y).powi(2))
                    .sqrt();
                    if dist > max_gate {
                        continue;
                    }
                    let size_score =
                        (1.0 - (det.h - st.last_box.h).abs() / st.last_box.h.max(0.04))
                            .clamp(0.0, 1.0);
                    if size_score < 0.35 {
                        continue;
                    }
                    let iou_score = box_iou_norm(pb, det);
                    let (color_sim, spatial_sim) = score_appearance(rgb, frame_w, frame_h, det, &st.sig);
                    let det_ch = extract_torso_fg_chroma(rgb, frame_w, frame_h, det);
                    let opp_team = is_opposite_team_chroma(st.team_id, det_ch, team_centroids);

                    if st.is_target && st.missed > 45 {
                        if opp_team || color_sim < 0.65 || spatial_sim < 0.42 {
                            continue;
                        }
                    } else if st.missed >= 3 {
                        if color_sim < 0.50 || spatial_sim < 0.30 || (opp_team && st.is_target) {
                            continue;
                        }
                    } else {
                        if opp_team && st.is_target && color_sim < 0.52 {
                            continue;
                        }
                        if iou_score < 0.25 && color_sim < 0.38 && spatial_sim < 0.28 {
                            continue;
                        }
                    }

                    let dist_score = (1.0 - dist / max_gate).max(0.0);
                    let team_pen = if opp_team { 0.28 } else { 0.0 };
                    let score = 0.28 * dist_score
                        + 0.24 * iou_score
                        + 0.24 * spatial_sim
                        + 0.18 * color_sim
                        + 0.06 * size_score
                        - team_pen;
                    let min_score = if st.missed >= 3 { 0.48 } else { 0.38 };
                    if score >= min_score {
                        s1_evals.push(EvalInfo {
                            ti,
                            di,
                            color_sim,
                            spatial_sim,
                            dist,
                            opp_team,
                            det_ch,
                        });
                        s1_cands.push((ti, di, score));
                    }
                }
            }

            for (ti, di) in assign_exclusive_pairs(&mut s1_cands) {
                let Some(ev) = s1_evals.iter().find(|e| e.ti == ti && e.di == di) else {
                    continue;
                };
                let st = &mut tracks[ti];
                let mut det = dets[di].clone();
                st.kf2d.update(det.foot_x, det.foot_y, 0.00018, 0.085);
                let sw = (0.65 * st.last_box.w + 0.35 * det.w).clamp(0.01, 0.5);
                let sh = (0.65 * st.last_box.h + 0.35 * det.h).clamp(0.02, 0.8);
                det.w = sw;
                det.h = sh;
                det.x = (det.foot_x - sw * 0.5).clamp(0.0, (1.0 - sw).max(0.0));
                det.y = (det.foot_y - sh).clamp(0.0, (1.0 - sh).max(0.0));
                st.last_box = det.clone();
                st.missed = 0;
                st.consec_fallback = 0;

                if !ev.opp_team && ev.color_sim >= 0.65 && ev.spatial_sim >= 0.38 && ev.dist < 0.05 {
                    let up = extract_torso_hist64(rgb, frame_w, frame_h, &st.last_box);
                    let lo = extract_lower_hist64(rgb, frame_w, frame_h, &st.last_box);
                    let hd = extract_head_hist64(rgb, frame_w, frame_h, &st.last_box);
                    let sh = extract_shoes_hist64(rgb, frame_w, frame_h, &st.last_box);
                    for b in 0..64 {
                        st.sig.running_upper[b] = st.sig.running_upper[b] * 0.94 + up[b] * 0.06;
                        st.sig.running_lower[b] = st.sig.running_lower[b] * 0.94 + lo[b] * 0.06;
                        st.sig.running_head[b] = st.sig.running_head[b] * 0.94 + hd[b] * 0.06;
                        st.sig.running_shoes[b] = st.sig.running_shoes[b] * 0.94 + sh[b] * 0.06;
                    }
                    st.sig.running_chroma = [
                        st.sig.running_chroma[0] * 0.94 + ev.det_ch[0] * 0.06,
                        st.sig.running_chroma[1] * 0.94 + ev.det_ch[1] * 0.06,
                    ];
                    let fresh_sp = extract_spatial_template(rgb, frame_w, frame_h, &st.last_box);
                    blend_spatial_template(&mut st.sig.running_spatial, &fresh_sp, 0.15);
                    maybe_push_appearance_bank(&mut st.sig.bank, &fresh_sp);
                }

                matched_ti[ti] = true;
                matched_di[di] = true;
                matched_boxes.push(det);
                if let Some(slot) = st.target_slot {
                    matched_ai[slot] += 1;
                    let (ax, ay) = box_anchor_point(&st.last_box, anchor_mode);
                    let kf = TrackingKeyframeDto { time: *t, x: ax, y: ay };
                    if is_forward {
                        fwd_kfs[slot].push(kf);
                    } else {
                        bwd_kfs[slot].push(kf);
                    }
                }
            }

            // Stage 2: ByteTrack low-conf rescue for recently occluded / motion-blurred tracks.
            let mut s2_cands: Vec<(usize, usize, f32)> = Vec::new();
            for (ti, st) in tracks.iter().enumerate() {
                if !st.active || matched_ti[ti] || st.missed > 4 {
                    continue;
                }
                let pb = &pred_boxes[ti];
                for &di in &low_idxs {
                    if matched_di[di] {
                        continue;
                    }
                    let det = &dets[di];
                    let dist = ((det.foot_x - pb.foot_x).powi(2)
                        + (det.foot_y - pb.foot_y).powi(2))
                    .sqrt();
                    if dist > 0.09 {
                        continue;
                    }
                    let iou_score = box_iou_norm(pb, det);
                    if iou_score < 0.15 && dist > 0.045 {
                        continue;
                    }
                    let size_score =
                        (1.0 - (det.h - st.last_box.h).abs() / st.last_box.h.max(0.04))
                            .clamp(0.0, 1.0);
                    if size_score < 0.40 {
                        continue;
                    }
                    let det_ch = extract_torso_fg_chroma(rgb, frame_w, frame_h, det);
                    if is_opposite_team_chroma(st.team_id, det_ch, team_centroids) {
                        continue;
                    }
                    let (color_sim, _) = score_appearance(rgb, frame_w, frame_h, det, &st.sig);
                    let dist_score = (1.0 - dist / 0.09).max(0.0);
                    let score = 0.45 * dist_score + 0.35 * iou_score + 0.20 * color_sim;
                    if score >= 0.36 {
                        s2_cands.push((ti, di, score));
                    }
                }
            }

            for (ti, di) in assign_exclusive_pairs(&mut s2_cands) {
                let st = &mut tracks[ti];
                let mut det = dets[di].clone();
                st.kf2d.update(det.foot_x, det.foot_y, 0.00035, 0.075);
                let sw = (0.70 * st.last_box.w + 0.30 * det.w).clamp(0.01, 0.5);
                let sh = (0.70 * st.last_box.h + 0.30 * det.h).clamp(0.02, 0.8);
                det.w = sw;
                det.h = sh;
                det.x = (det.foot_x - sw * 0.5).clamp(0.0, (1.0 - sw).max(0.0));
                det.y = (det.foot_y - sh).clamp(0.0, (1.0 - sh).max(0.0));
                st.last_box = det.clone();
                st.missed = 0;
                st.consec_fallback = 0;
                matched_ti[ti] = true;
                matched_di[di] = true;
                matched_boxes.push(det);
                if let Some(slot) = st.target_slot {
                    matched_ai[slot] += 1;
                    let (ax, ay) = box_anchor_point(&st.last_box, anchor_mode);
                    let kf = TrackingKeyframeDto { time: *t, x: ax, y: ay };
                    if is_forward {
                        fwd_kfs[slot].push(kf);
                    } else {
                        bwd_kfs[slot].push(kf);
                    }
                }
            }

            // Stage 3: brief NCC fallback for unmatched target tracks only.
            for (ti, st) in tracks.iter_mut().enumerate() {
                if !st.active || !st.is_target || matched_ti[ti] {
                    continue;
                }
                if st.missed <= 2 && st.consec_fallback < 3 {
                    let pb = &pred_boxes[ti];
                    if let Some((fb_box, _)) =
                        local_spatial_ncc_fallback_search(rgb, frame_w, frame_h, pb, &st.sig, 0.045)
                    {
                        if !matched_boxes.iter().any(|mb| box_iou_norm(mb, &fb_box) > 0.30) {
                            st.kf2d.update(fb_box.foot_x, fb_box.foot_y, 0.0006, 0.055);
                            st.last_box = fb_box.clone();
                            st.missed = 0;
                            st.consec_fallback += 1;
                            matched_ti[ti] = true;
                            matched_boxes.push(fb_box);
                            if let Some(slot) = st.target_slot {
                                fallback_hits[slot] += 1;
                                let (ax, ay) = box_anchor_point(&st.last_box, anchor_mode);
                                let kf = TrackingKeyframeDto { time: *t, x: ax, y: ay };
                                if is_forward {
                                    fwd_kfs[slot].push(kf);
                                } else {
                                    bwd_kfs[slot].push(kf);
                                }
                            }
                        }
                    }
                }
            }

            // Update unmatched tracks: retire stale peers, hold targets ready for re-entry.
            for (ti, st) in tracks.iter_mut().enumerate() {
                if !st.active || matched_ti[ti] {
                    continue;
                }
                st.missed += 1;
                if !st.is_target {
                    if st.missed > 15 {
                        st.active = false;
                    } else {
                        st.last_box = pred_boxes[ti].clone();
                    }
                } else if !is_near_frame_edge(&st.last_box) && st.missed <= 45 {
                    st.last_box = pred_boxes[ti].clone();
                } else {
                    st.kf2d.vx = 0.0;
                    st.kf2d.vy = 0.0;
                }
            }

            // Spawn dynamic peer tracks for newly entering high-confidence players.
            let mut active_count = tracks.iter().filter(|s| s.active).count();
            for &di in &high_idxs {
                if active_count >= 16 {
                    break;
                }
                if matched_di[di] || dets[di].confidence < 0.50 {
                    continue;
                }
                let d = &dets[di];
                if tracks.iter().any(|s| s.active && box_iou_norm(&s.last_box, d) > 0.35) {
                    continue;
                }
                let sig = build_player_signature(rgb, frame_w, frame_h, d);
                let team_id = classify_team_chroma(sig.anchor_chroma, team_centroids);
                tracks.push(CourtTrackState {
                    is_target: false,
                    target_slot: None,
                    active: true,
                    init_box: d.clone(),
                    init_sig: sig.clone(),
                    last_box: d.clone(),
                    sig,
                    team_id,
                    kf2d: Kalman2D::new(d.foot_x, d.foot_y),
                    missed: 0,
                    consec_fallback: 0,
                });
                active_count += 1;
            }
        }
        Ok(())
    };

    let fwd_indices: Vec<usize> = ((anchor_idx + 1)..frames.len()).collect();
    step_direction(&fwd_indices, true)?;
    if dir_mode != "forward" {
        let bwd_indices: Vec<usize> = (0..anchor_idx).rev().collect();
        step_direction(&bwd_indices, false)?;
    }

    let anchor_t = frames[anchor_idx].0;
    let mut outputs = Vec::with_capacity(n_targets);
    for slot in 0..n_targets {
        let mut bk = std::mem::take(&mut bwd_kfs[slot]);
        bk.reverse();
        let fk = std::mem::take(&mut fwd_kfs[slot]);
        let (ax0, ay0) = box_anchor_point(&target_boxes[slot], anchor_mode);
        let mut all_kfs = Vec::with_capacity(bk.len() + 1 + fk.len());
        all_kfs.extend(bk);
        all_kfs.push(TrackingKeyframeDto {
            time: anchor_t,
            x: ax0,
            y: ay0,
        });
        all_kfs.extend(fk);
        all_kfs.sort_by(|a, b| {
            a.time
                .partial_cmp(&b.time)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        outputs.push(ByteTrackTargetOutput {
            keyframes: smooth_keyframes_zero_phase(all_kfs, 0.72),
            matched_ai: matched_ai[slot],
            fallback_hits: fallback_hits[slot],
        });
    }

    Ok((outputs, cam_pan_frames))
}

fn smooth_keyframes_zero_phase(
    kfs: Vec<TrackingKeyframeDto>,
    alpha: f64,
) -> Vec<TrackingKeyframeDto> {
    if kfs.len() <= 2 {
        return kfs
            .into_iter()
            .map(|kf| TrackingKeyframeDto {
                time: (kf.time * 1000.0).round() / 1000.0,
                x: kf.x,
                y: kf.y,
            })
            .collect();
    }

    let n = kfs.len();
    let mut fwd_x = vec![0.0f64; n];
    let mut fwd_y = vec![0.0f64; n];
    fwd_x[0] = kfs[0].x;
    fwd_y[0] = kfs[0].y;
    for i in 1..n {
        if (kfs[i].time - kfs[i - 1].time).abs() > 0.25 {
            fwd_x[i] = kfs[i].x;
            fwd_y[i] = kfs[i].y;
        } else {
            fwd_x[i] = fwd_x[i - 1] * (1.0 - alpha) + kfs[i].x * alpha;
            fwd_y[i] = fwd_y[i - 1] * (1.0 - alpha) + kfs[i].y * alpha;
        }
    }

    let mut bwd_x = vec![0.0f64; n];
    let mut bwd_y = vec![0.0f64; n];
    bwd_x[n - 1] = kfs[n - 1].x;
    bwd_y[n - 1] = kfs[n - 1].y;
    for i in (0..(n - 1)).rev() {
        if (kfs[i + 1].time - kfs[i].time).abs() > 0.25 {
            bwd_x[i] = kfs[i].x;
            bwd_y[i] = kfs[i].y;
        } else {
            bwd_x[i] = bwd_x[i + 1] * (1.0 - alpha) + kfs[i].x * alpha;
            bwd_y[i] = bwd_y[i + 1] * (1.0 - alpha) + kfs[i].y * alpha;
        }
    }

    kfs.into_iter()
        .enumerate()
        .map(|(i, kf)| TrackingKeyframeDto {
            time: (kf.time * 1000.0).round() / 1000.0,
            x: (fwd_x[i] + bwd_x[i]) * 0.5,
            y: (fwd_y[i] + bwd_y[i]) * 0.5,
        })
        .collect()
}

fn merge_tiled_detections(
    mut dets: Vec<DetectedObject>,
    iou_thresh: f32,
    contain_thresh: f32,
) -> Vec<DetectedObject> {
    dets.sort_by(|a, b| {
        b.confidence
            .partial_cmp(&a.confidence)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut kept: Vec<DetectedObject> = Vec::new();
    for cand in dets {
        let cand_area = (cand.w * cand.h).max(1e-6);
        let mut suppressed = false;
        for k in &kept {
            if k.class_id != cand.class_id {
                continue;
            }
            let ix1 = k.x.max(cand.x);
            let iy1 = k.y.max(cand.y);
            let ix2 = (k.x + k.w).min(cand.x + cand.w);
            let iy2 = (k.y + k.h).min(cand.y + cand.h);
            let inter = (ix2 - ix1).max(0.0) * (iy2 - iy1).max(0.0);
            if inter <= 0.0 {
                continue;
            }
            let k_area = (k.w * k.h).max(1e-6);
            let union = (k_area + cand_area - inter).max(1e-6);
            let iou_val = inter / union;
            let contain = inter / k_area.min(cand_area);
            if iou_val > iou_thresh || contain > contain_thresh {
                suppressed = true;
                break;
            }
        }
        if !suppressed {
            kept.push(cand);
        }
    }
    kept
}

pub fn detect_rgb_frame_sahi_tiled(
    session: &mut Session,
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    in_w: u32,
    in_h: u32,
    person_thresh: f32,
    ball_thresh: f32,
) -> Result<Vec<DetectedObject>, String> {
    let mut all = detect_rgb_frame_with_thresh(
        session,
        rgb,
        frame_w,
        frame_h,
        in_w,
        in_h,
        person_thresh,
        ball_thresh,
    )?;

    // 2x3 overlapping SAHI tiles covering 100% of frame so all court + perimeter people stay visible
    let row_spans: [(f32, f32); 2] = [(0.00, 0.58), (0.42, 1.00)];
    let col_spans: [(f32, f32); 3] = [(0.00, 0.42), (0.29, 0.71), (0.58, 1.00)];

    for &(ry0, ry1) in &row_spans {
        for &(rx0, rx1) in &col_spans {
            let px0 = (rx0 * frame_w as f32).floor().max(0.0) as u32;
            let py0 = (ry0 * frame_h as f32).floor().max(0.0) as u32;
            let px1 = (rx1 * frame_w as f32).ceil().min(frame_w as f32) as u32;
            let py1 = (ry1 * frame_h as f32).ceil().min(frame_h as f32) as u32;

            let crop_w = px1.saturating_sub(px0);
            let crop_h = py1.saturating_sub(py0);
            if crop_w < 32 || crop_h < 32 {
                continue;
            }

            let mut crop_rgb = vec![0u8; (crop_w * crop_h * 3) as usize];
            for row in 0..crop_h {
                let src_start = (((py0 + row) * frame_w + px0) * 3) as usize;
                let src_end = src_start + (crop_w * 3) as usize;
                let dst_start = (row * crop_w * 3) as usize;
                if src_end <= rgb.len() {
                    crop_rgb[dst_start..dst_start + (crop_w * 3) as usize]
                        .copy_from_slice(&rgb[src_start..src_end]);
                }
            }

            let tile_dets = detect_rgb_frame_with_thresh(
                session,
                &crop_rgb,
                crop_w,
                crop_h,
                in_w,
                in_h,
                person_thresh,
                ball_thresh,
            )?;

            let scale_w = (crop_w as f32) / (frame_w as f32);
            let scale_h = (crop_h as f32) / (frame_h as f32);
            let off_x = (px0 as f32) / (frame_w as f32);
            let off_y = (py0 as f32) / (frame_h as f32);

            for d in tile_dets {
                let x = (off_x + d.x * scale_w).clamp(0.0, 1.0);
                let y = (off_y + d.y * scale_h).clamp(0.0, 1.0);
                let w = (d.w * scale_w).clamp(0.0, 1.0 - x);
                let h = (d.h * scale_h).clamp(0.0, 1.0 - y);
                if w < 0.006 || h < 0.015 {
                    continue;
                }
                all.push(DetectedObject {
                    x,
                    y,
                    w,
                    h,
                    foot_x: (x + w * 0.5).clamp(0.0, 1.0),
                    foot_y: (y + h).clamp(0.0, 1.0),
                    confidence: d.confidence,
                    class_id: d.class_id,
                    label: d.label,
                });
            }
        }
    }

    let mut merged = merge_tiled_detections(all, 0.42, 0.72);
    merged.sort_by(|a, b| {
        let a_p = if a.class_id == 0 { 0 } else { 1 };
        let b_p = if b.class_id == 0 { 0 } else { 1 };
        a_p.cmp(&b_p).then_with(|| {
            a.foot_x
                .partial_cmp(&b.foot_x)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    Ok(merged)
}

#[tauri::command]
pub async fn check_ai_model_status(app: tauri::AppHandle) -> Result<AiModelStatus, String> {
    tauri::async_runtime::spawn_blocking(move || check_ai_model_status_blocking(app))
        .await
        .map_err(|e| format!("AI worker terhenti: {}", e))
}

fn check_ai_model_status_blocking(app: tauri::AppHandle) -> AiModelStatus {
    match resolve_yolox_model_path(Some(&app)) {
        Some(path) => {
            let variant = model_variant_label(&path);
            match with_yolox_session_meta(&path, |_, in_w, in_h, ep| Ok((in_w, in_h, ep))) {
                Ok((in_w, in_h, ep)) => AiModelStatus {
                    available: true,
                    model_path: Some(path.to_string_lossy().to_string()),
                    engine: format!("ONNX {} ({}x{} · {})", variant, in_w, in_h, ep),
                    input_size: [in_w, in_h],
                },
                Err(err) => AiModelStatus {
                    available: false,
                    model_path: Some(format!("Error: {}", err)),
                    engine: format!("ONNX Runtime ({})", variant),
                    input_size: [640, 640],
                },
            }
        }
        None => AiModelStatus {
            available: false,
            model_path: None,
            engine: "ONNX Runtime (model belum ditemukan)".to_string(),
            input_size: [640, 640],
        },
    }
}

#[tauri::command]
pub async fn detect_players_in_frame_onnx(
    app: tauri::AppHandle,
    input_path: String,
    time_sec: f64,
) -> Result<Vec<DetectedObject>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        detect_players_in_frame_onnx_blocking(app, input_path, time_sec)
    })
    .await
    .map_err(|e| format!("AI worker terhenti: {}", e))?
}

fn detect_players_in_frame_onnx_blocking(
    app: tauri::AppHandle,
    input_path: String,
    time_sec: f64,
) -> Result<Vec<DetectedObject>, String> {
    // Free ONNX mutex immediately if an earlier background track is still running.
    cancel_active_ai_tracking();
    let model_path = resolve_yolox_model_path(Some(&app))
        .ok_or_else(|| "Model ONNX yolo26s.onnx / yolo26m.onnx tidak ditemukan.".to_string())?;
    let frame_w = 1920u32;
    let frame_h = 1080u32;
    let frames = ffmpeg::extract_rgb_frames(
        &input_path,
        time_sec,
        time_sec + 0.25,
        4.0,
        frame_w,
        frame_h,
    )?;
    let (_, rgb) = frames
        .first()
        .ok_or_else(|| "Gagal mengekstrak frame video pada timestamp tersebut".to_string())?;
    with_yolox_session(&model_path, |session, in_w, in_h| {
        detect_rgb_frame_sahi_tiled(session, rgb, frame_w, frame_h, in_w, in_h, 0.22, 0.20)
    })
}

#[tauri::command]
pub async fn detect_player_boxes_range_onnx(
    app: tauri::AppHandle,
    input_path: String,
    start_sec: f64,
    end_sec: f64,
    fps: Option<f64>,
) -> Result<Vec<FrameDetectionsDto>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        detect_player_boxes_range_onnx_blocking(app, input_path, start_sec, end_sec, fps)
    })
    .await
    .map_err(|e| format!("AI worker terhenti: {}", e))?
}

fn detect_player_boxes_range_onnx_blocking(
    app: tauri::AppHandle,
    input_path: String,
    start_sec: f64,
    end_sec: f64,
    fps: Option<f64>,
) -> Result<Vec<FrameDetectionsDto>, String> {
    let model_path = resolve_yolox_model_path(Some(&app))
        .ok_or_else(|| "Model ONNX yolo26s.onnx / yolo26m.onnx tidak ditemukan.".to_string())?;
    let frame_w = 960u32;
    let frame_h = 540u32;
    let sample_fps = fps.unwrap_or(6.0).clamp(1.0, 15.0);
    let frames = ffmpeg::extract_rgb_frames(
        &input_path,
        start_sec,
        end_sec,
        sample_fps,
        frame_w,
        frame_h,
    )?;

    with_yolox_session(&model_path, |session, in_w, in_h| {
        let mut out = Vec::with_capacity(frames.len());
        for (t, rgb) in &frames {
            let boxes = detect_rgb_frame_with_thresh(
                session, rgb, frame_w, frame_h, in_w, in_h, 0.25, 0.22,
            )?;
            out.push(FrameDetectionsDto { time: *t, boxes });
        }
        Ok(out)
    })
}

fn synthetic_anchor_box(
    ax_f: f32,
    ay_f: f32,
    anchor_w: Option<f64>,
    anchor_h: Option<f64>,
    mode: &str,
) -> DetectedObject {
    let bw = anchor_w.unwrap_or(0.055).clamp(0.03, 0.25) as f32;
    let bh = anchor_h.unwrap_or(0.13).clamp(0.05, 0.40) as f32;
    let (x, y) = if mode == "center" {
        (
            (ax_f - bw * 0.5).clamp(0.0, (1.0 - bw).max(0.0)),
            (ay_f - bh * 0.45).clamp(0.0, (1.0 - bh).max(0.0)),
        )
    } else {
        (
            (ax_f - bw * 0.5).clamp(0.0, (1.0 - bw).max(0.0)),
            (ay_f - bh).clamp(0.0, (1.0 - bh).max(0.0)),
        )
    };
    DetectedObject {
        x,
        y,
        w: bw,
        h: bh,
        foot_x: (x + bw * 0.5).clamp(0.0, 1.0),
        foot_y: (y + bh).clamp(0.0, 1.0),
        confidence: 0.5,
        class_id: 0,
        label: "Pemain".to_string(),
    }
}

fn find_player_box_at_anchor(
    session: &mut Session,
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    in_w: u32,
    in_h: u32,
    anchor_x: f64,
    anchor_y: f64,
    anchor_w: Option<f64>,
    anchor_h: Option<f64>,
    mode: &str,
    max_near_dist: f32,
) -> Result<Option<DetectedObject>, String> {
    let ax_f = anchor_x.clamp(0.0, 1.0) as f32;
    let ay_f = anchor_y.clamp(0.0, 1.0) as f32;
    let roi_probe = synthetic_anchor_box(ax_f, ay_f, anchor_w, anchor_h, "center");

    let full_dets =
        detect_rgb_frame_with_thresh(session, rgb, frame_w, frame_h, in_w, in_h, 0.24, 0.22)?;
    let roi_dets = detect_in_local_roi(session, rgb, frame_w, frame_h, in_w, in_h, &roi_probe)
        .unwrap_or_default();

    let all_dets: Vec<DetectedObject> = roi_dets.into_iter().chain(full_dets).collect();

    let mut chosen_box: Option<DetectedObject> = None;
    let mut best_contain_dist = f32::INFINITY;
    for det in all_dets.iter().filter(|d| d.class_id == 0) {
        let pad = 0.015f32;
        if ax_f >= det.x - pad
            && ax_f <= det.x + det.w + pad
            && ay_f >= det.y - pad
            && ay_f <= det.y + det.h + pad
        {
            let (px, py) = box_anchor_point(det, mode);
            let d = (((px as f32) - ax_f).powi(2) + ((py as f32) - ay_f).powi(2)).sqrt();
            if d < best_contain_dist {
                best_contain_dist = d;
                chosen_box = Some(det.clone());
            }
        }
    }

    if chosen_box.is_none() {
        let mut best_near = max_near_dist;
        for det in all_dets.iter().filter(|d| d.class_id == 0) {
            let (px, py) = box_anchor_point(det, mode);
            let d = (((px as f32) - ax_f).powi(2) + ((py as f32) - ay_f).powi(2)).sqrt();
            if d <= best_near {
                best_near = d;
                chosen_box = Some(det.clone());
            }
        }
    }

    Ok(chosen_box)
}

fn resolve_anchor_box_for_frame(
    session: &mut Session,
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    in_w: u32,
    in_h: u32,
    anchor_x: f64,
    anchor_y: f64,
    anchor_w: Option<f64>,
    anchor_h: Option<f64>,
    mode: &str,
) -> Result<DetectedObject, String> {
    let ax_f = anchor_x.clamp(0.0, 1.0) as f32;
    let ay_f = anchor_y.clamp(0.0, 1.0) as f32;
    let fallback_synth = synthetic_anchor_box(ax_f, ay_f, anchor_w, anchor_h, mode);
    let chosen = find_player_box_at_anchor(
        session, rgb, frame_w, frame_h, in_w, in_h, anchor_x, anchor_y, anchor_w, anchor_h, mode,
        0.10,
    )?;
    Ok(chosen.unwrap_or(fallback_synth))
}

/// Tracks an empty-pitch floor corner across frames by accumulating camera pan deltas.
fn track_floor_anchor_by_camera_pan(
    frames: &[(f64, Vec<u8>)],
    luma_grids: &[Vec<u8>],
    anchor_idx: usize,
    anchor_x: f64,
    anchor_y: f64,
    dir_mode: &str,
) -> Vec<TrackingKeyframeDto> {
    if frames.is_empty() || anchor_idx >= frames.len() {
        return Vec::new();
    }

    let mut out = Vec::with_capacity(frames.len());
    out.push(TrackingKeyframeDto {
        time: frames[anchor_idx].0,
        x: anchor_x,
        y: anchor_y,
    });

    // Forward accumulation
    let mut fx = anchor_x;
    let mut fy = anchor_y;
    let mut prev = anchor_idx;
    for idx in (anchor_idx + 1)..frames.len() {
        let (dx, dy) = estimate_camera_pan(&luma_grids[prev], &luma_grids[idx]);
        fx = (fx + dx as f64).clamp(-0.15, 1.15);
        fy = (fy + dy as f64).clamp(-0.15, 1.15);
        out.push(TrackingKeyframeDto {
            time: frames[idx].0,
            x: fx,
            y: fy,
        });
        prev = idx;
    }

    // Backward accumulation unless direction is forward-only
    if dir_mode != "forward" {
        let mut bx = anchor_x;
        let mut by = anchor_y;
        let mut bprev = anchor_idx;
        for idx in (0..anchor_idx).rev() {
            let (dx, dy) = estimate_camera_pan(&luma_grids[bprev], &luma_grids[idx]);
            bx = (bx + dx as f64).clamp(-0.15, 1.15);
            by = (by + dy as f64).clamp(-0.15, 1.15);
            out.push(TrackingKeyframeDto {
                time: frames[idx].0,
                x: bx,
                y: by,
            });
            bprev = idx;
        }
    }

    out.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
    smooth_keyframes_zero_phase(out, 0.55)
}

#[allow(clippy::too_many_arguments)]
fn track_one_direction(
    session: &mut Session,
    frames: &[(f64, Vec<u8>)],
    luma_grids: &[Vec<u8>],
    anchor_idx: usize,
    indices: &[usize],
    frame_w: u32,
    frame_h: u32,
    in_w: u32,
    in_h: u32,
    init_box: &DetectedObject,
    init_sig: &PlayerSignature,
    anchor_mode: &str,
    goal_hint: Option<(usize, f32, f32)>,
    initial_peers: &[DetectedObject],
    expected_gen: Option<u64>,
) -> Result<(Vec<(usize, TrackingKeyframeDto)>, usize, usize, usize), String> {
    let mut kfs = Vec::new();
    let mut last_box = init_box.clone();
    let mut prev_idx = anchor_idx;
    let mut kf2d = Kalman2D::new(init_box.foot_x, init_box.foot_y);
    let mut sig = init_sig.clone();
    let mut distractors: Vec<(DetectedObject, f32, f32)> = initial_peers
        .iter()
        .take(6)
        .map(|b| (b.clone(), 0.0, 0.0))
        .collect();
    let mut missed = 0usize;
    let mut consec_fallback = 0usize;
    let mut matched_ai = 0usize;
    let mut fallback_hits = 0usize;
    let mut cam_pan_frames = 0usize;

    let refresh_distractors = |prev: &[(DetectedObject, f32, f32)],
                               dets: &[DetectedObject],
                               chosen_idx: Option<usize>,
                               target_pred: &DetectedObject,
                               cam_dx: f32,
                               cam_dy: f32|
     -> Vec<(DetectedObject, f32, f32)> {
        let mut next: Vec<(DetectedObject, f32, f32, f32)> = Vec::new();
        for (di, d) in dets.iter().enumerate() {
            if d.class_id != 0 || chosen_idx == Some(di) {
                continue;
            }
            let dist_target = ((d.foot_x - target_pred.foot_x).powi(2)
                + (d.foot_y - target_pred.foot_y).powi(2))
            .sqrt();
            if dist_target < 0.018 {
                continue;
            }
            let mut dvx = 0.0f32;
            let mut dvy = 0.0f32;
            let mut best_pd = 0.06f32;
            for (pd, pvx, pvy) in prev {
                let pdist = ((d.foot_x - (pd.foot_x + cam_dx + pvx)).powi(2)
                    + (d.foot_y - (pd.foot_y + cam_dy + pvy)).powi(2))
                .sqrt();
                if pdist < best_pd {
                    best_pd = pdist;
                    dvx = (0.45 * pvx + 0.55 * ((d.foot_x - pd.foot_x) - cam_dx))
                        .clamp(-0.045, 0.045);
                    dvy = (0.45 * pvy + 0.55 * ((d.foot_y - pd.foot_y) - cam_dy))
                        .clamp(-0.045, 0.045);
                }
            }
            next.push((d.clone(), dvx, dvy, dist_target));
        }
        next.sort_by(|a, b| a.3.partial_cmp(&b.3).unwrap_or(std::cmp::Ordering::Equal));
        next.truncate(6);
        next.into_iter()
            .map(|(d, dvx, dvy, _)| (d, dvx, dvy))
            .collect()
    };

    for (pos_i, &idx) in indices.iter().enumerate() {
        if let Some(g) = expected_gen {
            if is_ai_tracking_cancelled(g) {
                return Err("Pelacakan AI dibatalkan.".to_string());
            }
        }
        let (t, rgb) = &frames[idx];
        let (cam_dx, cam_dy) = estimate_camera_pan(&luma_grids[prev_idx], &luma_grids[idx]);
        if cam_dx.abs() > 1e-4 || cam_dy.abs() > 1e-4 {
            cam_pan_frames += 1;
        }
        prev_idx = idx;

        kf2d.predict(cam_dx, cam_dy, missed);
        let mut pred_fx = kf2d.x;
        let mut pred_fy = kf2d.y;
        if let Some((_goal_idx, gx, gy)) = goal_hint {
            let rem = indices.len().saturating_sub(pos_i);
            if rem >= 1 {
                let (curr_ax, curr_ay) = box_anchor_point(&last_box, anchor_mode);
                let target_x = last_box.foot_x + (gx - curr_ax as f32) / (rem as f32);
                let target_y = last_box.foot_y + (gy - curr_ay as f32) / (rem as f32);
                pred_fx = pred_fx * 0.88 + target_x * 0.12;
                pred_fy = pred_fy * 0.88 + target_y * 0.12;
            }
        }

        let pred_box = shift_box(&last_box, pred_fx - last_box.foot_x, pred_fy - last_box.foot_y);
        let pred_distractors: Vec<(f32, f32)> = distractors
            .iter()
            .map(|(db, dvx, dvy)| (db.foot_x + cam_dx + dvx, db.foot_y + cam_dy + dvy))
            .collect();
        let roi_expand = 1.0 + 0.18 * (missed.min(4) as f32);
        let dets = if missed >= 3 {
            // Re-acquire across full frame after extended occlusion/motion blur.
            detect_rgb_frame_with_thresh(session, rgb, frame_w, frame_h, in_w, in_h, 0.22, 0.99)?
        } else {
            detect_in_local_roi_scaled(
                session, rgb, frame_w, frame_h, in_w, in_h, &pred_box, roi_expand,
            )?
        };

        let max_gate = if missed >= 3 {
            (0.09 + 0.015 * (missed as f32)).min(0.24)
        } else {
            (0.075 + 0.015 * (missed as f32)).min(0.16)
        };

        let mut cands: Vec<(usize, &DetectedObject, f32, f32, f32, f32, f32)> = Vec::new();
        for (di, det) in dets.iter().enumerate() {
            if det.class_id != 0 {
                continue;
            }
            let dist = ((det.foot_x - pred_box.foot_x).powi(2)
                + (det.foot_y - pred_box.foot_y).powi(2))
            .sqrt();
            if dist > max_gate {
                continue;
            }
            // Distractor-Exclusive guard: skip candidate owned much closer by another tracked player
            let claimed_by_distractor = pred_distractors.iter().any(|&(dx, dy)| {
                let d_dist = ((det.foot_x - dx).powi(2) + (det.foot_y - dy).powi(2)).sqrt();
                d_dist < 0.025 && d_dist * 1.45 < dist && dist > 0.032
            });
            if claimed_by_distractor {
                continue;
            }
            let (color_sim, spatial_sim) = score_appearance(rgb, frame_w, frame_h, det, &sig);
            let size_score =
                (1.0 - (det.h - last_box.h).abs() / last_box.h.max(0.04)).clamp(0.0, 1.0);
            let iou_score = box_iou_norm(&pred_box, det);
            cands.push((di, det, dist, color_sim, spatial_sim, size_score, iou_score));
        }

        let mut best_det: Option<(usize, DetectedObject, f32, f32, f32, f32)> = None;
        for &(di, det, dist, color_sim, spatial_sim, size_score, iou_score) in &cands {
            if missed >= 3 {
                if color_sim < 0.62 || spatial_sim < 0.38 || size_score < 0.45 {
                    continue;
                }
            } else {
                // Allow motion-blur/zoom tolerance when strong IoU confirms identity.
                let strong_overlap_match = iou_score >= 0.35 && color_sim >= 0.38;
                let spatial_fail = if strong_overlap_match {
                    false
                } else if missed >= 2 {
                    spatial_sim < 0.18 && color_sim < 0.58
                } else {
                    spatial_sim < 0.25 && color_sim < 0.62
                };
                if color_sim < 0.42
                    || (!strong_overlap_match && color_sim < 0.45)
                    || spatial_fail
                    || size_score < 0.42
                {
                    continue;
                }
            }

            let dist_score = (1.0 - dist / max_gate).max(0.0);
            let score = 0.30 * dist_score
                + 0.30 * spatial_sim
                + 0.22 * color_sim
                + 0.10 * iou_score
                + 0.08 * size_score;

            if best_det.as_ref().map(|b| score > b.2).unwrap_or(true) {
                best_det = Some((di, det.clone(), score, color_sim, spatial_sim, dist));
            }
        }

        if let Some((det_idx, mut det, score, color_sim, spatial_sim, dist)) = best_det {
            if score >= 0.46 {
                kf2d.update(det.foot_x, det.foot_y, 0.00018, 0.085);

                // Damp box-size jitter while keeping detected foot anchor crisp
                let smooth_w = (0.65 * last_box.w + 0.35 * det.w).clamp(0.01, 0.5);
                let smooth_h = (0.65 * last_box.h + 0.35 * det.h).clamp(0.02, 0.8);
                det.w = smooth_w;
                det.h = smooth_h;
                det.x = (det.foot_x - smooth_w * 0.5).clamp(0.0, (1.0 - smooth_w).max(0.0));
                det.y = (det.foot_y - smooth_h).clamp(0.0, (1.0 - smooth_h).max(0.0));

                last_box = det;
                missed = 0;
                consec_fallback = 0;
                matched_ai += 1;

                if color_sim >= 0.70 && spatial_sim >= 0.42 && dist < 0.045 {
                    let up = extract_torso_hist64(rgb, frame_w, frame_h, &last_box);
                    let lo = extract_lower_hist64(rgb, frame_w, frame_h, &last_box);
                    let hd = extract_head_hist64(rgb, frame_w, frame_h, &last_box);
                    let sh = extract_shoes_hist64(rgb, frame_w, frame_h, &last_box);
                    for b in 0..64 {
                        sig.running_upper[b] = sig.running_upper[b] * 0.94 + up[b] * 0.06;
                        sig.running_lower[b] = sig.running_lower[b] * 0.94 + lo[b] * 0.06;
                        sig.running_head[b] = sig.running_head[b] * 0.94 + hd[b] * 0.06;
                        sig.running_shoes[b] = sig.running_shoes[b] * 0.94 + sh[b] * 0.06;
                    }
                    let ch = extract_torso_fg_chroma(rgb, frame_w, frame_h, &last_box);
                    sig.running_chroma = [
                        sig.running_chroma[0] * 0.94 + ch[0] * 0.06,
                        sig.running_chroma[1] * 0.94 + ch[1] * 0.06,
                    ];
                    let fresh_sp = extract_spatial_template(rgb, frame_w, frame_h, &last_box);
                    blend_spatial_template(&mut sig.running_spatial, &fresh_sp, 0.15);
                    maybe_push_appearance_bank(&mut sig.bank, &fresh_sp);
                }

                distractors = refresh_distractors(
                    &distractors,
                    &dets,
                    Some(det_idx),
                    &last_box,
                    cam_dx,
                    cam_dy,
                );

                let (ax, ay) = box_anchor_point(&last_box, anchor_mode);
                kfs.push((
                    idx,
                    TrackingKeyframeDto {
                        time: *t,
                        x: ax,
                        y: ay,
                    },
                ));
                continue;
            }
        }

        if missed <= 2 && consec_fallback < 4 {
            if let Some((fb_box, _score)) =
                local_spatial_ncc_fallback_search(rgb, frame_w, frame_h, &pred_box, &sig, 0.045)
            {
                kf2d.update(fb_box.foot_x, fb_box.foot_y, 0.0006, 0.055);
                last_box = fb_box;
                missed = 0;
                consec_fallback += 1;
                fallback_hits += 1;

                let (ax, ay) = box_anchor_point(&last_box, anchor_mode);
                kfs.push((
                    idx,
                    TrackingKeyframeDto {
                        time: *t,
                        x: ax,
                        y: ay,
                    },
                ));
                continue;
            }
        }

        missed += 1;
        if missed >= 2 {
            // Clear distractors during prolonged loss so our own re-appearing target is never blocked.
            distractors.clear();
        }
        if missed > 36 {
            break;
        }
        last_box = pred_box;
    }

    Ok((kfs, matched_ai, fallback_hits, cam_pan_frames))
}

#[tauri::command]
pub async fn track_single_player_onnx(
    app: tauri::AppHandle,
    input_path: String,
    start_sec: f64,
    end_sec: f64,
    anchor_sec: f64,
    anchor_x: f64,
    anchor_y: f64,
    anchor_w: Option<f64>,
    anchor_h: Option<f64>,
    anchor_mode: Option<String>,
    direction: Option<String>,
    fps: Option<f64>,
) -> Result<SinglePlayerTrackResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        track_single_player_onnx_blocking(
            app,
            input_path,
            start_sec,
            end_sec,
            anchor_sec,
            anchor_x,
            anchor_y,
            anchor_w,
            anchor_h,
            anchor_mode,
            direction,
            fps,
        )
    })
    .await
    .map_err(|e| format!("AI worker terhenti: {}", e))?
}

#[derive(Debug, Clone, Deserialize)]
pub struct MultiPointAnchorDto {
    pub x: f64,
    pub y: f64,
    pub w: Option<f64>,
    pub h: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MultiPointTrackItemResult {
    pub index: usize,
    pub keyframes: Vec<TrackingKeyframeDto>,
    pub matched_ai_frames: usize,
    pub fallback_frames: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct MultiPointTrackResult {
    pub tracks: Vec<MultiPointTrackItemResult>,
    pub frames_processed: usize,
    pub engine_info: String,
}

fn find_closest_frame_idx(frames: &[(f64, Vec<u8>)], anchor_sec: f64) -> usize {
    let mut anchor_idx = 0usize;
    let mut best_dt = f64::INFINITY;
    for (idx, (t, _)) in frames.iter().enumerate() {
        let dt = (t - anchor_sec).abs();
        if dt < best_dt {
            best_dt = dt;
            anchor_idx = idx;
        }
    }
    anchor_idx
}

fn track_single_player_onnx_blocking(
    app: tauri::AppHandle,
    input_path: String,
    start_sec: f64,
    end_sec: f64,
    anchor_sec: f64,
    anchor_x: f64,
    anchor_y: f64,
    anchor_w: Option<f64>,
    anchor_h: Option<f64>,
    anchor_mode: Option<String>,
    direction: Option<String>,
    fps: Option<f64>,
) -> Result<SinglePlayerTrackResult, String> {
    let track_gen = begin_ai_tracking_job();
    let model_path = resolve_tracking_model_path(Some(&app))
        .ok_or_else(|| "Model ONNX yolo26s.onnx / yolo26m.onnx tidak ditemukan.".to_string())?;
    let variant = model_variant_label(&model_path);

    let frame_w = 960u32;
    let frame_h = 540u32;
    let default_fps = if (end_sec - start_sec) > 10.0 {
        15.0
    } else {
        18.0
    };
    let sample_fps = fps.unwrap_or(default_fps).clamp(6.0, 24.0);
    let t0 = std::time::Instant::now();
    let frames = ffmpeg::extract_rgb_frames(
        &input_path,
        start_sec,
        end_sec,
        sample_fps,
        frame_w,
        frame_h,
    )?;
    let extract_sec = t0.elapsed().as_secs_f64();

    if frames.is_empty() {
        return Err("Tidak ada frame yang berhasil diekstrak dari klip ini.".to_string());
    }
    if is_ai_tracking_cancelled(track_gen) {
        return Err("Pelacakan AI dibatalkan.".to_string());
    }

    let t_ai = std::time::Instant::now();
    let luma_grids: Vec<Vec<u8>> = frames
        .iter()
        .map(|(_, rgb)| downsample_luma_grid(rgb, frame_w, frame_h))
        .collect();

    let mode = anchor_mode.as_deref().unwrap_or("foot");
    let dir_mode = direction.as_deref().unwrap_or("both");
    let anchor_idx = find_closest_frame_idx(&frames, anchor_sec);

    with_yolox_session(&model_path, |session, in_w, in_h| {
        let anchor_box = resolve_anchor_box_for_frame(
            session,
            &frames[anchor_idx].1,
            frame_w,
            frame_h,
            in_w,
            in_h,
            anchor_x,
            anchor_y,
            anchor_w,
            anchor_h,
            mode,
        )?;
        let (mut outputs, cam_pan) = track_targets_all_court_bytetrack(
            session,
            &frames,
            &luma_grids,
            anchor_idx,
            frame_w,
            frame_h,
            in_w,
            in_h,
            std::slice::from_ref(&anchor_box),
            mode,
            dir_mode,
            Some(track_gen),
        )?;
        let out = outputs
            .pop()
            .ok_or_else(|| "Gagal membentuk keyframe tracking.".to_string())?;
        let ai_sec = t_ai.elapsed().as_secs_f64();

        Ok(SinglePlayerTrackResult {
            keyframes: out.keyframes,
            frames_processed: frames.len(),
            matched_ai_frames: out.matched_ai,
            fallback_frames: out.fallback_hits,
            camera_pan_frames: cam_pan,
            engine_info: format!(
                "ByteTrack {} ({}x{} @ {:.0}fps) · ext {:.1}s · ai {:.1}s",
                variant, frame_w, frame_h, sample_fps, extract_sec, ai_sec
            ),
            anchor_box: Some(anchor_box),
        })
    })
}

#[tauri::command]
pub async fn track_multi_points_onnx(
    app: tauri::AppHandle,
    input_path: String,
    start_sec: f64,
    end_sec: f64,
    anchor_sec: f64,
    anchors: Vec<MultiPointAnchorDto>,
    anchor_mode: Option<String>,
    direction: Option<String>,
    fps: Option<f64>,
    allow_floor_anchor: Option<bool>,
) -> Result<MultiPointTrackResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let track_gen = begin_ai_tracking_job();
        let model_path = resolve_tracking_model_path(Some(&app))
            .ok_or_else(|| "Model ONNX yolo26s.onnx / yolo26m.onnx tidak ditemukan.".to_string())?;
        let variant = model_variant_label(&model_path);

        let frame_w = 960u32;
        let frame_h = 540u32;
        let span = (end_sec - start_sec).max(0.5);
        let default_fps = if span > 10.0 { 12.0 } else { 15.0 };
        let sample_fps = fps.unwrap_or(default_fps).clamp(5.0, 20.0);
        let t0 = std::time::Instant::now();
        let frames = ffmpeg::extract_rgb_frames(
            &input_path,
            start_sec,
            end_sec,
            sample_fps,
            frame_w,
            frame_h,
        )?;
        let extract_sec = t0.elapsed().as_secs_f64();
        if frames.is_empty() {
            return Err("Tidak ada frame yang berhasil diekstrak untuk multi-point tracking.".to_string());
        }
        if is_ai_tracking_cancelled(track_gen) {
            return Err("Pelacakan AI dibatalkan.".to_string());
        }

        let t_ai = std::time::Instant::now();

        let luma_grids: Vec<Vec<u8>> = frames
            .iter()
            .map(|(_, rgb)| downsample_luma_grid(rgb, frame_w, frame_h))
            .collect();
        let mode = anchor_mode.as_deref().unwrap_or("foot");
        let dir_mode = direction.as_deref().unwrap_or("both");
        let floor_hybrid = allow_floor_anchor.unwrap_or(false);
        let anchor_idx = find_closest_frame_idx(&frames, anchor_sec);

        with_yolox_session(&model_path, |session, in_w, in_h| {
            let mut floor_tracks: Vec<MultiPointTrackItemResult> = Vec::new();
            let mut target_indices: Vec<usize> = Vec::new();
            let mut target_boxes: Vec<DetectedObject> = Vec::new();

            for (index, a) in anchors.iter().enumerate() {
                if is_ai_tracking_cancelled(track_gen) {
                    return Err("Pelacakan AI dibatalkan.".to_string());
                }
                let box_opt = if floor_hybrid && a.w.is_none() {
                    find_player_box_at_anchor(
                        session,
                        &frames[anchor_idx].1,
                        frame_w,
                        frame_h,
                        in_w,
                        in_h,
                        a.x,
                        a.y,
                        None,
                        None,
                        mode,
                        0.045,
                    )?
                } else {
                    Some(resolve_anchor_box_for_frame(
                        session,
                        &frames[anchor_idx].1,
                        frame_w,
                        frame_h,
                        in_w,
                        in_h,
                        a.x,
                        a.y,
                        a.w,
                        a.h,
                        mode,
                    )?)
                };

                if let Some(abox) = box_opt {
                    target_indices.push(index);
                    target_boxes.push(abox);
                } else {
                    let kfs = track_floor_anchor_by_camera_pan(
                        &frames,
                        &luma_grids,
                        anchor_idx,
                        a.x,
                        a.y,
                        dir_mode,
                    );
                    let count = kfs.len();
                    floor_tracks.push(MultiPointTrackItemResult {
                        index,
                        keyframes: kfs,
                        matched_ai_frames: 0,
                        fallback_frames: count,
                    });
                }
            }

            let mut tracks = floor_tracks;
            if !target_boxes.is_empty() {
                let (outputs, _cam_pan) = track_targets_all_court_bytetrack(
                    session,
                    &frames,
                    &luma_grids,
                    anchor_idx,
                    frame_w,
                    frame_h,
                    in_w,
                    in_h,
                    &target_boxes,
                    mode,
                    dir_mode,
                    Some(track_gen),
                )?;
                for (index, out) in target_indices.into_iter().zip(outputs) {
                    tracks.push(MultiPointTrackItemResult {
                        index,
                        keyframes: out.keyframes,
                        matched_ai_frames: out.matched_ai,
                        fallback_frames: out.fallback_hits,
                    });
                }
            }
            tracks.sort_by_key(|t| t.index);
            let ai_sec = t_ai.elapsed().as_secs_f64();

            Ok(MultiPointTrackResult {
                tracks,
                frames_processed: frames.len(),
                engine_info: format!(
                    "ByteTrack {} ({}x{} @ {:.0}fps) · ext {:.1}s · ai {:.1}s",
                    variant, frame_w, frame_h, sample_fps, extract_sec, ai_sec
                ),
            })
        })
    })
    .await
    .map_err(|e| format!("AI multi-point worker terhenti: {}", e))?
}

fn blend_guided_segment(
    pin_a: (usize, f64, f64),
    pin_b: (usize, f64, f64),
    fwd_map: &[Option<TrackingKeyframeDto>],
    bwd_map: &[Option<TrackingKeyframeDto>],
    frame_times: &[f64],
) -> Vec<TrackingKeyframeDto> {
    let (ia, ax, ay) = pin_a;
    let (ib, bx, by) = pin_b;
    if ib <= ia {
        return vec![TrackingKeyframeDto {
            time: frame_times[ia],
            x: ax,
            y: ay,
        }];
    }
    let span = (ib - ia) as f64;
    let mut out = Vec::with_capacity(ib - ia + 1);
    for idx in ia..=ib {
        if idx == ia {
            out.push(TrackingKeyframeDto {
                time: frame_times[ia],
                x: ax,
                y: ay,
            });
            continue;
        }
        if idx == ib {
            out.push(TrackingKeyframeDto {
                time: frame_times[ib],
                x: bx,
                y: by,
            });
            continue;
        }
        let u = (idx - ia) as f64 / span;
        let w = 0.5 * (1.0 + (std::f64::consts::PI * u).cos());
        let lin_x = ax + (bx - ax) * u;
        let lin_y = ay + (by - ay) * u;

        let (x, y) = match (
            fwd_map.get(idx).and_then(|o| o.as_ref()),
            bwd_map.get(idx).and_then(|o| o.as_ref()),
        ) {
            (Some(f), Some(b)) => (f.x * w + b.x * (1.0 - w), f.y * w + b.y * (1.0 - w)),
            (Some(f), None) => (f.x * w + lin_x * (1.0 - w), f.y * w + lin_y * (1.0 - w)),
            (None, Some(b)) => (lin_x * w + b.x * (1.0 - w), lin_y * w + b.y * (1.0 - w)),
            (None, None) => (lin_x, lin_y),
        };
        out.push(TrackingKeyframeDto {
            time: frame_times[idx],
            x,
            y,
        });
    }
    out
}

#[tauri::command]
pub async fn track_guided_anchors_onnx(
    app: tauri::AppHandle,
    input_path: String,
    start_sec: f64,
    end_sec: f64,
    anchors: Vec<AnchorPinDto>,
    anchor_mode: Option<String>,
    fps: Option<f64>,
) -> Result<SinglePlayerTrackResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        track_guided_anchors_onnx_blocking(
            app,
            input_path,
            start_sec,
            end_sec,
            anchors,
            anchor_mode,
            fps,
        )
    })
    .await
    .map_err(|e| format!("AI worker terhenti: {}", e))?
}

fn track_guided_anchors_onnx_blocking(
    app: tauri::AppHandle,
    input_path: String,
    start_sec: f64,
    end_sec: f64,
    anchors: Vec<AnchorPinDto>,
    anchor_mode: Option<String>,
    fps: Option<f64>,
) -> Result<SinglePlayerTrackResult, String> {
    if anchors.is_empty() {
        return Err("Minimal 1 pin jangkar diperlukan untuk Guided Re-Tracking.".to_string());
    }

    let mut sorted = anchors;
    sorted.sort_by(|a, b| {
        a.time
            .partial_cmp(&b.time)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut deduped: Vec<AnchorPinDto> = Vec::new();
    for pin in sorted {
        if let Some(last) = deduped.last_mut() {
            if (pin.time - last.time).abs() < 0.08 {
                *last = pin;
                continue;
            }
        }
        deduped.push(pin);
    }

    if deduped.len() == 1 {
        let p = &deduped[0];
        return track_single_player_onnx_blocking(
            app,
            input_path,
            start_sec,
            end_sec,
            p.time,
            p.x,
            p.y,
            None,
            None,
            anchor_mode,
            Some("both".to_string()),
            fps,
        );
    }

    let track_gen = begin_ai_tracking_job();
    let model_path = resolve_yolox_model_path(Some(&app))
        .ok_or_else(|| "Model ONNX yolo26s.onnx / yolo26m.onnx tidak ditemukan.".to_string())?;
    let variant = model_variant_label(&model_path);

    let frame_w = 960u32;
    let frame_h = 540u32;
    let default_fps = if (end_sec - start_sec) > 10.0 {
        12.0
    } else {
        15.0
    };
    let sample_fps = fps.unwrap_or(default_fps).clamp(6.0, 24.0);
    let t0 = std::time::Instant::now();
    let frames = ffmpeg::extract_rgb_frames(
        &input_path,
        start_sec,
        end_sec,
        sample_fps,
        frame_w,
        frame_h,
    )?;
    let extract_sec = t0.elapsed().as_secs_f64();

    if frames.is_empty() {
        return Err("Tidak ada frame yang berhasil diekstrak dari klip ini.".to_string());
    }
    if is_ai_tracking_cancelled(track_gen) {
        return Err("Pelacakan AI dibatalkan.".to_string());
    }

    let t_ai = std::time::Instant::now();
    let luma_grids: Vec<Vec<u8>> = frames
        .iter()
        .map(|(_, rgb)| downsample_luma_grid(rgb, frame_w, frame_h))
        .collect();
    let frame_times: Vec<f64> = frames.iter().map(|(t, _)| *t).collect();
    let mode = anchor_mode.as_deref().unwrap_or("foot");

    struct LockedPin {
        idx: usize,
        x: f64,
        y: f64,
        box_det: DetectedObject,
        sig: PlayerSignature,
    }

    with_yolox_session(&model_path, |session, in_w, in_h| {
        let mut locked_pins: Vec<LockedPin> = Vec::with_capacity(deduped.len());
        for pin in &deduped {
            let mut best_i = 0usize;
            let mut best_dt = f64::INFINITY;
            for (i, t) in frame_times.iter().enumerate() {
                let dt = (t - pin.time).abs();
                if dt < best_dt {
                    best_dt = dt;
                    best_i = i;
                }
            }
            let (_, rgb) = &frames[best_i];
            let det_box = resolve_anchor_box_for_frame(
                session, rgb, frame_w, frame_h, in_w, in_h, pin.x, pin.y, None, None, mode,
            )?;
            let sig = build_player_signature(rgb, frame_w, frame_h, &det_box);
            if let Some(prev) = locked_pins.last_mut() {
                if prev.idx == best_i {
                    *prev = LockedPin {
                        idx: best_i,
                        x: pin.x,
                        y: pin.y,
                        box_det: det_box,
                        sig,
                    };
                    continue;
                }
            }
            locked_pins.push(LockedPin {
                idx: best_i,
                x: pin.x,
                y: pin.y,
                box_det: det_box,
                sig,
            });
        }

        let mut total_ai = locked_pins.len();
        let mut total_fb = 0usize;
        let mut total_pan = 0usize;
        let mut all_kfs: Vec<TrackingKeyframeDto> = Vec::new();

        // 1. Track backward before first pin
        let first_pin = &locked_pins[0];
        if first_pin.idx > 0 {
            let bwd_indices: Vec<usize> = (0..first_pin.idx).rev().collect();
            let (mut bwd_kfs, ai, fb, pan) = track_one_direction(
                session,
                &frames,
                &luma_grids,
                first_pin.idx,
                &bwd_indices,
                frame_w,
                frame_h,
                in_w,
                in_h,
                &first_pin.box_det,
                &first_pin.sig,
                mode,
                None,
                &[],
                Some(track_gen),
            )?;
            bwd_kfs.reverse();
            total_ai += ai;
            total_fb += fb;
            total_pan += pan;
            all_kfs.extend(bwd_kfs.into_iter().map(|(_, kf)| kf));
        }

        // 2. Track and cosine-blend each interior span [Pin_k .. Pin_{k+1}]
        for k in 0..(locked_pins.len() - 1) {
            let pa = &locked_pins[k];
            let pb = &locked_pins[k + 1];

            let mut fwd_map: Vec<Option<TrackingKeyframeDto>> = vec![None; frames.len()];
            let mut bwd_map: Vec<Option<TrackingKeyframeDto>> = vec![None; frames.len()];

            if pb.idx > pa.idx + 1 {
                let fwd_indices: Vec<usize> = ((pa.idx + 1)..pb.idx).collect();
                let (fkfs, ai1, fb1, pan1) = track_one_direction(
                    session,
                    &frames,
                    &luma_grids,
                    pa.idx,
                    &fwd_indices,
                    frame_w,
                    frame_h,
                    in_w,
                    in_h,
                    &pa.box_det,
                    &pa.sig,
                    mode,
                    Some((pb.idx, pb.x as f32, pb.y as f32)),
                    &[],
                    Some(track_gen),
                )?;
                total_ai += ai1;
                total_fb += fb1;
                total_pan += pan1;
                for (fi, kf) in fkfs {
                    fwd_map[fi] = Some(kf);
                }

                let bwd_indices: Vec<usize> = ((pa.idx + 1)..pb.idx).rev().collect();
                let (bkfs, ai2, fb2, pan2) = track_one_direction(
                    session,
                    &frames,
                    &luma_grids,
                    pb.idx,
                    &bwd_indices,
                    frame_w,
                    frame_h,
                    in_w,
                    in_h,
                    &pb.box_det,
                    &pb.sig,
                    mode,
                    Some((pa.idx, pa.x as f32, pa.y as f32)),
                    &[],
                    Some(track_gen),
                )?;
                total_ai += ai2;
                total_fb += fb2;
                total_pan += pan2;
                for (bi, kf) in bkfs {
                    bwd_map[bi] = Some(kf);
                }
            }

            let seg_kfs = blend_guided_segment(
                (pa.idx, pa.x, pa.y),
                (pb.idx, pb.x, pb.y),
                &fwd_map,
                &bwd_map,
                &frame_times,
            );
            if k == 0 {
                all_kfs.extend(seg_kfs);
            } else {
                all_kfs.extend(seg_kfs.into_iter().skip(1));
            }
        }

        // 3. Track forward after last pin
        let last_pin = &locked_pins[locked_pins.len() - 1];
        if last_pin.idx + 1 < frames.len() {
            let fwd_indices: Vec<usize> = ((last_pin.idx + 1)..frames.len()).collect();
            let (fwd_kfs, ai, fb, pan) = track_one_direction(
                session,
                &frames,
                &luma_grids,
                last_pin.idx,
                &fwd_indices,
                frame_w,
                frame_h,
                in_w,
                in_h,
                &last_pin.box_det,
                &last_pin.sig,
                mode,
                None,
                &[],
                Some(track_gen),
            )?;
            total_ai += ai;
            total_fb += fb;
            total_pan += pan;
            all_kfs.extend(fwd_kfs.into_iter().map(|(_, kf)| kf));
        }

        let mut smoothed = smooth_keyframes_zero_phase(all_kfs, 0.72);
        // Keep exact user ground-truth anchor pins intact
        for lp in &locked_pins {
            let target_t = (frame_times[lp.idx] * 1000.0).round() / 1000.0;
            if let Some(kf) = smoothed
                .iter_mut()
                .find(|k| (k.time - target_t).abs() < 0.002)
            {
                kf.x = lp.x;
                kf.y = lp.y;
            }
        }
        let ai_sec = t_ai.elapsed().as_secs_f64();

        Ok(SinglePlayerTrackResult {
            keyframes: smoothed,
            frames_processed: frames.len(),
            matched_ai_frames: total_ai,
            fallback_frames: total_fb,
            camera_pan_frames: total_pan,
            engine_info: format!(
                "Guided {} Pin · {} ({}x{} @ {:.0}fps) · ext {:.1}s · ai {:.1}s",
                locked_pins.len(),
                variant,
                frame_w,
                frame_h,
                sample_fps,
                extract_sec,
                ai_sec
            ),
            anchor_box: locked_pins.first().map(|p| p.box_det.clone()),
        })
    })
}

#[tauri::command]
pub async fn run_multi_player_tracking_onnx(
    app: tauri::AppHandle,
    input_path: String,
    start_sec: f64,
    end_sec: f64,
    fps: Option<f64>,
) -> Result<OnnxTrackingResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        run_multi_player_tracking_onnx_blocking(app, input_path, start_sec, end_sec, fps)
    })
    .await
    .map_err(|e| format!("AI worker terhenti: {}", e))?
}

fn run_multi_player_tracking_onnx_blocking(
    app: tauri::AppHandle,
    input_path: String,
    start_sec: f64,
    end_sec: f64,
    fps: Option<f64>,
) -> Result<OnnxTrackingResult, String> {
    let track_gen = begin_ai_tracking_job();
    let model_path = resolve_yolox_model_path(Some(&app))
        .ok_or_else(|| "Model ONNX yolo26s.onnx / yolo26m.onnx tidak ditemukan.".to_string())?;

    let frame_w = 1280u32;
    let frame_h = 720u32;
    let sample_fps = fps.unwrap_or(15.0).clamp(2.0, 24.0);
    let frames = ffmpeg::extract_rgb_frames(
        &input_path,
        start_sec,
        end_sec,
        sample_fps,
        frame_w,
        frame_h,
    )?;

    if frames.is_empty() {
        return Err("Tidak ada frame yang berhasil diekstrak dari rentang klip ini.".to_string());
    }
    if is_ai_tracking_cancelled(track_gen) {
        return Err("Pelacakan AI dibatalkan.".to_string());
    }

    let luma_grids: Vec<Vec<u8>> = frames
        .iter()
        .map(|(_, rgb)| downsample_luma_grid(rgb, frame_w, frame_h))
        .collect();

    let mut tracks: Vec<ActiveTrack> = Vec::new();
    let mut next_id = 1usize;

    with_yolox_session(&model_path, |session, in_w, in_h| {
        for (f_idx, (t, rgb)) in frames.iter().enumerate() {
            if is_ai_tracking_cancelled(track_gen) {
                return Err("Pelacakan AI dibatalkan.".to_string());
            }
            let (cam_dx, cam_dy) = if f_idx == 0 {
                (0.0, 0.0)
            } else {
                estimate_camera_pan(&luma_grids[f_idx - 1], &luma_grids[f_idx])
            };

            let dets = detect_rgb_frame_with_thresh(
                session, rgb, frame_w, frame_h, in_w, in_h, 0.20, 0.20,
            )?;

            let mut matched_track = vec![false; tracks.len()];
            let mut matched_det = vec![false; dets.len()];

            // Two-stage ByteTrack-style association: high-confidence detections first, then low-conf recovery
            for &(min_det_conf, max_missed_allow) in &[(0.38f32, 10usize), (0.20f32, 8usize)] {
                let mut candidates: Vec<(usize, usize, f32)> = Vec::new();
                for (ti, tr) in tracks.iter().enumerate() {
                    if matched_track[ti] || tr.missed_frames > max_missed_allow {
                        continue;
                    }
                    let pred_box = shift_box(&tr.last_box, cam_dx + tr.vx, cam_dy + tr.vy);
                    let gate_dist = (0.11 + 0.015 * (tr.missed_frames as f32)).min(0.22);
                    for (di, det) in dets.iter().enumerate() {
                        if matched_det[di] || tr.class_id != det.class_id {
                            continue;
                        }
                        if min_det_conf > 0.30 && det.confidence < min_det_conf {
                            continue;
                        }
                        let iou_val = box_iou_norm(&pred_box, det);
                        let dist = ((pred_box.foot_x - det.foot_x).powi(2)
                            + (pred_box.foot_y - det.foot_y).powi(2))
                        .sqrt();
                        if iou_val > 0.08 || dist < gate_dist {
                            let hist_sim = if det.class_id == 0 {
                                let dh = extract_torso_hist64(rgb, frame_w, frame_h, det);
                                bhattacharyya_sim(&tr.torso_hist, &dh)
                            } else {
                                0.5
                            };
                            if det.class_id == 0 && hist_sim < 0.42 && iou_val < 0.25 {
                                continue;
                            }
                            let score = iou_val * 1.6
                                + (gate_dist + 0.02 - dist).max(0.0) * 3.0
                                + hist_sim * 0.65;
                            candidates.push((ti, di, score));
                        }
                    }
                }
                candidates
                    .sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));

                for (ti, di, _) in candidates {
                    if matched_track[ti] || matched_det[di] {
                        continue;
                    }
                    matched_track[ti] = true;
                    matched_det[di] = true;

                    let det = &dets[di];
                    let tr = &mut tracks[ti];
                    let dt_frames = (tr.missed_frames + 1) as f32;
                    let raw_vx = ((det.foot_x - tr.last_box.foot_x) - cam_dx) / dt_frames;
                    let raw_vy = ((det.foot_y - tr.last_box.foot_y) - cam_dy) / dt_frames;
                    tr.vx = (0.45 * tr.vx + 0.55 * raw_vx).clamp(-0.09, 0.09);
                    tr.vy = (0.45 * tr.vy + 0.55 * raw_vy).clamp(-0.09, 0.09);
                    tr.last_box = det.clone();
                    tr.missed_frames = 0;
                    if det.class_id == 0 {
                        tr.torso_colors
                            .push(sample_torso_rgb(rgb, frame_w, frame_h, det));
                        let dh = extract_torso_hist64(rgb, frame_w, frame_h, det);
                        for b in 0..64 {
                            tr.torso_hist[b] = tr.torso_hist[b] * 0.88 + dh[b] * 0.12;
                        }
                    }
                    tr.keyframes.push(TrackingKeyframeDto {
                        time: *t,
                        x: det.foot_x as f64,
                        y: det.foot_y as f64,
                    });
                }
            }

            for (ti, tr) in tracks.iter_mut().enumerate() {
                if !matched_track[ti] {
                    tr.missed_frames += 1;
                    tr.last_box =
                        shift_box(&tr.last_box, cam_dx + tr.vx * 0.7, cam_dy + tr.vy * 0.7);
                    tr.vx *= 0.75;
                    tr.vy *= 0.75;
                }
            }

            for (di, det) in dets.iter().enumerate() {
                if matched_det[di] {
                    continue;
                }
                if det.class_id == 0 && det.confidence < 0.35 {
                    continue;
                }
                let mut torso_colors = Vec::new();
                let torso_hist = if det.class_id == 0 {
                    torso_colors.push(sample_torso_rgb(rgb, frame_w, frame_h, det));
                    extract_torso_hist64(rgb, frame_w, frame_h, det)
                } else {
                    [0.0f32; 64]
                };
                tracks.push(ActiveTrack {
                    id: next_id,
                    class_id: det.class_id,
                    last_box: det.clone(),
                    vx: 0.0,
                    vy: 0.0,
                    missed_frames: 0,
                    torso_colors,
                    torso_hist,
                    keyframes: vec![TrackingKeyframeDto {
                        time: *t,
                        x: det.foot_x as f64,
                        y: det.foot_y as f64,
                    }],
                });
                next_id += 1;
            }
        }
        Ok(())
    })?;

    let min_len = if frames.len() >= 4 { 3 } else { 1 };
    let mut player_tracks: Vec<ActiveTrack> = tracks
        .iter()
        .filter(|t| t.class_id == 0 && t.keyframes.len() >= min_len)
        .cloned_via_manual();
    player_tracks.sort_by(|a, b| b.keyframes.len().cmp(&a.keyframes.len()));
    player_tracks.truncate(10);

    let median_colors: Vec<[f32; 3]> = player_tracks
        .iter()
        .map(|t| {
            if t.torso_colors.is_empty() {
                [128.0, 128.0, 128.0]
            } else {
                let n = t.torso_colors.len() as f32;
                let mut s = [0.0f32; 3];
                for c in &t.torso_colors {
                    s[0] += c[0];
                    s[1] += c[1];
                    s[2] += c[2];
                }
                [s[0] / n, s[1] / n, s[2] / n]
            }
        })
        .collect();

    let team_assign = split_teams_2means(&median_colors);
    let mut final_tracks = Vec::new();
    let mut home_idx = 1usize;
    let mut away_idx = 1usize;

    for (idx, tr) in player_tracks.into_iter().enumerate() {
        let is_home = team_assign.get(idx).copied().unwrap_or(0) == 0;
        let (team, color, label) = if is_home {
            let l = format!("Pemain A{}", home_idx);
            home_idx += 1;
            ("home".to_string(), "#ef4444".to_string(), l)
        } else {
            let l = format!("Pemain B{}", away_idx);
            away_idx += 1;
            ("away".to_string(), "#3b82f6".to_string(), l)
        };

        final_tracks.push(MultiPlayerTrackDto {
            id: format!("onnx-p{}", tr.id),
            label,
            team,
            color,
            keyframes: smooth_keyframes_zero_phase(tr.keyframes, 0.55),
        });
    }

    if let Some(ball_tr) = tracks
        .into_iter()
        .filter(|t| t.class_id == 32 && t.keyframes.len() >= 2)
        .max_by_key(|t| t.keyframes.len())
    {
        final_tracks.push(MultiPlayerTrackDto {
            id: format!("onnx-ball-{}", ball_tr.id),
            label: "Bola Futsal".to_string(),
            team: "ball".to_string(),
            color: "#f59e0b".to_string(),
            keyframes: smooth_keyframes_zero_phase(ball_tr.keyframes, 0.65),
        });
    }

    Ok(OnnxTrackingResult {
        tracks: final_tracks,
        frames_processed: frames.len(),
        model_used: model_path.to_string_lossy().to_string(),
    })
}

trait CloneTrackVec {
    fn cloned_via_manual(self) -> Vec<ActiveTrack>;
}

impl<'a, I: Iterator<Item = &'a ActiveTrack>> CloneTrackVec for I {
    fn cloned_via_manual(self) -> Vec<ActiveTrack> {
        self.map(|t| ActiveTrack {
            id: t.id,
            class_id: t.class_id,
            last_box: t.last_box.clone(),
            vx: t.vx,
            vy: t.vy,
            missed_frames: t.missed_frames,
            torso_colors: t.torso_colors.clone(),
            torso_hist: t.torso_hist,
            keyframes: t.keyframes.clone(),
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_yolo26_loads_and_infers_dummy_frame() {
        let model_path = resolve_yolox_model_path(None)
            .expect("yolo26s.onnx / yolo26m.onnx harus tersedia di src-tauri/resources/models/");
        let (mut session, in_w, in_h, _ep) =
            load_yolox_session(&model_path).expect("gagal memuat session ONNX YOLO26");
        let dummy_rgb = vec![114u8; (in_w * in_h * 3) as usize];
        let dets = detect_rgb_frame(&mut session, &dummy_rgb, in_w, in_h, in_w, in_h)
            .expect("inferensi YOLO26 pada frame dummy gagal");
        assert!(dets.len() < 100);
    }

    #[test]
    fn test_decode_yolo26_e2e_rows_pixel_and_normalized() {
        // 1920x1080 letterboxed into 640x640 -> ratio = 1/3, pad_x = 0, pad_y = 140
        let ratio = 640.0f32 / 1920.0f32;
        let pad_y = (640.0f32 - 1080.0f32 * ratio) * 0.5;
        let pixel_rows = [
            // person (class 0) above threshold: un-letterboxes to x=[300..450], y=[180..600]
            100.0, 200.0, 150.0, 340.0, 0.85, 0.0,
            // sports ball (class 32) above ball_thresh=0.20: x=[900..930], y=[510..540]
            300.0, 310.0, 310.0, 320.0, 0.25, 32.0,
            // ignored class (class 2 = car)
            10.0, 150.0, 100.0, 300.0, 0.99, 2.0,
            // person below threshold
            200.0, 200.0, 240.0, 300.0, 0.15, 0.0,
        ];
        let dets_px = decode_yolo26_e2e_rows(
            &pixel_rows, 4, 640, 640, 1920.0, 1080.0, ratio, 0.0, pad_y, 0.30, 0.20,
        );
        assert_eq!(dets_px.len(), 2);
        assert_eq!(dets_px[0].class_id, 0);
        assert!((dets_px[0].x1 - 300.0).abs() < 0.01 && (dets_px[0].x2 - 450.0).abs() < 0.01);
        assert!((dets_px[0].y1 - 180.0).abs() < 0.01 && (dets_px[0].y2 - 600.0).abs() < 0.01);
        assert_eq!(dets_px[1].class_id, 32);
        assert!((dets_px[1].x1 - 900.0).abs() < 0.01 && (dets_px[1].y1 - 510.0).abs() < 0.01);

        let norm_rows = [
            100.0 / 640.0, 200.0 / 640.0, 150.0 / 640.0, 340.0 / 640.0, 0.90, 0.0,
        ];
        let dets_norm = decode_yolo26_e2e_rows(
            &norm_rows, 1, 640, 640, 1920.0, 1080.0, ratio, 0.0, pad_y, 0.30, 0.20,
        );
        assert_eq!(dets_norm.len(), 1);
        assert!((dets_norm[0].x1 - 300.0).abs() < 0.01 && (dets_norm[0].y2 - 600.0).abs() < 0.01);
    }

    #[test]
    fn test_zero_phase_smoothing_preserves_motion_without_lag() {
        let linear: Vec<TrackingKeyframeDto> = (0..=8)
            .map(|i| TrackingKeyframeDto {
                time: i as f64 * 0.1,
                x: 0.1 + (i as f64) * 0.08,
                y: 0.5,
            })
            .collect();
        let smoothed = smooth_keyframes_zero_phase(linear.clone(), 0.55);
        assert_eq!(smoothed.len(), linear.len());
        // Midpoint of a constant-velocity ramp must stay unbiased (no trailing lag)
        let mid = &smoothed[4];
        assert!(
            (mid.x - linear[4].x).abs() < 0.01,
            "Zero-phase midpoint lagged: got {}, expected {}",
            mid.x,
            linear[4].x
        );
    }

    #[test]
    fn test_camera_pan_estimation_static_and_panning() {
        let w = 240u32;
        let h = 136u32;
        // Checkerboard + court line texture so SAD gradient is sharp
        let mut rgb1 = vec![40u8; (w * h * 3) as usize];
        for py in 20..115 {
            for px in 30..210 {
                let idx = ((py * w + px) * 3) as usize;
                let v = if ((px / 12) + (py / 12)) % 2 == 0 {
                    190
                } else {
                    65
                };
                rgb1[idx] = v;
                rgb1[idx + 1] = v;
                rgb1[idx + 2] = v;
            }
        }
        let g1 = downsample_luma_grid(&rgb1, w, h);
        let (dx0, dy0) = estimate_camera_pan(&g1, &g1);
        assert_eq!((dx0, dy0), (0.0, 0.0), "Static frames should produce 0 pan");

        // Shift entire background by +6 pixels in 240x136 (+3 grid steps in 120x68)
        let mut rgb2 = vec![40u8; (w * h * 3) as usize];
        for py in 20..115 {
            for px in 30..210 {
                let dst_x = (px + 6).min(w - 1);
                let idx = ((py * w + dst_x) * 3) as usize;
                let v = if ((px / 12) + (py / 12)) % 2 == 0 {
                    190
                } else {
                    65
                };
                rgb2[idx] = v;
                rgb2[idx + 1] = v;
                rgb2[idx + 2] = v;
            }
        }
        let g2 = downsample_luma_grid(&rgb2, w, h);
        let (dx, dy) = estimate_camera_pan(&g1, &g2);
        assert!(
            dx > 0.015 && dx < 0.04,
            "Expected positive pan dx ~ 0.025, got {}",
            dx
        );
        assert!(dy.abs() < 0.02, "Expected near-zero pan dy, got {}", dy);

        // Wide fast broadcast pan (+18px in 240x136 -> ~9 grid steps)
        let mut rgb3 = vec![40u8; (w * h * 3) as usize];
        for py in 20..115 {
            for px in 30..200 {
                let dst_x = (px + 18).min(w - 1);
                let idx = ((py * w + dst_x) * 3) as usize;
                let v = if ((px / 12) + (py / 12)) % 2 == 0 {
                    190
                } else {
                    65
                };
                rgb3[idx] = v;
                rgb3[idx + 1] = v;
                rgb3[idx + 2] = v;
            }
        }
        let g3 = downsample_luma_grid(&rgb3, w, h);
        let (dx_wide, _dy_wide) = estimate_camera_pan(&g1, &g3);
        assert!(
            dx_wide > 0.055 && dx_wide < 0.095,
            "Expected wide pan dx ~ 0.075, got {}",
            dx_wide
        );
    }

    #[test]
    fn test_spatial_ncc_rejects_wrong_jersey_and_tracks_moving_player() {
        let w = 240u32;
        let h = 135u32;
        let draw_player = |buf: &mut [u8], x0: i32, y0: i32, jersey: [u8; 3], shorts: [u8; 3]| {
            for py in y0..(y0 + 54) {
                if py < 0 || py >= h as i32 {
                    continue;
                }
                for px in x0..(x0 + 22) {
                    if px < 0 || px >= w as i32 {
                        continue;
                    }
                    let idx = ((py as u32 * w + px as u32) * 3) as usize;
                    let rel_y = py - y0;
                    let col = if rel_y < 10 {
                        [210, 175, 145] // head
                    } else if rel_y < 30 {
                        jersey
                    } else {
                        shorts
                    };
                    buf[idx] = col[0];
                    buf[idx + 1] = col[1];
                    buf[idx + 2] = col[2];
                }
            }
        };

        let mut rgb1 = vec![24u8; (w * h * 3) as usize];
        draw_player(&mut rgb1, 60, 40, [0, 220, 245], [15, 25, 45]);
        let target_box = DetectedObject {
            x: 60.0 / w as f32,
            y: 40.0 / h as f32,
            w: 22.0 / w as f32,
            h: 54.0 / h as f32,
            foot_x: 71.0 / w as f32,
            foot_y: 94.0 / h as f32,
            confidence: 0.9,
            class_id: 0,
            label: "Pemain".to_string(),
        };
        let sig = build_player_signature(&rgb1, w, h, &target_box);

        // Frame 2: cyan target moved +8px right, red opponent moved near original x=60
        let mut rgb2 = vec![24u8; (w * h * 3) as usize];
        draw_player(&mut rgb2, 68, 42, [0, 220, 245], [15, 25, 45]);
        draw_player(&mut rgb2, 56, 40, [225, 35, 35], [220, 220, 220]);

        let wrong_cand = DetectedObject {
            x: 56.0 / w as f32,
            y: 40.0 / h as f32,
            w: 22.0 / w as f32,
            h: 54.0 / h as f32,
            foot_x: 67.0 / w as f32,
            foot_y: 94.0 / h as f32,
            confidence: 0.9,
            class_id: 0,
            label: "Pemain".to_string(),
        };
        let (wrong_color, wrong_spatial) = score_appearance(&rgb2, w, h, &wrong_cand, &sig);
        assert!(
            wrong_color < 0.45,
            "Opponent color sim should be rejected: {}",
            wrong_color
        );

        let pred_box = shift_box(&target_box, 0.01, 0.0);
        let (found, score) = local_spatial_ncc_fallback_search(&rgb2, w, h, &pred_box, &sig, 0.08)
            .expect("Spatial NCC should track moving cyan player and ignore red opponent");
        assert!(score > 0.55 && wrong_spatial >= 0.0);
        assert!(found.foot_x > target_box.foot_x);
    }

    #[test]
    fn test_guided_bridge_interpolation_passes_through_anchors() {
        let times = vec![0.0, 0.1, 0.2, 0.3, 0.4];
        let mut fwd = vec![None; 5];
        let mut bwd = vec![None; 5];
        fwd[1] = Some(TrackingKeyframeDto {
            time: 0.1,
            x: 0.20,
            y: 0.30,
        });
        bwd[1] = Some(TrackingKeyframeDto {
            time: 0.1,
            x: 0.24,
            y: 0.30,
        });
        fwd[2] = Some(TrackingKeyframeDto {
            time: 0.2,
            x: 0.30,
            y: 0.40,
        });
        bwd[2] = Some(TrackingKeyframeDto {
            time: 0.2,
            x: 0.34,
            y: 0.40,
        });

        let seg = blend_guided_segment((0, 0.10, 0.20), (4, 0.50, 0.60), &fwd, &bwd, &times);
        assert_eq!(seg.len(), 5);
        assert!((seg[0].x - 0.10).abs() < 1e-6 && (seg[0].y - 0.20).abs() < 1e-6);
        assert!((seg[4].x - 0.50).abs() < 1e-6 && (seg[4].y - 0.60).abs() < 1e-6);
        // At midpoint u=0.5, cosine blend is exact 50/50 average -> x=0.32
        assert!(
            (seg[2].x - 0.32).abs() < 1e-4,
            "Midpoint blend got {}",
            seg[2].x
        );
        // At index 3 where both maps are None, linear fallback yields x=0.40
        assert!((seg[3].x - 0.40).abs() < 1e-4);
    }

    #[test]
    fn test_yolox_s_sahi_on_real_futsal_screenshot() {
        let img_path = Path::new(
            r"C:\Users\Fahlefi Achmad Reza\.gemini\antigravity\brain\9b98d91f-4bae-4d5d-aa3b-0b8f2369424a\.user_uploaded\media_1795586744524_3c69cff1.jpg",
        );
        if !img_path.exists() {
            println!("Skipping screenshot test: fixture not found");
            return;
        }

        let ffmpeg_bin = ffmpeg::resolve_bin("ffmpeg");
        let out = std::process::Command::new(&ffmpeg_bin)
            .args([
                "-v",
                "error",
                "-i",
                &img_path.to_string_lossy(),
                "-vf",
                "scale=1920:1080",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgb24",
                "-",
            ])
            .output()
            .expect("gagal decode screenshot jpg dengan ffmpeg");
        assert!(out.status.success(), "ffmpeg decode screenshot gagal");
        let expected_bytes = (1920 * 1080 * 3) as usize;
        assert!(
            out.stdout.len() >= expected_bytes,
            "ukuran buffer RGB tidak cukup: {}",
            out.stdout.len()
        );

        let model_path = resolve_yolox_model_path(None).expect("model ONNX harus tersedia");
        println!("Using ONNX model: {}", model_path.display());
        let t0 = std::time::Instant::now();
        let dets = with_yolox_session(&model_path, |session, in_w, in_h| {
            detect_rgb_frame_sahi_tiled(
                session,
                &out.stdout[..expected_bytes],
                1920,
                1080,
                in_w,
                in_h,
                0.22,
                0.20,
            )
        })
        .expect("SAHI detection pada screenshot gagal");
        let elapsed_ms = t0.elapsed().as_millis();

        let players: Vec<&DetectedObject> = dets.iter().filter(|d| d.class_id == 0).collect();
        println!(
            "SAHI 1080p detected {} players (total {} objs) in {} ms",
            players.len(),
            dets.len(),
            elapsed_ms
        );
        for (idx, p) in players.iter().enumerate() {
            println!(
                "  #P{}: x={:.3} y={:.3} w={:.3} h={:.3} foot=({:.3},{:.3}) conf={:.3}",
                idx + 1,
                p.x,
                p.y,
                p.w,
                p.h,
                p.foot_x,
                p.foot_y,
                p.confidence
            );
        }

        let red_box_hit = players
            .iter()
            .any(|p| p.foot_x >= 0.64 && p.foot_x <= 0.72 && p.foot_y >= 0.64 && p.foot_y <= 0.77);
        assert!(
            players.len() >= 10,
            "Harap deteksi minimal 10 pemain di frame, dapat: {}",
            players.len()
        );
        assert!(
            red_box_hit,
            "Pemain biru di kotak merah (foot_x 0.64..0.72, foot_y 0.64..0.77) harus terdeteksi!"
        );
    }

    #[test]
    fn test_tracking_model_prefers_yolo26_and_closest_frame_idx() {
        let model = resolve_tracking_model_path(None).expect("model ONNX tracking harus ada");
        let fname = model
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        assert!(
            fname.contains("yolo26"),
            "Expected yolo26*.onnx preferred for interactive tracking, got {}",
            fname
        );

        let frames = vec![(10.0, vec![]), (10.5, vec![]), (11.0, vec![])];
        assert_eq!(find_closest_frame_idx(&frames, 10.6), 1);
        assert_eq!(find_closest_frame_idx(&frames, 9.5), 0);
        assert_eq!(find_closest_frame_idx(&frames, 12.0), 2);

        // Floor anchor pan tracking preserves count and monotonic timestamps on static grids
        let static_grid = vec![128u8; 96 * 54];
        let grids = vec![static_grid.clone(), static_grid.clone(), static_grid];
        let kfs = track_floor_anchor_by_camera_pan(&frames, &grids, 1, 0.5, 0.4, "both");
        assert_eq!(kfs.len(), 3);
        assert!((kfs[1].x - 0.5).abs() < 1e-4 && (kfs[1].y - 0.4).abs() < 1e-4);

        let threads = recommended_onnx_intra_threads();
        assert!(threads >= 1 && threads <= 4);
    }

    #[test]
    fn test_kalman2d_tracks_cutback_and_recovers_occlusion() {
        let mut kf = Kalman2D::new(0.20, 0.50);
        // Move right steadily with pan
        for i in 1..=6 {
            kf.predict(0.005, 0.0, 0);
            kf.update(0.20 + i as f32 * 0.025, 0.50, 0.00018, 0.085);
        }
        assert!(kf.vx > 0.012, "Kalman vx should learn rightward motion: {}", kf.vx);
        // 3 occluded frames coast along velocity then damp smoothly
        let pre_x = kf.x;
        for m in 1..=3 {
            kf.predict(0.005, 0.0, m);
        }
        assert!(kf.x > pre_x + 0.03, "Kalman should coast forward during brief occlusion");
        // Cutback reversal left
        for _ in 1..=6 {
            kf.predict(0.0, 0.0, 0);
            let target = kf.x - 0.022;
            kf.update(target, 0.50, 0.00018, 0.085);
        }
        assert!(kf.vx < -0.005, "Kalman vx should reverse on cutback: {}", kf.vx);
    }

    #[test]
    fn test_appearance_bank_preserves_diverse_angles() {
        let mk_tmpl = |phase: f32| {
            let mut r = [0.0f32; SPATIAL_LEN];
            let mut g = [0.0f32; SPATIAL_LEN];
            let mut b = [0.0f32; SPATIAL_LEN];
            for i in 0..SPATIAL_LEN {
                let x = i as f32 * 0.35 + phase;
                r[i] = x.sin();
                g[i] = (x * 1.3 + 0.7).cos();
                b[i] = (x * 0.7 - 0.5).sin();
            }
            let r_std = zero_mean_and_std(&mut r);
            let g_std = zero_mean_and_std(&mut g);
            let b_std = zero_mean_and_std(&mut b);
            SpatialPatchTemplate { r, g, b, r_std, g_std, b_std }
        };
        let t0 = mk_tmpl(0.0);
        let t_dup = mk_tmpl(0.05);
        let t1 = mk_tmpl(2.1);
        let t2 = mk_tmpl(4.2);
        let t3 = mk_tmpl(6.0);
        let mut bank = vec![t0];
        maybe_push_appearance_bank(&mut bank, &t_dup);
        assert_eq!(bank.len(), 1, "Near-duplicate pose should not fill bank");
        maybe_push_appearance_bank(&mut bank, &t1);
        maybe_push_appearance_bank(&mut bank, &t2);
        maybe_push_appearance_bank(&mut bank, &t3);
        maybe_push_appearance_bank(&mut bank, &mk_tmpl(8.1));
        assert!(bank.len() >= 2 && bank.len() <= MAX_APPEARANCE_BANK);
    }

    #[test]
    fn test_ai_track_generation_cancel_token() {
        let g1 = begin_ai_tracking_job();
        assert!(!is_ai_tracking_cancelled(g1));
        cancel_active_ai_tracking();
        assert!(is_ai_tracking_cancelled(g1));
        let g2 = begin_ai_tracking_job();
        assert!(!is_ai_tracking_cancelled(g2));
        assert!(is_ai_tracking_cancelled(g1));
    }

    #[test]
    fn test_exclusive_joint_assignment_prevents_vertex_collapse() {
        let mut cands = vec![
            (0usize, 0usize, 0.92f32),
            (1usize, 0usize, 0.89f32), // wants det 0 too, must NOT collapse onto det 0
            (0usize, 1usize, 0.65f32),
            (1usize, 1usize, 0.72f32),
        ];
        let assigned = assign_exclusive_pairs(&mut cands);
        assert_eq!(assigned.len(), 2);
        assert!(assigned.contains(&(0, 0)));
        assert!(assigned.contains(&(1, 1)));
    }

    #[test]
    fn test_four_part_signature_distinguishes_teammates_by_shoes_and_hair() {
        let fw = 128u32;
        let fh = 128u32;
        let draw = |hair: [u8; 3], shoes: [u8; 3]| {
            let mut rgb = vec![30u8; (fw * fh * 3) as usize];
            for y in 16..112 {
                let rel = (y - 16) as f32 / 96.0;
                let col = if rel < 0.18 {
                    hair
                } else if rel < 0.52 {
                    [240, 140, 180] // identical pink jersey
                } else if rel < 0.82 {
                    [20, 30, 55] // identical dark shorts
                } else {
                    shoes
                };
                for x in 40..88 {
                    let i = ((y * fw + x) * 3) as usize;
                    rgb[i] = col[0];
                    rgb[i + 1] = col[1];
                    rgb[i + 2] = col[2];
                }
            }
            rgb
        };
        let b = DetectedObject {
            x: 40.0 / 128.0,
            y: 16.0 / 128.0,
            w: 48.0 / 128.0,
            h: 96.0 / 128.0,
            foot_x: 0.5,
            foot_y: 112.0 / 128.0,
            confidence: 0.9,
            class_id: 0,
            label: "Pemain".to_string(),
        };
        let p_a = draw([20, 20, 20], [250, 230, 30]); // dark hair, yellow shoes
        let p_b = draw([230, 200, 120], [25, 220, 80]); // blonde hair, green shoes
        let sig_a = build_player_signature(&p_a, fw, fh, &b);
        let (sim_same, _) = score_appearance(&p_a, fw, fh, &b, &sig_a);
        let (sim_other, _) = score_appearance(&p_b, fw, fh, &b, &sig_a);
        assert!(
            sim_same > sim_other + 0.20,
            "4-part signature must separate identical-jersey teammates: same={:.3}, other={:.3}",
            sim_same,
            sim_other
        );
    }

    #[test]
    fn test_hsv_hist_separates_pastel_pink_from_white_jersey() {
        let solid = |col: [u8; 3]| -> Vec<u8> {
            let mut buf = vec![0u8; 16 * 16 * 3];
            for px in buf.chunks_exact_mut(3) {
                px.copy_from_slice(&col);
            }
            buf
        };
        let pink1 = extract_patch_hist64(&solid([239, 194, 230]), 16, 16, 0, 0, 16, 16);
        let pink2 = extract_patch_hist64(&solid([223, 175, 244]), 16, 16, 0, 0, 16, 16);
        let white = extract_patch_hist64(&solid([209, 220, 246]), 16, 16, 0, 0, 16, 16);
        let opp_sim = bhattacharyya_sim(&pink1, &white);
        let team_sim = bhattacharyya_sim(&pink1, &pink2);
        assert!(opp_sim < 0.35, "pink vs white must separate: {}", opp_sim);
        assert!(team_sim > 0.70, "pink vs pink must stay high: {}", team_sim);
    }

    #[test]
    fn test_zero_phase_smoothing_does_not_bleed_across_time_gaps() {
        let kfs = vec![
            TrackingKeyframeDto { time: 0.0, x: 0.20, y: 0.5 },
            TrackingKeyframeDto { time: 0.1, x: 0.20, y: 0.5 },
            TrackingKeyframeDto { time: 0.2, x: 0.20, y: 0.5 },
            TrackingKeyframeDto { time: 0.7, x: 0.80, y: 0.5 },
            TrackingKeyframeDto { time: 0.8, x: 0.80, y: 0.5 },
        ];
        let smoothed = smooth_keyframes_zero_phase(kfs, 0.72);
        assert!(
            (smoothed[2].x - 0.20).abs() < 0.01,
            "smoothing must not bleed across 0.5s gap: got {}",
            smoothed[2].x
        );
    }

    #[test]
    fn test_scanline_bg_subtraction_separates_pink_and_white_on_blue_floor() {
        let fw = 160u32;
        let fh = 120u32;
        let draw_scene = |jersey: [u8; 3]| -> Vec<u8> {
            let mut rgb = vec![0u8; (fw * fh * 3) as usize];
            for y in 0..fh {
                let bg = if (16..34).contains(&y) {
                    [210u8, 55, 95] // red sideline strip behind upper shoulders
                } else {
                    [110u8, 155, 240] // bright blue futsal court
                };
                for x in 0..fw {
                    let i = ((y * fw + x) * 3) as usize;
                    rgb[i] = bg[0];
                    rgb[i + 1] = bg[1];
                    rgb[i + 2] = bg[2];
                }
            }
            // Narrow 18px player inside a 36px YOLO box (x=62..98, y=16..88) -> ~55% background.
            for y in 16..88 {
                let rel = (y - 16) as f32 / 72.0;
                let col = if rel < 0.16 {
                    [40, 35, 35]
                } else if rel < 0.56 {
                    jersey
                } else if rel < 0.84 {
                    jersey
                } else {
                    [225, 225, 225]
                };
                for x in 71..89 {
                    let i = ((y * fw + x) * 3) as usize;
                    rgb[i] = col[0];
                    rgb[i + 1] = col[1];
                    rgb[i + 2] = col[2];
                }
            }
            rgb
        };
        let b = DetectedObject {
            x: 62.0 / fw as f32,
            y: 16.0 / fh as f32,
            w: 36.0 / fw as f32,
            h: 72.0 / fh as f32,
            foot_x: 80.0 / fw as f32,
            foot_y: 88.0 / fh as f32,
            confidence: 0.9,
            class_id: 0,
            label: "Pemain".to_string(),
        };
        let f_pink1 = draw_scene([211, 184, 235]);
        let f_pink2 = draw_scene([200, 164, 229]);
        let f_white = draw_scene([193, 192, 230]);
        let c1 = extract_torso_fg_chroma(&f_pink1, fw, fh, &b);
        let c2 = extract_torso_fg_chroma(&f_pink2, fw, fh, &b);
        let cw = extract_torso_fg_chroma(&f_white, fw, fh, &b);
        let d_same = chroma_dist2(c1, c2);
        let d_opp = chroma_dist2(c1, cw);
        assert!(d_same < 18.0, "same-team chroma dist too high: {}", d_same);
        assert!(d_opp > 25.0, "opp-team chroma dist too low: {}", d_opp);

        let sig = build_player_signature(&f_pink1, fw, fh, &b);
        let (pink_same, _) = score_appearance(&f_pink2, fw, fh, &b, &sig);
        let (pink_vs_white, _) = score_appearance(&f_white, fw, fh, &b, &sig);
        assert!(
            pink_same >= 0.70,
            "pink vs pink must stay high on blue floor: {}",
            pink_same
        );
        assert!(
            pink_same > pink_vs_white + 0.20,
            "pink must clearly outscore white on blue floor: same={}, opp={}",
            pink_same,
            pink_vs_white
        );
    }

    #[test]
    fn test_team_chroma_2means_clusters_pink_vs_white_and_flags_cross_team() {
        let chromas = vec![
            [35.0, -65.0],
            [27.0, -51.0],
            [31.0, -58.0],
            [1.0, -38.0],
            [5.0, -32.0],
            [3.0, -35.0],
        ];
        let centroids = split_chroma_2means(&chromas).expect("must separate pink vs white teams");
        let pink_team = classify_team_chroma([30.0, -56.0], Some(centroids));
        let white_team = classify_team_chroma([2.0, -36.0], Some(centroids));
        assert!(pink_team.is_some() && white_team.is_some() && pink_team != white_team);
        assert!(is_opposite_team_chroma(pink_team, [2.0, -36.0], Some(centroids)));
        assert!(!is_opposite_team_chroma(pink_team, [28.0, -54.0], Some(centroids)));
    }

    #[test]
    fn test_frame_edge_detection_and_bytetrack_stage_assignment() {
        let edge_box = DetectedObject {
            x: 0.01,
            y: 0.40,
            w: 0.05,
            h: 0.14,
            foot_x: 0.035,
            foot_y: 0.54,
            confidence: 0.9,
            class_id: 0,
            label: "Pemain".to_string(),
        };
        let center_box = DetectedObject {
            x: 0.45,
            y: 0.40,
            w: 0.05,
            h: 0.14,
            foot_x: 0.475,
            foot_y: 0.54,
            confidence: 0.9,
            class_id: 0,
            label: "Pemain".to_string(),
        };
        assert!(is_near_frame_edge(&edge_box));
        assert!(!is_near_frame_edge(&center_box));

        let mut cands = vec![(0usize, 1usize, 0.85f32), (1, 1, 0.80), (1, 2, 0.60), (0, 2, 0.40)];
        let assigned = assign_exclusive_pairs(&mut cands);
        assert_eq!(assigned.len(), 2);
        assert!(assigned.contains(&(0, 1)));
        assert!(assigned.contains(&(1, 2)));
    }
}
