use crate::ai_tracker::{
    detect_rgb_frame_sahi_tiled, detect_rgb_frame_with_thresh, letterbox_bilinear_nchw,
    resolve_yolox_model_path, with_yolox_session, DetectedObject,
};
use crate::ffmpeg;
use base64::prelude::*;
use ort::session::Session;
use ort::value::Tensor;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use tauri::{Emitter, Manager};

const YOLO26_SEG_MODEL_NAME: &str = "yolo26s-seg.onnx";
const SEG_MODEL_NAME: &str = "u2netp.onnx";
static SEG_SESSION_CACHE: OnceLock<Mutex<Option<(PathBuf, Session, u32, u32, bool)>>> =
    OnceLock::new();

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SegModelStatus {
    pub available: bool,
    pub model_path: Option<String>,
    pub engine: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerSilhouetteMaskDto {
    pub time: f64,
    pub width: u32,
    pub height: u32,
    pub alpha_base64: String,
    pub player_count: usize,
    pub boxes: Vec<DetectedObject>,
}

pub fn resolve_seg_model_path(app: Option<&tauri::AppHandle>) -> Option<PathBuf> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for model_name in [YOLO26_SEG_MODEL_NAME, SEG_MODEL_NAME] {
        if let Some(handle) = app {
            if let Ok(res_dir) = handle.path().resource_dir() {
                for rel in [
                    format!("resources/models/{}", model_name),
                    format!("models/{}", model_name),
                    model_name.to_string(),
                ] {
                    let p = res_dir.join(rel);
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }

        for p in [
            manifest_dir.join(format!("resources/models/{}", model_name)),
            PathBuf::from(format!("src-tauri/resources/models/{}", model_name)),
            PathBuf::from(format!("resources/models/{}", model_name)),
        ] {
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

fn is_yolo_seg_session(model_path: &Path, session: &Session) -> bool {
    let fname = model_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    session.outputs().len() >= 2 || (fname.contains("yolo") && fname.contains("seg"))
}

fn load_seg_session(model_path: &Path) -> Result<(Session, u32, u32, bool), String> {
    let (session, _ep) = crate::ai_tracker::build_accelerated_session(model_path)?;
    let is_yolo_seg = is_yolo_seg_session(model_path, &session);

    let (mut in_h, mut in_w) = if is_yolo_seg {
        (640u32, 640u32)
    } else {
        (320u32, 320u32)
    };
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

    Ok((session, in_w, in_h, is_yolo_seg))
}

pub(crate) fn with_seg_session<T, F>(model_path: &Path, f: F) -> Result<T, String>
where
    F: FnOnce(&mut Session, u32, u32, bool) -> Result<T, String>,
{
    let cache_lock = SEG_SESSION_CACHE.get_or_init(|| Mutex::new(None));
    let mut guard = cache_lock
        .lock()
        .map_err(|_| "Mutex cache ONNX segmentasi terkunci".to_string())?;
    let needs_reload = match guard.as_ref() {
        Some((cached_path, _, _, _, _)) => cached_path != model_path,
        None => true,
    };
    if needs_reload {
        let (sess, in_w, in_h, is_yolo_seg) = load_seg_session(model_path)?;
        *guard = Some((model_path.to_path_buf(), sess, in_w, in_h, is_yolo_seg));
    }
    let (_, session, in_w, in_h, is_yolo_seg) = guard
        .as_mut()
        .ok_or_else(|| "Gagal mengambil session cache segmentasi".to_string())?;
    f(session, *in_w, *in_h, *is_yolo_seg)
}

fn box_iou_obj(a: &DetectedObject, b: &DetectedObject) -> f32 {
    let x1 = a.x.max(b.x);
    let y1 = a.y.max(b.y);
    let x2 = (a.x + a.w).min(b.x + b.w);
    let y2 = (a.y + a.h).min(b.y + b.h);
    let inter = (x2 - x1).max(0.0) * (y2 - y1).max(0.0);
    let union = (a.w * a.h + b.w * b.h - inter).max(1e-6);
    inter / union
}

#[allow(clippy::too_many_arguments)]
fn compose_yolo_seg_masks(
    selected_with_coeffs: &[(&DetectedObject, &[f32])],
    protos: &[f32],
    proto_c: usize,
    proto_h: usize,
    proto_w: usize,
    in_w: u32,
    in_h: u32,
    pad_x: f32,
    pad_y: f32,
    ratio: f32,
    frame_w: u32,
    frame_h: u32,
    mask_w: u32,
    mask_h: u32,
) -> Vec<u8> {
    let mut mask = vec![0u8; (mask_w * mask_h) as usize];
    if proto_c == 0
        || proto_h == 0
        || proto_w == 0
        || in_w == 0
        || in_h == 0
        || mask_w == 0
        || mask_h == 0
        || selected_with_coeffs.is_empty()
    {
        return mask;
    }

    let proto_plane = proto_h * proto_w;
    if protos.len() < proto_c * proto_plane {
        return mask;
    }
    let fw_f = frame_w as f32;
    let fh_f = frame_h as f32;
    let pw_scale = proto_w as f32 / in_w as f32;
    let ph_scale = proto_h as f32 / in_h as f32;
    let pw_max = (proto_w - 1) as f32;
    let ph_max = (proto_h - 1) as f32;

    for &(obj, coeffs) in selected_with_coeffs {
        if coeffs.len() < proto_c {
            continue;
        }
        let (nx1, ny1, nx2, ny2) = compute_tight_bounds(obj);
        let mx1 = ((nx1 * mask_w as f32).floor() as i32).clamp(0, mask_w as i32 - 1) as u32;
        let my1 = ((ny1 * mask_h as f32).floor() as i32).clamp(0, mask_h as i32 - 1) as u32;
        let mx2 = ((nx2 * mask_w as f32).ceil() as i32).clamp(mx1 as i32 + 1, mask_w as i32) as u32;
        let my2 = ((ny2 * mask_h as f32).ceil() as i32).clamp(my1 as i32 + 1, mask_h as i32) as u32;

        for my in my1..my2 {
            let fy = ((my as f32 + 0.5) / mask_h as f32) * fh_f;
            let py = ((fy * ratio + pad_y) * ph_scale - 0.5).clamp(0.0, ph_max);
            let y0 = py.floor() as usize;
            let y1 = (y0 + 1).min(proto_h - 1);
            let wy = py - y0 as f32;
            let wy0 = 1.0 - wy;

            for mx in mx1..mx2 {
                let fx = ((mx as f32 + 0.5) / mask_w as f32) * fw_f;
                let px = ((fx * ratio + pad_x) * pw_scale - 0.5).clamp(0.0, pw_max);
                let x0 = px.floor() as usize;
                let x1 = (x0 + 1).min(proto_w - 1);
                let wx = px - x0 as f32;
                let wx0 = 1.0 - wx;

                let w00 = wy0 * wx0;
                let w01 = wy0 * wx;
                let w10 = wy * wx0;
                let w11 = wy * wx;
                let i00 = y0 * proto_w + x0;
                let i01 = y0 * proto_w + x1;
                let i10 = y1 * proto_w + x0;
                let i11 = y1 * proto_w + x1;

                let mut logit = 0.0f32;
                for k in 0..proto_c {
                    let base = k * proto_plane;
                    let pv = protos[base + i00] * w00
                        + protos[base + i01] * w01
                        + protos[base + i10] * w10
                        + protos[base + i11] * w11;
                    logit += coeffs[k] * pv;
                }
                let p = 1.0 / (1.0 + (-logit).exp());
                let soft = if p <= 0.35 {
                    0.0
                } else if p >= 0.60 {
                    1.0
                } else {
                    let t = (p - 0.35) / 0.25;
                    t * t * (3.0 - 2.0 * t)
                };
                let a_u8 = (soft * 255.0).round().clamp(0.0, 255.0) as u8;
                let idx = (my * mask_w + mx) as usize;
                if a_u8 > mask[idx] {
                    mask[idx] = a_u8;
                }
            }
        }
    }

    mask
}

#[allow(clippy::too_many_arguments)]
fn segment_frame_yolo26_seg_1pass(
    seg_session: &mut Session,
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    in_w: u32,
    in_h: u32,
    mask_w: u32,
    mask_h: u32,
    roi_boxes: Option<&[[f32; 4]]>,
    max_players: usize,
) -> Result<(Vec<u8>, Vec<DetectedObject>), String> {
    let input_name = seg_session
        .inputs()
        .first()
        .map(|i| i.name().to_string())
        .unwrap_or_else(|| "images".to_string());

    let (nchw, ratio, pad_x, pad_y) = letterbox_bilinear_nchw(
        rgb, frame_w, frame_h, in_w, in_h, false, true, true, 114.0 / 255.0,
    );

    let tensor = Tensor::from_array((
        [1usize, 3usize, in_h as usize, in_w as usize],
        nchw.into_boxed_slice(),
    ))
    .map_err(|e| format!("Gagal membuat tensor YOLO26-Seg: {}", e))?;

    let outputs = seg_session
        .run(ort::inputs![input_name.as_str() => tensor])
        .map_err(|e| format!("Inferensi YOLO26-Seg gagal: {}", e))?;

    if outputs.len() < 2 {
        return Err(format!(
            "YOLO26-Seg diharapkan memiliki 2 output (det + proto), dapat {}",
            outputs.len()
        ));
    }

    let (det_shape, det_data) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| format!("Gagal membaca output deteksi YOLO26-Seg: {}", e))?;
    let (proto_shape, proto_data) = outputs[1]
        .try_extract_tensor::<f32>()
        .map_err(|e| format!("Gagal membaca output prototipe YOLO26-Seg: {}", e))?;

    let pdims: Vec<usize> = proto_shape.iter().map(|&d| d as usize).collect();
    let (proto_c, proto_h, proto_w) = if pdims.len() == 4 {
        (pdims[1], pdims[2], pdims[3])
    } else if pdims.len() == 3 {
        (pdims[0], pdims[1], pdims[2])
    } else {
        return Err(format!("Bentuk proto YOLO26-Seg tidak dikenali: {:?}", pdims));
    };

    let ddims: Vec<usize> = det_shape.iter().map(|&d| d as usize).collect();
    let (rows, cols) = if ddims.len() == 3 {
        (ddims[1], ddims[2])
    } else if ddims.len() == 2 {
        (ddims[0], ddims[1])
    } else {
        return Err(format!("Bentuk det YOLO26-Seg tidak dikenali: {:?}", ddims));
    };

    let fw = frame_w as f32;
    let fh = frame_h as f32;
    let iw = in_w as f32;
    let ih = in_h as f32;

    let mut parsed: Vec<(DetectedObject, Vec<f32>)> = Vec::new();

    if cols == 6 + proto_c {
        // End-to-end YOLO26-Seg: [1, N, 6 + proto_c] => [x1, y1, x2, y2, score, cls, c0..c_{K-1}]
        let mut max_coord = 0.0f32;
        for i in 0..rows {
            let b = i * cols;
            if det_data[b + 4] > 0.05 {
                max_coord = max_coord.max(det_data[b + 2]).max(det_data[b + 3]);
            }
        }
        let is_norm = max_coord > 0.0 && max_coord <= 1.5;

        for i in 0..rows {
            let b = i * cols;
            let conf = det_data[b + 4];
            let cls = det_data[b + 5].round() as i32;
            if (cls != 0 && cls != 32) || (cls == 0 && conf < 0.22) || (cls == 32 && conf < 0.20) {
                continue;
            }
            let (rx1, ry1, rx2, ry2) = if is_norm {
                (
                    det_data[b] * iw,
                    det_data[b + 1] * ih,
                    det_data[b + 2] * iw,
                    det_data[b + 3] * ih,
                )
            } else {
                (det_data[b], det_data[b + 1], det_data[b + 2], det_data[b + 3])
            };
            let x1 = ((rx1 - pad_x) / ratio).clamp(0.0, fw);
            let y1 = ((ry1 - pad_y) / ratio).clamp(0.0, fh);
            let x2 = ((rx2 - pad_x) / ratio).clamp(0.0, fw);
            let y2 = ((ry2 - pad_y) / ratio).clamp(0.0, fh);
            if x2 - x1 < 4.0 || y2 - y1 < 4.0 {
                continue;
            }
            let obj = DetectedObject {
                x: x1 / fw,
                y: y1 / fh,
                w: (x2 - x1) / fw,
                h: (y2 - y1) / fh,
                foot_x: (x1 + x2) * 0.5 / fw,
                foot_y: y2 / fh,
                confidence: conf,
                class_id: cls,
                label: if cls == 0 { "Pemain" } else { "Bola" }.to_string(),
            };
            let coeffs = det_data[b + 6..b + 6 + proto_c].to_vec();
            parsed.push((obj, coeffs));
        }
    } else if rows > 4 + proto_c && cols >= 1 {
        // Standard YOLO-Seg: [1, 4 + C + proto_c, N] with cx, cy, w, h + class probs + mask coeffs
        let num_classes = rows - 4 - proto_c;
        let mut raw_cands: Vec<(DetectedObject, Vec<f32>)> = Vec::new();
        for j in 0..cols {
            let p_conf = det_data[4 * cols + j];
            let b_conf = if num_classes > 32 {
                det_data[(4 + 32) * cols + j]
            } else {
                0.0
            };
            let (cls, conf) = if p_conf >= 0.22 && p_conf >= b_conf {
                (0i32, p_conf)
            } else if b_conf >= 0.20 {
                (32i32, b_conf)
            } else {
                continue;
            };
            let cx = det_data[j];
            let cy = det_data[cols + j];
            let bw = det_data[2 * cols + j];
            let bh = det_data[3 * cols + j];
            let x1 = ((cx - bw * 0.5 - pad_x) / ratio).clamp(0.0, fw);
            let y1 = ((cy - bh * 0.5 - pad_y) / ratio).clamp(0.0, fh);
            let x2 = ((cx + bw * 0.5 - pad_x) / ratio).clamp(0.0, fw);
            let y2 = ((cy + bh * 0.5 - pad_y) / ratio).clamp(0.0, fh);
            if x2 - x1 < 4.0 || y2 - y1 < 4.0 {
                continue;
            }
            let obj = DetectedObject {
                x: x1 / fw,
                y: y1 / fh,
                w: (x2 - x1) / fw,
                h: (y2 - y1) / fh,
                foot_x: (x1 + x2) * 0.5 / fw,
                foot_y: y2 / fh,
                confidence: conf,
                class_id: cls,
                label: if cls == 0 { "Pemain" } else { "Bola" }.to_string(),
            };
            let mut coeffs = Vec::with_capacity(proto_c);
            for k in 0..proto_c {
                coeffs.push(det_data[(4 + num_classes + k) * cols + j]);
            }
            raw_cands.push((obj, coeffs));
        }
        raw_cands.sort_by(|a, b| {
            b.0.confidence
                .partial_cmp(&a.0.confidence)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        for cand in raw_cands {
            let suppressed = parsed
                .iter()
                .any(|kept| kept.0.class_id == cand.0.class_id && box_iou_obj(&kept.0, &cand.0) > 0.45);
            if !suppressed {
                parsed.push(cand);
            }
        }
    } else {
        return Err(format!(
            "Layout deteksi YOLO26-Seg tidak didukung: rows={}, cols={}, proto_c={}",
            rows, cols, proto_c
        ));
    }

    let boxes: Vec<DetectedObject> = parsed.iter().map(|(o, _)| o.clone()).collect();
    let selected_objs = select_person_boxes_for_segmentation(&boxes, roi_boxes, max_players);
    let selected_with_coeffs: Vec<(&DetectedObject, &[f32])> = selected_objs
        .iter()
        .filter_map(|sel| {
            parsed
                .iter()
                .find(|(o, _)| (o.x - sel.x).abs() < 1e-6 && (o.y - sel.y).abs() < 1e-6 && (o.confidence - sel.confidence).abs() < 1e-6)
                .map(|(o, c)| (o, c.as_slice()))
        })
        .collect();

    let alpha = compose_yolo_seg_masks(
        &selected_with_coeffs,
        proto_data,
        proto_c,
        proto_h,
        proto_w,
        in_w,
        in_h,
        pad_x,
        pad_y,
        ratio,
        frame_w,
        frame_h,
        mask_w,
        mask_h,
    );

    Ok((alpha, boxes))
}

fn compute_tight_bounds(obj: &DetectedObject) -> (f32, f32, f32, f32) {
    let pad_x = obj.w * 0.14;
    let pad_y = obj.h * 0.08;
    let x1 = (obj.x - pad_x).clamp(0.0, 0.99);
    let y1 = (obj.y - pad_y).clamp(0.0, 0.99);
    let x2 = (obj.x + obj.w + pad_x).clamp(x1 + 0.005, 1.0);
    let y2 = (obj.y + obj.h + pad_y).clamp(y1 + 0.005, 1.0);
    (x1, y1, x2, y2)
}

pub fn select_person_boxes_for_segmentation<'a>(
    boxes: &'a [DetectedObject],
    roi_boxes: Option<&[[f32; 4]]>,
    max_people: usize,
) -> Vec<&'a DetectedObject> {
    let mut filtered: Vec<&'a DetectedObject> = boxes
        .iter()
        .filter(|b| b.class_id == 0 && b.w >= 0.004 && b.h >= 0.008)
        .filter(|b| {
            let Some(rois) = roi_boxes else {
                return true;
            };
            if rois.is_empty() {
                return true;
            }
            let bx2 = b.x + b.w;
            let by2 = b.y + b.h;
            rois.iter()
                .any(|&[rx1, ry1, rx2, ry2]| b.x <= rx2 && bx2 >= rx1 && b.y <= ry2 && by2 >= ry1)
        })
        .collect();
    filtered.sort_by(|a, b| {
        b.confidence
            .partial_cmp(&a.confidence)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    filtered.truncate(max_people);
    filtered
}

pub fn segment_players_on_rgb_frame(
    seg_session: &mut Session,
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    boxes: &[DetectedObject],
    mask_w: u32,
    mask_h: u32,
    in_w: u32,
    in_h: u32,
) -> Result<Vec<u8>, String> {
    let selected: Vec<&DetectedObject> = boxes.iter().filter(|b| b.class_id == 0).collect();
    segment_selected_players_on_rgb_frame(
        seg_session,
        rgb,
        frame_w,
        frame_h,
        &selected,
        mask_w,
        mask_h,
        in_w,
        in_h,
    )
}

fn segment_selected_players_on_rgb_frame(
    seg_session: &mut Session,
    rgb: &[u8],
    frame_w: u32,
    frame_h: u32,
    selected_boxes: &[&DetectedObject],
    mask_w: u32,
    mask_h: u32,
    in_w: u32,
    in_h: u32,
) -> Result<Vec<u8>, String> {
    let mut mask = vec![0u8; (mask_w * mask_h) as usize];
    if frame_w < 2
        || frame_h < 2
        || mask_w == 0
        || mask_h == 0
        || in_w == 0
        || in_h == 0
        || selected_boxes.is_empty()
    {
        return Ok(mask);
    }

    let input_name = seg_session
        .inputs()
        .first()
        .map(|i| i.name().to_string())
        .unwrap_or_else(|| "input.1".to_string());

    let plane_size = (in_w * in_h) as usize;
    let fw_f = frame_w as f32;
    let fh_f = frame_h as f32;
    let fw_max = (frame_w - 1) as f32;
    let fh_max = (frame_h - 1) as f32;

    for &obj in selected_boxes {
        if obj.class_id != 0 {
            continue;
        }
        let bx = obj.x * fw_f;
        let by = obj.y * fh_f;
        let bw = obj.w * fw_f;
        let bh = obj.h * fh_f;
        if bw < 4.0 || bh < 6.0 {
            continue;
        }

        // Aspect-ratio-preserving square crop centered on player
        let cx = bx + bw * 0.5;
        let cy = by + bh * 0.5;
        let side = (bw * 1.75).max(bh * 1.32).max(24.0);
        let crop_x1 = cx - side * 0.5;
        let crop_y1 = cy - side * 0.5;

        // Bilinearly sample square crop into 1 x 3 x in_h x in_w RGB NCHW with ImageNet norm
        let mut nchw = vec![0.0f32; plane_size * 3];
        for ry in 0..in_h {
            let src_y = (crop_y1 + ((ry as f32 + 0.5) / in_h as f32) * side - 0.5).clamp(0.0, fh_max);
            let y0 = src_y.floor() as u32;
            let y1 = (y0 + 1).min(frame_h - 1);
            let wy = src_y - y0 as f32;
            let wy0 = 1.0 - wy;

            for rx in 0..in_w {
                let src_x =
                    (crop_x1 + ((rx as f32 + 0.5) / in_w as f32) * side - 0.5).clamp(0.0, fw_max);
                let x0 = src_x.floor() as u32;
                let x1 = (x0 + 1).min(frame_w - 1);
                let wx = src_x - x0 as f32;
                let wx0 = 1.0 - wx;

                let i00 = ((y0 * frame_w + x0) * 3) as usize;
                let i01 = ((y0 * frame_w + x1) * 3) as usize;
                let i10 = ((y1 * frame_w + x0) * 3) as usize;
                let i11 = ((y1 * frame_w + x1) * 3) as usize;

                let w00 = wy0 * wx0;
                let w01 = wy0 * wx;
                let w10 = wy * wx0;
                let w11 = wy * wx;

                let r = rgb[i00] as f32 * w00
                    + rgb[i01] as f32 * w01
                    + rgb[i10] as f32 * w10
                    + rgb[i11] as f32 * w11;
                let g = rgb[i00 + 1] as f32 * w00
                    + rgb[i01 + 1] as f32 * w01
                    + rgb[i10 + 1] as f32 * w10
                    + rgb[i11 + 1] as f32 * w11;
                let b = rgb[i00 + 2] as f32 * w00
                    + rgb[i01 + 2] as f32 * w01
                    + rgb[i10 + 2] as f32 * w10
                    + rgb[i11 + 2] as f32 * w11;

                let dst = (ry * in_w + rx) as usize;
                nchw[dst] = (r / 255.0 - 0.485) / 0.229;
                nchw[plane_size + dst] = (g / 255.0 - 0.456) / 0.224;
                nchw[plane_size * 2 + dst] = (b / 255.0 - 0.406) / 0.225;
            }
        }

        let tensor = Tensor::from_array((
            [1usize, 3usize, in_h as usize, in_w as usize],
            nchw.into_boxed_slice(),
        ))
        .map_err(|e| format!("Gagal membuat tensor segmentasi U2NetP: {}", e))?;

        let outputs = seg_session
            .run(ort::inputs![input_name.as_str() => tensor])
            .map_err(|e| format!("Inferensi U2NetP gagal: {}", e))?;

        let (shape, data) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("Gagal membaca output tensor U2NetP: {}", e))?;

        let dims: Vec<usize> = shape.iter().map(|&d| d as usize).collect();
        let (out_h, out_w) = if dims.len() == 4 {
            (dims[2], dims[3])
        } else if dims.len() == 3 {
            (dims[1], dims[2])
        } else {
            return Err(format!("Bentuk output U2NetP tidak dikenali: {:?}", dims));
        };

        let out_plane = out_h * out_w;
        let mut raw_min = f32::INFINITY;
        let mut raw_max = f32::NEG_INFINITY;
        for &v in &data[..out_plane] {
            if v < raw_min {
                raw_min = v;
            }
            if v > raw_max {
                raw_max = v;
            }
        }
        let needs_sigmoid = raw_min < -0.01 || raw_max > 1.01;

        let mut probs = vec![0.0f32; out_plane];
        let mut min_v = f32::INFINITY;
        let mut max_v = f32::NEG_INFINITY;
        for i in 0..out_plane {
            let p = if needs_sigmoid {
                1.0 / (1.0 + (-data[i]).exp())
            } else {
                data[i]
            };
            probs[i] = p;
            if p < min_v {
                min_v = p;
            }
            if p > max_v {
                max_v = p;
            }
        }

        if max_v < 0.20 {
            continue;
        }
        let span_v = (max_v - min_v).max(1e-5);

        let mut crop_alpha = vec![0.0f32; out_plane];
        for i in 0..out_plane {
            let p = ((probs[i] - min_v) / span_v).clamp(0.0, 1.0);
            let soft = if p <= 0.30 {
                0.0
            } else if p >= 0.65 {
                1.0
            } else {
                let t = (p - 0.30) / 0.35;
                t * t * (3.0 - 2.0 * t)
            };
            crop_alpha[i] = soft * 255.0;
        }

        // Composite ONLY inside the player's tight padded bounding box onto mask_w x mask_h
        let (nx1, ny1, nx2, ny2) = compute_tight_bounds(obj);
        let mx1 = ((nx1 * mask_w as f32).floor() as i32).clamp(0, mask_w as i32 - 1) as u32;
        let my1 = ((ny1 * mask_h as f32).floor() as i32).clamp(0, mask_h as i32 - 1) as u32;
        let mx2 = ((nx2 * mask_w as f32).ceil() as i32).clamp(mx1 as i32 + 1, mask_w as i32) as u32;
        let my2 = ((ny2 * mask_h as f32).ceil() as i32).clamp(my1 as i32 + 1, mask_h as i32) as u32;

        let ow_max = (out_w.saturating_sub(1)) as f32;
        let oh_max = (out_h.saturating_sub(1)) as f32;

        for my in my1..my2 {
            let fy = ((my as f32 + 0.5) / mask_h as f32) * fh_f;
            let cy_f = (((fy - crop_y1) / side) * out_h as f32 - 0.5).clamp(0.0, oh_max);
            let y0 = cy_f.floor() as usize;
            let y1 = (y0 + 1).min(out_h - 1);
            let wy = cy_f - y0 as f32;
            let wy0 = 1.0 - wy;

            for mx in mx1..mx2 {
                let fx = ((mx as f32 + 0.5) / mask_w as f32) * fw_f;
                let cx_f = (((fx - crop_x1) / side) * out_w as f32 - 0.5).clamp(0.0, ow_max);
                let x0 = cx_f.floor() as usize;
                let x1 = (x0 + 1).min(out_w - 1);
                let wx = cx_f - x0 as f32;
                let wx0 = 1.0 - wx;

                let a = crop_alpha[y0 * out_w + x0] * (wy0 * wx0)
                    + crop_alpha[y0 * out_w + x1] * (wy0 * wx)
                    + crop_alpha[y1 * out_w + x0] * (wy * wx0)
                    + crop_alpha[y1 * out_w + x1] * (wy * wx);
                let a_u8 = a.round().clamp(0.0, 255.0) as u8;
                let idx = (my * mask_w + mx) as usize;
                if a_u8 > mask[idx] {
                    mask[idx] = a_u8;
                }
            }
        }
    }

    Ok(mask)
}

#[tauri::command]
pub async fn check_seg_model_status(app: tauri::AppHandle) -> Result<SegModelStatus, String> {
    tauri::async_runtime::spawn_blocking(move || check_seg_model_status_blocking(app))
        .await
        .map_err(|e| format!("AI worker terhenti: {}", e))
}

fn check_seg_model_status_blocking(app: tauri::AppHandle) -> SegModelStatus {
    match resolve_seg_model_path(Some(&app)) {
        Some(path) => match with_seg_session(&path, |_, in_w, in_h, is_yolo_seg| Ok((in_w, in_h, is_yolo_seg))) {
            Ok((in_w, in_h, is_yolo_seg)) => SegModelStatus {
                available: true,
                model_path: Some(path.to_string_lossy().to_string()),
                engine: if is_yolo_seg {
                    format!("YOLO26-S Seg ONNX ({}x{} · 1-Pass)", in_w, in_h)
                } else {
                    format!("U2NetP ONNX ({}x{})", in_w, in_h)
                },
            },
            Err(err) => SegModelStatus {
                available: false,
                model_path: Some(format!("Error: {}", err)),
                engine: "Seg ONNX (gagal dimuat)".to_string(),
            },
        },
        None => SegModelStatus {
            available: false,
            model_path: None,
            engine: "Seg ONNX (belum ditemukan)".to_string(),
        },
    }
}

#[tauri::command]
pub async fn segment_players_in_frame_onnx(
    app: tauri::AppHandle,
    input_path: String,
    time_sec: f64,
) -> Result<PlayerSilhouetteMaskDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        segment_players_in_frame_onnx_blocking(app, input_path, time_sec)
    })
    .await
    .map_err(|e| format!("AI worker terhenti: {}", e))?
}

fn segment_players_in_frame_onnx_blocking(
    app: tauri::AppHandle,
    input_path: String,
    time_sec: f64,
) -> Result<PlayerSilhouetteMaskDto, String> {
    let seg_path = resolve_seg_model_path(Some(&app))
        .ok_or_else(|| "Model segmentasi YOLO26-S Seg / U2NetP ONNX tidak ditemukan.".to_string())?;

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
    let (actual_t, rgb) = frames
        .first()
        .ok_or_else(|| "Gagal mengekstrak frame untuk segmentasi.".to_string())?;

    let is_yolo_seg = with_seg_session(&seg_path, |_, _, _, y| Ok(y))?;
    if is_yolo_seg {
        let mask_w = 640u32;
        let mask_h = 360u32;
        let (alpha, boxes) = with_seg_session(&seg_path, |seg_session, seg_w, seg_h, _| {
            segment_frame_yolo26_seg_1pass(
                seg_session, rgb, frame_w, frame_h, seg_w, seg_h, mask_w, mask_h, None, 20,
            )
        })?;
        let player_count = boxes.iter().filter(|b| b.class_id == 0).count();
        return Ok(PlayerSilhouetteMaskDto {
            time: *actual_t,
            width: mask_w,
            height: mask_h,
            alpha_base64: BASE64_STANDARD.encode(&alpha),
            player_count,
            boxes,
        });
    }

    let yolox_path = resolve_yolox_model_path(Some(&app))
        .ok_or_else(|| "Model deteksi pemain ONNX (yolo26s.onnx / yolo26m.onnx) tidak ditemukan.".to_string())?;
    let mask_w = 480u32;
    let mask_h = 270u32;
    let boxes = with_yolox_session(&yolox_path, |session, in_w, in_h| {
        detect_rgb_frame_sahi_tiled(session, rgb, frame_w, frame_h, in_w, in_h, 0.22, 0.20)
    })?;
    let player_count = boxes.iter().filter(|b| b.class_id == 0).count();

    let alpha = with_seg_session(&seg_path, |seg_session, seg_w, seg_h, _| {
        segment_players_on_rgb_frame(
            seg_session,
            rgb,
            frame_w,
            frame_h,
            &boxes,
            mask_w,
            mask_h,
            seg_w,
            seg_h,
        )
    })?;

    Ok(PlayerSilhouetteMaskDto {
        time: *actual_t,
        width: mask_w,
        height: mask_h,
        alpha_base64: BASE64_STANDARD.encode(&alpha),
        player_count,
        boxes,
    })
}

#[tauri::command]
pub async fn segment_players_range_onnx(
    app: tauri::AppHandle,
    input_path: String,
    start_sec: f64,
    end_sec: f64,
    fps: Option<f64>,
    roi_boxes: Option<Vec<[f32; 4]>>,
    max_players: Option<usize>,
) -> Result<Vec<PlayerSilhouetteMaskDto>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        segment_players_range_onnx_blocking(
            app,
            input_path,
            start_sec,
            end_sec,
            fps,
            roi_boxes,
            max_players,
        )
    })
    .await
    .map_err(|e| format!("AI worker terhenti: {}", e))?
}

fn segment_players_range_onnx_blocking(
    app: tauri::AppHandle,
    input_path: String,
    start_sec: f64,
    end_sec: f64,
    fps: Option<f64>,
    roi_boxes: Option<Vec<[f32; 4]>>,
    max_players: Option<usize>,
) -> Result<Vec<PlayerSilhouetteMaskDto>, String> {
    if ffmpeg::is_export_cancelled() {
        return Err("Ekspor dibatalkan oleh pengguna.".to_string());
    }
    let seg_path = resolve_seg_model_path(Some(&app))
        .ok_or_else(|| "Model segmentasi YOLO26-S Seg / U2NetP ONNX tidak ditemukan.".to_string())?;
    let is_yolo_seg = with_seg_session(&seg_path, |_, _, _, y| Ok(y))?;

    let frame_w = 1280u32;
    let frame_h = 720u32;
    let cap_players = max_players.unwrap_or(12).clamp(1, 30);
    let roi_slice = roi_boxes.as_deref();

    if is_yolo_seg {
        let mask_w = 640u32;
        let mask_h = 360u32;
        let sample_fps = fps.unwrap_or(15.0).clamp(1.0, 20.0);
        let frames = ffmpeg::extract_rgb_frames(
            &input_path,
            start_sec,
            end_sec,
            sample_fps,
            frame_w,
            frame_h,
        )?;
        return with_seg_session(&seg_path, |seg_session, seg_w, seg_h, _| {
            let mut out = Vec::with_capacity(frames.len());
            let total = frames.len();
            for (idx, (t, rgb)) in frames.iter().enumerate() {
                if ffmpeg::is_export_cancelled() {
                    return Err("Ekspor dibatalkan oleh pengguna.".to_string());
                }
                let (alpha, boxes) = segment_frame_yolo26_seg_1pass(
                    seg_session,
                    rgb,
                    frame_w,
                    frame_h,
                    seg_w,
                    seg_h,
                    mask_w,
                    mask_h,
                    roi_slice,
                    cap_players,
                )?;
                let player_count = select_person_boxes_for_segmentation(&boxes, roi_slice, cap_players).len();
                out.push(PlayerSilhouetteMaskDto {
                    time: *t,
                    width: mask_w,
                    height: mask_h,
                    alpha_base64: BASE64_STANDARD.encode(&alpha),
                    player_count,
                    boxes,
                });
                let _ = app.emit(
                    "seg-progress",
                    serde_json::json!({ "current": idx + 1, "total": total }),
                );
            }
            Ok(out)
        });
    }

    let yolox_path = resolve_yolox_model_path(Some(&app))
        .ok_or_else(|| "Model deteksi pemain ONNX (yolo26s.onnx / yolo26m.onnx) tidak ditemukan.".to_string())?;
    let mask_w = 480u32;
    let mask_h = 270u32;
    let sample_fps = fps.unwrap_or(6.0).clamp(1.0, 8.0);

    let frames = ffmpeg::extract_rgb_frames(
        &input_path,
        start_sec,
        end_sec,
        sample_fps,
        frame_w,
        frame_h,
    )?;

    let mut frame_boxes: Vec<(f64, Vec<DetectedObject>)> = Vec::with_capacity(frames.len());
    with_yolox_session(&yolox_path, |session, in_w, in_h| {
        for (t, rgb) in &frames {
            if ffmpeg::is_export_cancelled() {
                return Err("Ekspor dibatalkan oleh pengguna.".to_string());
            }
            let boxes = detect_rgb_frame_with_thresh(
                session, rgb, frame_w, frame_h, in_w, in_h, 0.22, 0.20,
            )?;
            frame_boxes.push((*t, boxes));
        }
        Ok(())
    })?;

    with_seg_session(&seg_path, |seg_session, seg_w, seg_h, _| {
        let mut out = Vec::with_capacity(frames.len());
        let total = frames.len();
        for (idx, (_, rgb)) in frames.iter().enumerate() {
            if ffmpeg::is_export_cancelled() {
                return Err("Ekspor dibatalkan oleh pengguna.".to_string());
            }
            let (t, boxes) = &frame_boxes[idx];
            let selected = select_person_boxes_for_segmentation(boxes, roi_slice, cap_players);
            let player_count = selected.len();
            let alpha = segment_selected_players_on_rgb_frame(
                seg_session,
                rgb,
                frame_w,
                frame_h,
                &selected,
                mask_w,
                mask_h,
                seg_w,
                seg_h,
            )?;
            out.push(PlayerSilhouetteMaskDto {
                time: *t,
                width: mask_w,
                height: mask_h,
                alpha_base64: BASE64_STANDARD.encode(&alpha),
                player_count,
                boxes: boxes.clone(),
            });
            let _ = app.emit(
                "seg-progress",
                serde_json::json!({ "current": idx + 1, "total": total }),
            );
        }
        Ok(out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_u2netp_on_real_futsal_screenshot() {
        let img_path = Path::new(
            r"C:\Users\Fahlefi Achmad Reza\.gemini\antigravity\brain\9b98d91f-4bae-4d5d-aa3b-0b8f2369424a\.user_uploaded\media_1795586744524_3c69cff1.jpg",
        );
        if !img_path.exists() {
            println!("Skipping screenshot segmentation test: fixture not found");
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
        assert!(out.stdout.len() >= expected_bytes);
        let rgb = &out.stdout[..expected_bytes];

        let yolox_path = resolve_yolox_model_path(None).expect("YOLOX model harus ada");
        let seg_path = resolve_seg_model_path(None).expect("U2NetP model harus ada");

        let dets = with_yolox_session(&yolox_path, |session, in_w, in_h| {
            detect_rgb_frame_sahi_tiled(session, rgb, 1920, 1080, in_w, in_h, 0.22, 0.20)
        })
        .expect("SAHI detection gagal");
        let players: Vec<DetectedObject> = dets.into_iter().filter(|d| d.class_id == 0).collect();
        assert!(players.len() >= 8, "Minimal 8 pemain terdeteksi, dapat: {}", players.len());

        let mask_w = 480u32;
        let mask_h = 270u32;
        let t0 = std::time::Instant::now();
        let mask = with_seg_session(&seg_path, |seg_session, seg_w, seg_h, _| {
            segment_players_on_rgb_frame(
                seg_session,
                rgb,
                1920,
                1080,
                &players,
                mask_w,
                mask_h,
                seg_w,
                seg_h,
            )
        })
        .expect("Segmentasi U2NetP gagal");
        let elapsed_ms = t0.elapsed().as_millis();

        let nonzero = mask.iter().filter(|&&a| a >= 64).count();
        let masked_ratio = nonzero as f64 / mask.len() as f64;
        println!(
            "U2NetP: {} players segmented into {}x{} in {} ms (masked_ratio={:.2}%)",
            players.len(),
            mask_w,
            mask_h,
            elapsed_ms,
            masked_ratio * 100.0
        );
        assert!(
            masked_ratio > 0.003 && masked_ratio < 0.20,
            "Rasio area siluet tidak wajar: {:.4}",
            masked_ratio
        );

        let mut core_sum = 0u64;
        let mut core_cnt = 0u64;
        for p in &players {
            let x1 = ((p.x + p.w * 0.30) * mask_w as f32).round().clamp(0.0, mask_w as f32 - 1.0) as u32;
            let x2 = ((p.x + p.w * 0.70) * mask_w as f32).round().clamp(x1 as f32 + 1.0, mask_w as f32) as u32;
            let y1 = ((p.y + p.h * 0.25) * mask_h as f32).round().clamp(0.0, mask_h as f32 - 1.0) as u32;
            let y2 = ((p.y + p.h * 0.80) * mask_h as f32).round().clamp(y1 as f32 + 1.0, mask_h as f32) as u32;
            for my in y1..y2 {
                for mx in x1..x2 {
                    core_sum += mask[(my * mask_w + mx) as usize] as u64;
                    core_cnt += 1;
                }
            }
        }
        let core_mean = if core_cnt > 0 { core_sum as f64 / core_cnt as f64 } else { 0.0 };
        println!("U2NetP core player alpha mean: {:.1}", core_mean);
        assert!(core_mean >= 80.0, "Alpha tengah tubuh pemain terlalu rendah: {:.1}", core_mean);

        let mut glossy_checked = false;
        'outer: for gy in 180..220u32 {
            let ny = gy as f32 / mask_h as f32;
            for gx in 210..290u32 {
                let nx = gx as f32 / mask_w as f32;
                let inside_any = players.iter().any(|p| {
                    let (x1, y1, x2, y2) = compute_tight_bounds(p);
                    nx >= x1 && nx <= x2 && ny >= y1 && ny <= y2
                });
                if !inside_any {
                    let val = mask[(gy * mask_w + gx) as usize];
                    assert_eq!(val, 0, "Pantulan lantai di luar kotak pemain harus bernilai 0, dapat {}", val);
                    glossy_checked = true;
                    break 'outer;
                }
            }
        }
        assert!(glossy_checked, "Harus ada titik lantai mengilap di luar bounding box pemain");
    }

    #[test]
    fn test_select_person_boxes_filters_roi_and_caps_count() {
        let mk = |x: f32, y: f32, conf: f32, class_id: i32| DetectedObject {
            x,
            y,
            w: 0.05,
            h: 0.12,
            foot_x: x + 0.025,
            foot_y: y + 0.12,
            confidence: conf,
            class_id,
            label: "Pemain".to_string(),
        };
        let boxes = vec![
            mk(0.10, 0.40, 0.95, 0), // outside ROI
            mk(0.42, 0.45, 0.65, 0), // inside ROI
            mk(0.45, 0.48, 0.90, 0), // inside ROI (highest conf inside ROI)
            mk(0.47, 0.46, 0.80, 0), // inside ROI
            mk(0.44, 0.47, 0.99, 1), // non-person class_id
        ];
        let rois = [[0.38f32, 0.38f32, 0.58f32, 0.66f32]];
        let picked = select_person_boxes_for_segmentation(&boxes, Some(&rois), 2);
        assert_eq!(picked.len(), 2);
        assert!((picked[0].confidence - 0.90).abs() < 1e-6);
        assert!((picked[1].confidence - 0.80).abs() < 1e-6);
    }

    #[test]
    fn test_yolo26_seg_mask_composition_math() {
        let obj = DetectedObject {
            x: 0.40,
            y: 0.30,
            w: 0.20,
            h: 0.40,
            foot_x: 0.50,
            foot_y: 0.70,
            confidence: 0.95,
            class_id: 0,
            label: "Pemain".to_string(),
        };
        let proto_c = 2usize;
        let proto_h = 8usize;
        let proto_w = 8usize;
        let mut protos = vec![0.0f32; proto_c * proto_h * proto_w];
        // Make center region strongly positive in channel 0
        for y in 2..6 {
            for x in 3..5 {
                protos[y * proto_w + x] = 4.0;
            }
        }
        let coeffs = [1.5f32, 0.0f32];
        let mask = compose_yolo_seg_masks(
            &[(&obj, &coeffs)],
            &protos,
            proto_c,
            proto_h,
            proto_w,
            640,
            640,
            0.0,
            140.0,
            0.5,
            1280,
            720,
            64,
            36,
        );
        assert_eq!(mask.len(), 64 * 36);
        let center_val = mask[18 * 64 + 32];
        let corner_val = mask[0];
        assert_eq!(center_val, 255, "Center inside player mask should be opaque, got {}", center_val);
        assert_eq!(corner_val, 0, "Outside tight box should remain 0, got {}", corner_val);
    }

    #[test]
    fn test_yolo26_seg_loads_and_infers_dummy_frame() {
        let path = resolve_seg_model_path(None).expect("seg model should resolve");
        let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or_default();
        println!("Testing seg model: {}", fname);
        assert!(fname.contains("yolo26s-seg"), "Expected yolo26s-seg.onnx preferred, got {}", fname);
        let rgb = vec![120u8; 640 * 360 * 3];
        let t0 = std::time::Instant::now();
        let (alpha, boxes) = with_seg_session(&path, |sess, in_w, in_h, is_yolo| {
            assert!(is_yolo, "Session must be detected as YOLO-Seg");
            println!(
                "YOLO26-Seg input={}x{}, outputs={}",
                in_w,
                in_h,
                sess.outputs().len()
            );
            segment_frame_yolo26_seg_1pass(sess, &rgb, 640, 360, in_w, in_h, 640, 360, None, 12)
        })
        .expect("YOLO26-Seg 1-pass inference should succeed");
        println!(
            "YOLO26-Seg dummy inference: {} boxes in {:.1}ms",
            boxes.len(),
            t0.elapsed().as_secs_f64() * 1000.0
        );
        assert_eq!(alpha.len(), 640 * 360);
    }
}
