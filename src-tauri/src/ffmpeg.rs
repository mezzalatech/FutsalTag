use base64::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::Emitter;

static TEMP_NONCE_COUNTER: AtomicU64 = AtomicU64::new(1);

fn unique_temp_nonce() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let seq = TEMP_NONCE_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{}_{}_{}", ms, std::process::id(), seq)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration: f64,
    pub has_audio: bool,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub audio_profile: Option<String>,
    pub audio_sample_rate: u32,
    pub audio_channels: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioCompatResult {
    pub playable_path: String,
    pub playable_url: Option<String>,
    pub converted: bool,
    pub has_audio: bool,
    pub audio_codec: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FreezeStopSpec {
    pub time: f64,
    pub duration: f64,
    pub overlay_base64: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeedSegmentSpec {
    pub start_sec: f64,
    pub end_sec: f64,
    pub rate: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatermarkSpec {
    pub image_base64: String,
    pub position: String,
    pub opacity: f64,
    pub scale_ratio: f64,
}

/// Normalize explicit multi freeze-frame stops or fall back to single legacy freeze parameters.
fn normalize_freeze_stops(
    stops: Option<Vec<FreezeStopSpec>>,
    fallback_time: f64,
    fallback_dur: f64,
    fallback_overlay: Option<String>,
    start_sec: f64,
    end_sec: f64,
) -> Vec<FreezeStopSpec> {
    if let Some(list) = stops {
        if !list.is_empty() {
            let mut valid: Vec<FreezeStopSpec> = list
                .into_iter()
                .filter(|s| s.duration >= 0.2)
                .map(|mut s| {
                    s.time = s.time.clamp(start_sec, end_sec);
                    s
                })
                .collect();
            valid.sort_by(|a, b| a.time.total_cmp(&b.time));
            let mut deduped: Vec<FreezeStopSpec> = Vec::with_capacity(valid.len());
            for stop in valid {
                if let Some(prev) = deduped.last() {
                    if (stop.time - prev.time).abs() <= 0.05 {
                        continue;
                    }
                }
                deduped.push(stop);
            }
            return deduped;
        }
    }
    if fallback_dur >= 0.2 {
        return vec![FreezeStopSpec {
            time: fallback_time.clamp(start_sec, end_sec),
            duration: fallback_dur,
            overlay_base64: fallback_overlay,
        }];
    }
    Vec::new()
}

fn render_freeze_segment_ffmpeg(
    input_path: &str,
    freeze_sec: f64,
    pause_duration: f64,
    overlay_path: Option<&PathBuf>,
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
    camera_zoom: Option<[f64; 3]>,
    out_file_path: &str,
) -> Result<(), String> {
    let (vcodec, vflags) = encoder_flags_for_dimensions(out_w, out_h);
    let zoom_vf = build_camera_zoom_vf(out_w, out_h, camera_zoom);
    let (fit_w, fit_h, off_x, off_y) = fit_dimensions_in_box(src_w, src_h, out_w, out_h);

    let mut args = vec![
        "-y".into(),
        "-accurate_seek".into(),
        "-ss".into(),
        format!("{:.3}", freeze_sec.max(0.0)),
        "-i".into(),
        input_path.to_string(),
    ];

    if let Some(op) = overlay_path {
        let fc = format!(
            "[0:v]trim=end_frame=1,setpts=PTS-STARTPTS,scale={fw}:{fh}:flags=lanczos,pad={w}:{h}:{ox}:{oy},setsar=1,tpad=stop_mode=clone:stop_duration={pd:.3},fps=30,format=rgb24[bg];[1:v]scale={fw}:{fh}:flags=lanczos,format=rgba[fg];[bg][fg]overlay={ox}:{oy}:format=rgb:shortest=1{zoom},fps=30,format=yuv420p[v]",
            fw = fit_w,
            fh = fit_h,
            w = out_w,
            h = out_h,
            ox = off_x,
            oy = off_y,
            zoom = zoom_vf,
            pd = pause_duration
        );
        args.extend([
            "-loop".into(),
            "1".into(),
            "-i".into(),
            op.to_string_lossy().to_string(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "anullsrc=channel_layout=stereo:sample_rate=44100".into(),
            "-filter_complex".into(),
            fc,
            "-map".into(),
            "[v]".into(),
            "-map".into(),
            "2:a:0".into(),
        ]);
    } else {
        let vf = format!(
            "trim=end_frame=1,setpts=PTS-STARTPTS,scale={fw}:{fh}:flags=lanczos,pad={w}:{h}:{ox}:{oy},setsar=1,tpad=stop_mode=clone:stop_duration={pd:.3}{zoom},fps=30,format=yuv420p",
            fw = fit_w,
            fh = fit_h,
            w = out_w,
            h = out_h,
            ox = off_x,
            oy = off_y,
            zoom = zoom_vf,
            pd = pause_duration
        );
        args.extend([
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "anullsrc=channel_layout=stereo:sample_rate=44100".into(),
            "-vf".into(),
            vf,
            "-map".into(),
            "0:v:0".into(),
            "-map".into(),
            "1:a:0".into(),
        ]);
    }

    args.extend([
        "-t".into(),
        format!("{:.3}", pause_duration),
        "-c:v".into(),
        vcodec.into(),
    ]);
    for f in vflags {
        args.push(f.into());
    }
    args.extend([
        "-c:a".into(),
        "aac".into(),
        "-ar".into(),
        "44100".into(),
        "-ac".into(),
        "2".into(),
        "-b:a".into(),
        "128k".into(),
        out_file_path.to_string(),
    ]);

    run_ffmpeg(&args)?;
    Ok(())
}

struct TempCleanup(Vec<PathBuf>);

impl Drop for TempCleanup {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = fs::remove_file(p);
        }
    }
}

static FFMPEG_BIN_CACHE: OnceLock<String> = OnceLock::new();
static FFPROBE_BIN_CACHE: OnceLock<String> = OnceLock::new();

pub(crate) fn is_runnable_bin(path: &Path, probe_arg: &str) -> bool {
    path.exists()
        && silent_command(&path.to_string_lossy())
            .arg(probe_arg)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
}

pub fn resolve_bin(name: &str) -> String {
    let env_key = match name {
        "ffmpeg" => Some("FUTSALTAG_FFMPEG"),
        "ffprobe" => Some("FUTSALTAG_FFPROBE"),
        _ => None,
    };
    if let Some(key) = env_key {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() && is_runnable_bin(Path::new(trimmed), "-version") {
                return trimmed.to_string();
            }
        }
    }

    match name {
        "ffmpeg" => return FFMPEG_BIN_CACHE.get_or_init(|| resolve_bin_uncached("ffmpeg")).clone(),
        "ffprobe" => return FFPROBE_BIN_CACHE.get_or_init(|| resolve_bin_uncached("ffprobe")).clone(),
        _ => resolve_bin_uncached(name),
    }
}

fn resolve_bin_uncached(name: &str) -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for candidate in [
                dir.join(name),
                dir.join(format!("{}.exe", name)),
                dir.join("resources").join("bin").join(name),
                dir.join("resources").join("bin").join(format!("{}.exe", name)),
                dir.join("resources").join("bin-macos").join(name),
                dir.join("bin").join(name),
                dir.join("bin").join(format!("{}.exe", name)),
            ] {
                if is_runnable_bin(&candidate, "-version") {
                    return candidate.to_string_lossy().to_string();
                }
            }
            if let Some(contents_dir) = dir.parent() {
                let mac_res = contents_dir.join("Resources");
                for candidate in [
                    mac_res.join("resources").join("bin-macos").join(name),
                    mac_res.join("resources").join("bin").join(name),
                    mac_res.join("bin-macos").join(name),
                    mac_res.join("bin").join(name),
                ] {
                    if is_runnable_bin(&candidate, "-version") {
                        return candidate.to_string_lossy().to_string();
                    }
                }
            }
        }
    }

    let manifest_res = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources");
    for candidate in [
        manifest_res.join("bin").join(name),
        manifest_res.join("bin").join(format!("{}.exe", name)),
        manifest_res.join("bin-macos").join(name),
    ] {
        if is_runnable_bin(&candidate, "-version") {
            return candidate.to_string_lossy().to_string();
        }
    }

    for prefix in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
        let p = Path::new(prefix).join(name);
        if is_runnable_bin(&p, "-version") {
            return p.to_string_lossy().to_string();
        }
    }

    name.to_string()
}

pub(crate) fn silent_command(program: &str) -> Command {
    #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
    let mut cmd = Command::new(program);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd
}

static ENCODER_CACHE: OnceLock<(&'static str, Vec<&'static str>)> = OnceLock::new();

pub fn detect_video_encoder() -> (&'static str, Vec<&'static str>) {
    ENCODER_CACHE
        .get_or_init(|| {
            let ffmpeg = resolve_bin("ffmpeg");
            let encoders_out = silent_command(&ffmpeg)
                .args(["-hide_banner", "-encoders"])
                .output();
            let list_txt = match encoders_out {
                Ok(out) => String::from_utf8_lossy(&out.stdout).to_string(),
                Err(_) => String::new(),
            };

            if cfg!(target_os = "macos") && list_txt.contains("h264_videotoolbox") {
                if test_encoder(&ffmpeg, "h264_videotoolbox") {
                    return ("h264_videotoolbox", vec!["-b:v", "6000k", "-allow_sw", "1"]);
                }
            }

            if cfg!(target_os = "windows") && list_txt.contains("h264_nvenc") {
                if test_encoder(&ffmpeg, "h264_nvenc") {
                    return ("h264_nvenc", vec!["-preset", "p4", "-cq", "22"]);
                }
            }

            ("libx264", vec!["-preset", "veryfast", "-crf", "22"])
        })
        .clone()
}

fn encoder_flags_for_dimensions(out_w: u32, out_h: u32) -> (&'static str, Vec<&'static str>) {
    let (vcodec, vflags) = detect_video_encoder();
    if vcodec == "h264_videotoolbox" && out_w.max(out_h) >= 3000 {
        return (vcodec, vec!["-b:v", "18000k", "-allow_sw", "1"]);
    }
    (vcodec, vflags)
}

fn test_encoder(ffmpeg: &str, codec: &str) -> bool {
    silent_command(ffmpeg)
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=64x64:d=0.1",
            "-frames:v",
            "1",
            "-c:v",
            codec,
            "-f",
            "null",
            "-",
        ])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn ensure_parent_dir(path: &str) -> Result<(), String> {
    if let Some(parent) = Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Gagal membuat folder output '{}': {}", parent.display(), e))?;
        }
    }
    Ok(())
}

static EXPORT_CANCELLED: AtomicBool = AtomicBool::new(false);
static PROGRESS_APP_HANDLE: OnceLock<Mutex<Option<tauri::AppHandle>>> = OnceLock::new();

#[derive(Debug, Clone, Serialize)]
pub struct FfmpegProgressPayload {
    pub out_time_sec: f64,
}

pub fn set_progress_app_handle(app: tauri::AppHandle) {
    let lock = PROGRESS_APP_HANDLE.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = lock.lock() {
        *guard = Some(app);
    }
}

pub(crate) fn is_export_cancelled() -> bool {
    EXPORT_CANCELLED.load(Ordering::SeqCst)
}

fn emit_ffmpeg_progress(out_time_sec: f64) {
    let Some(lock) = PROGRESS_APP_HANDLE.get() else {
        return;
    };
    if let Ok(guard) = lock.lock() {
        if let Some(ref app) = *guard {
            let _ = app.emit(
                "ffmpeg-render-progress",
                FfmpegProgressPayload { out_time_sec },
            );
        }
    }
}

#[tauri::command]
pub fn reset_ffmpeg_cancel_flag() {
    EXPORT_CANCELLED.store(false, Ordering::SeqCst);
}

#[tauri::command]
pub fn cancel_active_ffmpeg_export() {
    EXPORT_CANCELLED.store(true, Ordering::SeqCst);
}

pub fn run_ffmpeg(args: &[String]) -> Result<(), String> {
    run_ffmpeg_with_cancel(args, &EXPORT_CANCELLED)
}

fn run_ffmpeg_with_cancel(args: &[String], cancel_flag: &AtomicBool) -> Result<(), String> {
    if cancel_flag.load(Ordering::SeqCst) {
        return Err("Ekspor dibatalkan oleh pengguna.".to_string());
    }

    let ffmpeg = resolve_bin("ffmpeg");
    let mut full_args = Vec::with_capacity(args.len() + 3);
    full_args.push("-progress".to_string());
    full_args.push("pipe:1".to_string());
    full_args.push("-nostats".to_string());
    full_args.extend(args.iter().cloned());

    let mut child = silent_command(&ffmpeg)
        .args(&full_args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Gagal menjalankan FFmpeg ({}): {}", ffmpeg, e))?;

    let stdout_handle = child.stdout.take().map(|out| {
        std::thread::spawn(move || {
            let reader = BufReader::new(out);
            let mut last_emit = Instant::now() - Duration::from_millis(250);
            for line in reader.lines().map_while(Result::ok) {
                if let Some(val_str) = line.strip_prefix("out_time_us=") {
                    if let Ok(us) = val_str.trim().parse::<i64>() {
                        if us >= 0 && last_emit.elapsed() >= Duration::from_millis(180) {
                            emit_ffmpeg_progress(us as f64 / 1_000_000.0);
                            last_emit = Instant::now();
                        }
                    }
                } else if line.trim() == "progress=end" {
                    emit_ffmpeg_progress(-1.0);
                }
            }
        })
    });

    let stderr_handle = child.stderr.take().map(|err| {
        std::thread::spawn(move || {
            let mut buf = String::new();
            let mut reader = BufReader::new(err);
            let _ = reader.read_to_string(&mut buf);
            buf
        })
    });

    let status = loop {
        if cancel_flag.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(h) = stdout_handle {
                let _ = h.join();
            }
            if let Some(h) = stderr_handle {
                let _ = h.join();
            }
            return Err("Ekspor dibatalkan oleh pengguna.".to_string());
        }

        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => std::thread::sleep(Duration::from_millis(75)),
            Err(e) => return Err(format!("Gagal memantau proses FFmpeg: {}", e)),
        }
    };

    if let Some(h) = stdout_handle {
        let _ = h.join();
    }
    let stderr_txt = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    if cancel_flag.load(Ordering::SeqCst) {
        return Err("Ekspor dibatalkan oleh pengguna.".to_string());
    }

    if status.success() {
        Ok(())
    } else {
        let tail: Vec<&str> = stderr_txt.lines().rev().take(8).collect();
        let summary = tail.into_iter().rev().collect::<Vec<_>>().join(" | ");
        Err(format!("FFmpeg gagal: {}", summary))
    }
}

pub fn probe_video_info(input_path: &str) -> Result<VideoInfo, String> {
    let ffprobe = resolve_bin("ffprobe");
    let out = silent_command(&ffprobe)
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_streams",
            "-show_format",
            input_path,
        ])
        .output()
        .map_err(|e| format!("Gagal menjalankan ffprobe ({}): {}", ffprobe, e))?;

    if !out.status.success() {
        return Err(format!(
            "ffprobe gagal membaca '{}': {}",
            input_path,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }

    let val: serde_json::Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("Gagal parse JSON ffprobe: {}", e))?;

    let streams = val["streams"].as_array().cloned().unwrap_or_default();
    let mut width = 1920u32;
    let mut height = 1080u32;
    let mut fps = 30.0f64;
    let mut has_audio = false;
    let mut video_codec: Option<String> = None;
    let mut audio_codec: Option<String> = None;
    let mut audio_profile: Option<String> = None;
    let mut audio_sample_rate = 0u32;
    let mut audio_channels = 0u32;
    let mut found_video = false;
    let mut found_audio = false;

    for s in &streams {
        let codec_type = s["codec_type"].as_str().unwrap_or("");
        if codec_type == "video" && !found_video {
            if s["disposition"]["attached_pic"].as_i64() == Some(1) {
                continue;
            }
            found_video = true;
            width = s["width"].as_u64().unwrap_or(1920) as u32;
            height = s["height"].as_u64().unwrap_or(1080) as u32;
            video_codec = s["codec_name"]
                .as_str()
                .map(|v| v.trim().to_ascii_lowercase())
                .filter(|v| !v.is_empty());
            if let Some(rate_str) = s["r_frame_rate"].as_str() {
                if let Some((num, den)) = rate_str.split_once('/') {
                    let n: f64 = num.parse().unwrap_or(30.0);
                    let d: f64 = den.parse().unwrap_or(1.0);
                    if d > 0.0 && n > 0.0 {
                        fps = n / d;
                    }
                }
            }
        } else if codec_type == "audio" && !found_audio {
            found_audio = true;
            has_audio = true;
            audio_codec = s["codec_name"]
                .as_str()
                .map(|v| v.trim().to_ascii_lowercase())
                .filter(|v| !v.is_empty());
            audio_profile = s["profile"]
                .as_str()
                .map(|v| v.trim().to_ascii_lowercase())
                .filter(|v| !v.is_empty());
            audio_sample_rate = s["sample_rate"]
                .as_str()
                .and_then(|v| v.parse::<u32>().ok())
                .or_else(|| s["sample_rate"].as_u64().map(|v| v as u32))
                .unwrap_or(0);
            audio_channels = s["channels"].as_u64().unwrap_or(0) as u32;
        }
    }

    let duration = val["format"]["duration"]
        .as_str()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);

    Ok(VideoInfo {
        width,
        height,
        fps,
        duration,
        has_audio,
        video_codec,
        audio_codec,
        audio_profile,
        audio_sample_rate,
        audio_channels,
    })
}

pub fn is_webview_playable_audio(input_path: &str, info: &VideoInfo) -> bool {
    if !info.has_audio {
        return true;
    }
    let ext = Path::new(input_path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let container_ok = matches!(ext.as_str(), "mp4" | "m4v" | "mov");
    let profile_ok = match (info.audio_codec.as_deref(), info.audio_profile.as_deref()) {
        (Some("aac"), Some(prof)) => prof.contains("lc") || prof.contains("main"),
        _ => true,
    };
    let audio_ok = matches!(
        info.audio_codec.as_deref(),
        Some("aac" | "mp3" | "alac")
    ) && profile_ok
        && info.audio_channels > 0
        && info.audio_channels <= 2;
    let video_ok = match info.video_codec.as_deref() {
        None => true,
        Some(vc) => matches!(vc, "h264" | "hevc" | "h265"),
    };
    container_ok && audio_ok && video_ok
}

pub fn ensure_playable_audio_video_sync(
    cache_dir: &Path,
    input_path: &str,
) -> Result<AudioCompatResult, String> {
    if !Path::new(input_path).is_file() {
        return Err(format!("File video tidak ditemukan: {}", input_path));
    }
    let info = probe_video_info(input_path)?;
    if is_webview_playable_audio(input_path, &info) {
        let playable_url = crate::media_server::register_media_file(Path::new(input_path)).ok();
        return Ok(AudioCompatResult {
            playable_path: input_path.to_string(),
            playable_url,
            converted: false,
            has_audio: info.has_audio,
            audio_codec: info.audio_codec,
        });
    }

    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let meta = fs::metadata(input_path)
        .map_err(|e| format!("Gagal membaca metadata video '{}': {}", input_path, e))?;
    let file_size = meta.len();
    let modified_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let mut hasher = DefaultHasher::new();
    input_path.hash(&mut hasher);
    file_size.hash(&mut hasher);
    modified_secs.hash(&mut hasher);
    let hash = hasher.finish();

    fs::create_dir_all(cache_dir)
        .map_err(|e| format!("Gagal menyiapkan folder cache audio: {}", e))?;
    let cached_path = cache_dir.join(format!("compat_v2_{:016x}.mp4", hash));
    if let Ok(cm) = fs::metadata(&cached_path) {
        if cached_path.is_file() && cm.len() > 1024 {
            let playable_url = crate::media_server::register_media_file(&cached_path).ok();
            return Ok(AudioCompatResult {
                playable_path: cached_path.to_string_lossy().to_string(),
                playable_url,
                converted: true,
                has_audio: info.has_audio,
                audio_codec: info.audio_codec,
            });
        }
    }

    let tmp_path = cache_dir.join(format!("compat_v2_{:016x}.tmp.mp4", hash));
    let tmp_str = tmp_path.to_string_lossy().to_string();
    let local_cancel = AtomicBool::new(false);

    let pass1_args = vec![
        "-y".into(),
        "-i".into(),
        input_path.to_string(),
        "-map".into(),
        "0:v:0".into(),
        "-map".into(),
        "0:a:0".into(),
        "-c:v".into(),
        "copy".into(),
        "-c:a".into(),
        "aac".into(),
        "-profile:a".into(),
        "aac_low".into(),
        "-ar".into(),
        "44100".into(),
        "-ac".into(),
        "2".into(),
        "-b:a".into(),
        "192k".into(),
        "-movflags".into(),
        "+faststart".into(),
        tmp_str.clone(),
    ];

    if run_ffmpeg_with_cancel(&pass1_args, &local_cancel).is_err() {
        let _ = fs::remove_file(&tmp_path);
        let (vcodec, vflags) = detect_video_encoder();
        let mut pass2_args = vec![
            "-y".into(),
            "-i".into(),
            input_path.to_string(),
            "-map".into(),
            "0:v:0".into(),
            "-map".into(),
            "0:a:0".into(),
            "-c:v".into(),
            vcodec.into(),
        ];
        for f in vflags {
            pass2_args.push(f.into());
        }
        pass2_args.extend([
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-c:a".into(),
            "aac".into(),
            "-profile:a".into(),
            "aac_low".into(),
            "-ar".into(),
            "44100".into(),
            "-ac".into(),
            "2".into(),
            "-b:a".into(),
            "192k".into(),
            "-movflags".into(),
            "+faststart".into(),
            tmp_str.clone(),
        ]);
        if let Err(err) = run_ffmpeg_with_cancel(&pass2_args, &local_cancel) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    }

    if let Err(e) = fs::rename(&tmp_path, &cached_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Gagal menyimpan cache audio kompatibel: {}", e));
    }

    let playable_url = crate::media_server::register_media_file(&cached_path).ok();
    Ok(AudioCompatResult {
        playable_path: cached_path.to_string_lossy().to_string(),
        playable_url,
        converted: true,
        has_audio: true,
        audio_codec: info.audio_codec,
    })
}

#[tauri::command]
pub async fn ensure_playable_audio_video(
    app: tauri::AppHandle,
    input_path: String,
) -> Result<AudioCompatResult, String> {
    use tauri::Manager;
    let cache_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("Gagal mengakses AppData: {}", e))?
        .join("audio_compat_cache");
    tauri::async_runtime::spawn_blocking(move || {
        ensure_playable_audio_video_sync(&cache_dir, &input_path)
    })
    .await
    .map_err(|e| format!("Task konversi audio gagal: {}", e))?
}

fn target_dimensions(target_height: Option<u32>) -> (u32, u32) {
    match target_height {
        Some(720) => (1280, 720),
        Some(h) if h > 0 => {
            let w = ((h as f64 * 16.0 / 9.0).round() as u32 / 2) * 2;
            (w.max(640), (h / 2) * 2)
        }
        _ => (1920, 1080),
    }
}

/// Fit source aspect ratio inside target canvas dimensions using even integer dimensions and symmetric letterbox offsets.
fn fit_dimensions_in_box(src_w: u32, src_h: u32, box_w: u32, box_h: u32) -> (u32, u32, u32, u32) {
    if src_w == 0 || src_h == 0 || box_w == 0 || box_h == 0 {
        return (box_w, box_h, 0, 0);
    }
    let scale = (box_w as f64 / src_w as f64).min(box_h as f64 / src_h as f64);
    let fw = ((((src_w as f64 * scale).round() as u32) / 2) * 2).clamp(2, box_w);
    let fh = ((((src_h as f64 * scale).round() as u32) / 2) * 2).clamp(2, box_h);
    let ox = (box_w.saturating_sub(fw)) / 2;
    let oy = (box_h.saturating_sub(fh)) / 2;
    (fw, fh, ox, oy)
}

fn build_camera_zoom_vf(out_w: u32, out_h: u32, camera_zoom: Option<[f64; 3]>) -> String {
    let Some([cx, cy, scale]) = camera_zoom else {
        return String::new();
    };
    if !scale.is_finite() || scale <= 1.02 {
        return String::new();
    }
    let s = scale.clamp(1.05, 2.5);
    let cw = (((out_w as f64 / s).round() as u32) / 2 * 2).max(64).min(out_w);
    let ch = (((out_h as f64 / s).round() as u32) / 2 * 2).max(64).min(out_h);
    let max_x = out_w.saturating_sub(cw) as f64;
    let max_y = out_h.saturating_sub(ch) as f64;
    let x = ((cx.clamp(0.0, 1.0) * out_w as f64) - (cw as f64 / 2.0))
        .clamp(0.0, max_x)
        .round() as u32;
    let y = ((cy.clamp(0.0, 1.0) * out_h as f64) - (ch as f64 / 2.0))
        .clamp(0.0, max_y)
        .round() as u32;
    format!(",crop={}:{}:{}:{},scale={}:{}:flags=lanczos", cw, ch, x, y, out_w, out_h)
}

fn decode_base64_to_temp(b64: &str, prefix: &str, ext: &str) -> Result<PathBuf, String> {
    let clean = if let Some(idx) = b64.find("base64,") {
        &b64[idx + 7..]
    } else {
        b64
    };
    let bytes = BASE64_STANDARD
        .decode(clean.trim())
        .map_err(|e| format!("Gagal decode base64 {}: {}", prefix, e))?;
    let now = unique_temp_nonce();
    let p = std::env::temp_dir().join(format!("{}_{}.{}", prefix, now, ext));
    fs::write(&p, bytes).map_err(|e| format!("Gagal menulis file temp {}: {}", prefix, e))?;
    Ok(p)
}

/// Normalize and deduplicate variable-speed segments clamped to `[start_sec, end_sec]`.
fn normalize_speed_segments(
    segments: Option<Vec<SpeedSegmentSpec>>,
    start_sec: f64,
    end_sec: f64,
) -> Vec<SpeedSegmentSpec> {
    let Some(list) = segments else {
        return Vec::new();
    };
    let mut valid: Vec<SpeedSegmentSpec> = list
        .into_iter()
        .map(|mut s| {
            s.start_sec = s.start_sec.clamp(start_sec, end_sec);
            s.end_sec = s.end_sec.clamp(start_sec, end_sec);
            s.rate = s.rate.clamp(0.25, 4.0);
            s
        })
        .filter(|s| (s.end_sec - s.start_sec) >= 0.12 && (s.rate - 1.0).abs() > 0.02)
        .collect();
    valid.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));

    let mut clean: Vec<SpeedSegmentSpec> = Vec::with_capacity(valid.len());
    for seg in valid {
        if let Some(prev) = clean.last() {
            if seg.start_sec < prev.end_sec {
                if (seg.end_sec - prev.end_sec) >= 0.12 {
                    clean.push(SpeedSegmentSpec {
                        start_sec: prev.end_sec,
                        end_sec: seg.end_sec,
                        rate: seg.rate,
                    });
                }
                continue;
            }
        }
        clean.push(seg);
    }
    clean
}

/// Partition `[seg_start, seg_end]` along speed segment boundaries into `(slice_start, slice_end, rate)`.
fn partition_moving_slices(
    seg_start: f64,
    seg_end: f64,
    speed_segs: &[SpeedSegmentSpec],
) -> Vec<(f64, f64, f64)> {
    if seg_end - seg_start <= 0.08 {
        return Vec::new();
    }
    let mut slices: Vec<(f64, f64, f64)> = Vec::new();
    let mut cursor = seg_start;
    for sp in speed_segs {
        if sp.end_sec <= cursor {
            continue;
        }
        if sp.start_sec >= seg_end {
            break;
        }
        if sp.start_sec > cursor + 0.05 {
            slices.push((cursor, sp.start_sec, 1.0));
            cursor = sp.start_sec;
        }
        let s_end = sp.end_sec.min(seg_end);
        if s_end > cursor + 0.05 {
            slices.push((cursor, s_end, sp.rate));
            cursor = s_end;
        }
    }
    if seg_end > cursor + 0.05 {
        slices.push((cursor, seg_end, 1.0));
    }
    slices
}

/// Decompose a speed multiplier in `0.25..=4.0` into valid chained FFmpeg `atempo` filters (`0.5..=2.0` each).
fn build_atempo_chain(rate: f64) -> String {
    let mut remaining = rate.clamp(0.25, 4.0);
    let mut stages: Vec<String> = Vec::new();
    while remaining < 0.5 - 1e-6 {
        stages.push("atempo=0.5000".to_string());
        remaining /= 0.5;
    }
    while remaining > 2.0 + 1e-6 {
        stages.push("atempo=2.0000".to_string());
        remaining /= 2.0;
    }
    stages.push(format!("atempo={:.4}", remaining.clamp(0.5, 2.0)));
    stages.join(",")
}

fn build_norm_segment_args(
    input_path: &str,
    out_path: &str,
    start_sec: f64,
    dur_sec: f64,
    out_w: u32,
    out_h: u32,
    has_audio: bool,
) -> Vec<String> {
    build_norm_segment_args_with_speed(input_path, out_path, start_sec, dur_sec, out_w, out_h, has_audio, 1.0)
}

fn build_norm_segment_args_with_speed(
    input_path: &str,
    out_path: &str,
    start_sec: f64,
    dur_sec: f64,
    out_w: u32,
    out_h: u32,
    has_audio: bool,
    rate: f64,
) -> Vec<String> {
    let (vcodec, vflags) = encoder_flags_for_dimensions(out_w, out_h);
    let speed = rate.clamp(0.25, 4.0);
    let has_speed_change = (speed - 1.0).abs() > 0.02;
    let pts_prefix = if has_speed_change {
        format!("setpts=(PTS-STARTPTS)*{:.6},", 1.0 / speed)
    } else {
        "setpts=PTS-STARTPTS,".to_string()
    };
    let vf = format!(
        "{pts}scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=30,format=yuv420p",
        pts = pts_prefix,
        w = out_w,
        h = out_h
    );

    let mut args = vec![
        "-y".into(),
        "-accurate_seek".into(),
        "-ss".into(),
        format!("{:.3}", start_sec.max(0.0)),
    ];
    if has_speed_change {
        // Trim source span at input before setpts expands/compresses output duration.
        args.extend(["-t".into(), format!("{:.3}", dur_sec.max(0.08))]);
    }
    args.extend(["-i".into(), input_path.into()]);

    if !has_audio {
        args.extend([
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "anullsrc=channel_layout=stereo:sample_rate=44100".into(),
        ]);
    }

    let out_dur = if has_speed_change {
        (dur_sec / speed).max(0.1)
    } else {
        dur_sec
    };
    if !has_speed_change || !has_audio {
        args.extend(["-t".into(), format!("{:.3}", out_dur)]);
    }
    args.extend(["-vf".into(), vf]);

    if has_audio && has_speed_change {
        args.extend(["-af".into(), build_atempo_chain(speed)]);
    }

    args.extend(["-c:v".into(), vcodec.into()]);
    for f in vflags {
        args.push(f.into());
    }

    if has_audio {
        args.extend(["-map".into(), "0:v:0".into(), "-map".into(), "0:a:0".into()]);
    } else {
        args.extend(["-map".into(), "0:v:0".into(), "-map".into(), "1:a:0".into()]);
    }

    args.extend([
        "-c:a".into(),
        "aac".into(),
        "-ar".into(),
        "44100".into(),
        "-ac".into(),
        "2".into(),
        "-b:a".into(),
        "128k".into(),
        "-movflags".into(),
        "+faststart".into(),
        out_path.into(),
    ]);
    args
}

/// Render partitioned moving slices inside `[seg_start, seg_end]` respecting `speed_segs`.
fn render_partitioned_moving_slices(
    input_path: &str,
    seg_start: f64,
    seg_end: f64,
    out_w: u32,
    out_h: u32,
    has_audio: bool,
    speed_segs: &[SpeedSegmentSpec],
    temp_prefix: &str,
    parts: &mut Vec<String>,
    cleanup: &mut TempCleanup,
) -> Result<(), String> {
    let temp_dir = std::env::temp_dir();
    let slices = partition_moving_slices(seg_start, seg_end, speed_segs);
    for (sub_idx, (s_start, s_end, rate)) in slices.into_iter().enumerate() {
        let pm = temp_dir.join(format!("{}_{}.mp4", temp_prefix, sub_idx));
        cleanup.0.push(pm.clone());
        let pm_str = pm.to_string_lossy().to_string();
        let args = build_norm_segment_args_with_speed(
            input_path,
            &pm_str,
            s_start,
            s_end - s_start,
            out_w,
            out_h,
            has_audio,
            rate,
        );
        run_ffmpeg(&args)?;
        parts.push(pm_str);
    }
    Ok(())
}

struct PreparedWatermark {
    png_path: PathBuf,
    wm_w: u32,
    opacity: f64,
    pos_expr: String,
}

fn prepare_watermark(
    watermark: Option<&WatermarkSpec>,
    video_w: u32,
) -> Result<Option<PreparedWatermark>, String> {
    let Some(wm) = watermark else {
        return Ok(None);
    };
    if wm.image_base64.trim().is_empty() {
        return Ok(None);
    }

    let png_path = decode_base64_to_temp(&wm.image_base64, "futsaltag_wm", "png")?;
    let vw = video_w.max(320);
    let ratio = wm.scale_ratio.clamp(0.04, 0.25);
    let wm_w = ((((vw as f64 * ratio).round() as u32) / 2) * 2).clamp(48, (vw / 2).max(48));
    let pad = ((vw as f64 * 0.025).round() as u32).max(14);
    let opacity = wm.opacity.clamp(0.15, 1.0);
    let pos_expr = match wm.position.trim() {
        "top-left" => format!("{}:{}", pad, pad),
        "bottom-left" => format!("{}:H-h-{}", pad, pad),
        "bottom-right" => format!("W-w-{}:H-h-{}", pad, pad),
        _ => format!("W-w-{}:{}", pad, pad),
    };
    Ok(Some(PreparedWatermark {
        png_path,
        wm_w,
        opacity,
        pos_expr,
    }))
}

fn build_watermark_overlay_stage(
    base_label: &str,
    wm_input_idx: usize,
    pw: &PreparedWatermark,
) -> String {
    format!(
        "[{idx}:v]format=rgba,scale={wm_w}:-1:flags=lanczos,colorchannelmixer=aa={op:.2}[wm];{base}[wm]overlay={pos}:format=auto,format=yuv420p[vout]",
        idx = wm_input_idx,
        wm_w = pw.wm_w,
        op = pw.opacity,
        base = base_label,
        pos = pw.pos_expr
    )
}

/// Apply club logo watermark overlay to `video_path` in-place via a temporary file swap.
fn apply_watermark_overlay_ffmpeg(
    video_path: &str,
    watermark: Option<&WatermarkSpec>,
) -> Result<(), String> {
    let info = probe_video_info(video_path)?;
    let Some(pw) = prepare_watermark(watermark, info.width)? else {
        return Ok(());
    };

    let now = unique_temp_nonce();
    let wm_out = std::env::temp_dir().join(format!("futsaltag_wm_out_{}.mp4", now));
    let mut cleanup = TempCleanup(vec![pw.png_path.clone(), wm_out.clone()]);

    let fc = build_watermark_overlay_stage("[0:v]", 1, &pw);
    let (vcodec, vflags) = encoder_flags_for_dimensions(info.width, info.height);
    let mut args = vec![
        "-y".into(),
        "-i".into(),
        video_path.to_string(),
        "-i".into(),
        pw.png_path.to_string_lossy().to_string(),
        "-filter_complex".into(),
        fc,
        "-map".into(),
        "[vout]".into(),
        "-map".into(),
        "0:a?".into(),
        "-c:v".into(),
        vcodec.into(),
    ];
    for f in vflags {
        args.push(f.into());
    }
    args.extend([
        "-c:a".into(),
        "copy".into(),
        "-movflags".into(),
        "+faststart".into(),
        wm_out.to_string_lossy().to_string(),
    ]);
    run_ffmpeg(&args)?;

    fs::copy(&wm_out, video_path)
        .map_err(|e| format!("Gagal menyalin hasil video watermark: {}", e))?;
    cleanup.0.retain(|p| p != Path::new(video_path));
    Ok(())
}

pub fn render_video_clip_ffmpeg_sync(
    input_path: String,
    output_path: String,
    start_sec: f64,
    duration_sec: f64,
    fast_copy: Option<bool>,
    target_height: Option<u32>,
    watermark: Option<WatermarkSpec>,
) -> Result<String, String> {
    if !Path::new(&input_path).exists() {
        return Err(format!("File video input tidak ditemukan: {}", input_path));
    }
    ensure_parent_dir(&output_path)?;

    let dur = duration_sec.max(0.2);
    let info = probe_video_info(&input_path)?;
    let has_wm = watermark
        .as_ref()
        .map(|w| !w.image_base64.trim().is_empty())
        .unwrap_or(false);
    let use_copy = fast_copy.unwrap_or(true)
        && target_height.is_none()
        && !has_wm
        && is_webview_playable_audio(&input_path, &info);

    if use_copy {
        let copy_args = vec![
            "-y".into(),
            "-ss".into(),
            format!("{:.3}", start_sec.max(0.0)),
            "-i".into(),
            input_path.clone(),
            "-t".into(),
            format!("{:.3}", dur),
            "-c".into(),
            "copy".into(),
            "-avoid_negative_ts".into(),
            "make_zero".into(),
            "-movflags".into(),
            "+faststart".into(),
            output_path.clone(),
        ];
        if run_ffmpeg(&copy_args).is_ok() {
            return Ok(output_path);
        }
        if is_export_cancelled() {
            return Err("Ekspor dibatalkan oleh pengguna.".to_string());
        }
    }

    let (out_w, out_h) = match target_height {
        Some(_) => target_dimensions(target_height),
        None => (
            (info.width / 2 * 2).max(320),
            (info.height / 2 * 2).max(240),
        ),
    };
    if let Some(pw) = prepare_watermark(watermark.as_ref(), out_w)? {
        let _wm_cleanup = TempCleanup(vec![pw.png_path.clone()]);
        let (vcodec, vflags) = encoder_flags_for_dimensions(out_w, out_h);
        let wm_idx = if info.has_audio { 1 } else { 2 };
        let base_chain = format!(
            "[0:v]setpts=PTS-STARTPTS,scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=30[vbase]",
            w = out_w,
            h = out_h
        );
        let fc = format!("{};{}", base_chain, build_watermark_overlay_stage("[vbase]", wm_idx, &pw));
        let audio_in = if info.has_audio { "0:a:0" } else { "1:a:0" };

        let mut args = vec![
            "-y".into(),
            "-accurate_seek".into(),
            "-ss".into(),
            format!("{:.3}", start_sec.max(0.0)),
            "-i".into(),
            input_path.clone(),
        ];
        if !info.has_audio {
            args.extend([
                "-f".into(),
                "lavfi".into(),
                "-i".into(),
                "anullsrc=channel_layout=stereo:sample_rate=44100".into(),
            ]);
        }
        args.extend([
            "-i".into(),
            pw.png_path.to_string_lossy().to_string(),
            "-t".into(),
            format!("{:.3}", dur),
            "-filter_complex".into(),
            fc,
            "-map".into(),
            "[vout]".into(),
            "-map".into(),
            audio_in.into(),
            "-c:v".into(),
            vcodec.into(),
        ]);
        for f in vflags {
            args.push(f.into());
        }
        args.extend([
            "-c:a".into(),
            "aac".into(),
            "-ar".into(),
            "44100".into(),
            "-ac".into(),
            "2".into(),
            "-b:a".into(),
            "128k".into(),
            "-movflags".into(),
            "+faststart".into(),
            output_path.clone(),
        ]);
        run_ffmpeg(&args)?;
        return Ok(output_path);
    }

    let args = build_norm_segment_args(
        &input_path,
        &output_path,
        start_sec.max(0.0),
        dur,
        out_w,
        out_h,
        info.has_audio,
    );
    run_ffmpeg(&args)?;
    Ok(output_path)
}

#[tauri::command]
pub async fn render_video_clip_ffmpeg(
    input_path: String,
    output_path: String,
    start_sec: f64,
    duration_sec: f64,
    fast_copy: Option<bool>,
    target_height: Option<u32>,
    watermark: Option<WatermarkSpec>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        render_video_clip_ffmpeg_sync(
            input_path,
            output_path,
            start_sec,
            duration_sec,
            fast_copy,
            target_height,
            watermark,
        )
    })
    .await
    .map_err(|e| format!("Task render gagal: {}", e))?
}

pub fn render_still_slide_ffmpeg_sync(
    image_base64: String,
    output_path: String,
    duration_sec: f64,
    target_height: Option<u32>,
    vertical_9x16: Option<bool>,
) -> Result<String, String> {
    if image_base64.trim().is_empty() {
        return Err("Gambar slide kosong.".to_string());
    }
    ensure_parent_dir(&output_path)?;

    let png_path = decode_base64_to_temp(&image_base64, "futsaltag_slide", "png")?;
    let _cleanup = TempCleanup(vec![png_path.clone()]);

    let (base_w, base_h) = target_dimensions(target_height);
    let (out_w, out_h) = if vertical_9x16.unwrap_or(false) {
        (base_h, base_w)
    } else {
        (base_w, base_h)
    };
    let dur = duration_sec.clamp(0.5, 30.0);
    let (vcodec, vflags) = encoder_flags_for_dimensions(out_w, out_h);
    let vf = format!(
        "scale={}:{}:force_original_aspect_ratio=decrease,pad={}:{}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=30,format=yuv420p",
        out_w, out_h, out_w, out_h
    );

    let mut args = vec![
        "-y".into(),
        "-loop".into(),
        "1".into(),
        "-i".into(),
        png_path.to_string_lossy().to_string(),
        "-f".into(),
        "lavfi".into(),
        "-i".into(),
        "anullsrc=channel_layout=stereo:sample_rate=44100".into(),
        "-t".into(),
        format!("{:.3}", dur),
        "-vf".into(),
        vf,
        "-c:v".into(),
        vcodec.into(),
    ];
    for f in vflags {
        args.push(f.into());
    }
    args.extend([
        "-c:a".into(),
        "aac".into(),
        "-ar".into(),
        "44100".into(),
        "-ac".into(),
        "2".into(),
        "-shortest".into(),
        "-movflags".into(),
        "+faststart".into(),
        output_path.clone(),
    ]);

    run_ffmpeg(&args)?;
    Ok(output_path)
}

#[tauri::command]
pub async fn render_still_slide_ffmpeg(
    image_base64: String,
    output_path: String,
    duration_sec: f64,
    target_height: Option<u32>,
    vertical_9x16: Option<bool>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        render_still_slide_ffmpeg_sync(
            image_base64,
            output_path,
            duration_sec,
            target_height,
            vertical_9x16,
        )
    })
    .await
    .map_err(|e| format!("Task render slide gagal: {}", e))?
}

pub fn render_frames_mp4_ffmpeg_sync(
    frames_base64: Vec<String>,
    fps: u32,
    output_path: String,
) -> Result<String, String> {
    if frames_base64.is_empty() {
        return Err("Daftar frame animasi kosong.".to_string());
    }
    ensure_parent_dir(&output_path)?;

    let safe_fps = fps.clamp(10, 60);
    let now = unique_temp_nonce();
    let temp_dir = std::env::temp_dir().join(format!("futsaltag_frames_{}", now));
    fs::create_dir_all(&temp_dir)
        .map_err(|e| format!("Gagal membuat folder frame sementara: {}", e))?;

    let mut ext = "jpg";
    for (idx, raw) in frames_base64.iter().enumerate() {
        let trimmed = raw.trim();
        if idx == 0 && trimmed.starts_with("data:image/png") {
            ext = "png";
        }
        let b64 = trimmed
            .find("base64,")
            .map(|pos| &trimmed[pos + 7..])
            .unwrap_or(trimmed);
        let bytes = BASE64_STANDARD
            .decode(b64)
            .map_err(|e| format!("Gagal decode frame #{}: {}", idx + 1, e))?;
        let frame_path = temp_dir.join(format!("frame_{:05}.{}", idx + 1, ext));
        fs::write(&frame_path, bytes)
            .map_err(|e| format!("Gagal menulis frame #{}: {}", idx + 1, e))?;
    }

    let input_pattern = temp_dir
        .join(format!("frame_%05d.{}", ext))
        .to_string_lossy()
        .to_string();
    let (vcodec, vflags) = detect_video_encoder();
    let mut args = vec![
        "-y".into(),
        "-framerate".into(),
        safe_fps.to_string(),
        "-i".into(),
        input_pattern,
        "-f".into(),
        "lavfi".into(),
        "-i".into(),
        "anullsrc=channel_layout=stereo:sample_rate=44100".into(),
        "-vf".into(),
        "scale=max(16\\,trunc(iw/2)*2):max(16\\,trunc(ih/2)*2),format=yuv420p".into(),
        "-c:v".into(),
        vcodec.into(),
    ];
    for f in vflags {
        args.push(f.into());
    }
    args.extend([
        "-c:a".into(),
        "aac".into(),
        "-ar".into(),
        "44100".into(),
        "-ac".into(),
        "2".into(),
        "-shortest".into(),
        "-movflags".into(),
        "+faststart".into(),
        output_path.clone(),
    ]);

    let res = run_ffmpeg(&args);
    let _ = fs::remove_dir_all(&temp_dir);
    res?;
    Ok(output_path)
}

#[tauri::command]
pub async fn render_frames_mp4_ffmpeg(
    frames_base64: Vec<String>,
    fps: u32,
    output_path: String,
) -> Result<String, String> {
    reset_ffmpeg_cancel_flag();
    tauri::async_runtime::spawn_blocking(move || {
        render_frames_mp4_ffmpeg_sync(frames_base64, fps, output_path)
    })
    .await
    .map_err(|e| format!("Render animasi MP4 gagal: {}", e))?
}

fn can_stream_copy_concat(paths: &[String]) -> bool {
    let Some(first_path) = paths.first() else {
        return false;
    };
    let Ok(first) = probe_video_info(first_path) else {
        return false;
    };
    if first.has_audio && first.audio_codec.as_deref() != Some("aac") {
        return false;
    }
    for p in &paths[1..] {
        let Ok(info) = probe_video_info(p) else {
            return false;
        };
        if info.width != first.width
            || info.height != first.height
            || info.has_audio != first.has_audio
            || info.audio_codec != first.audio_codec
            || info.audio_sample_rate != first.audio_sample_rate
            || info.audio_channels != first.audio_channels
        {
            return false;
        }
    }
    true
}

pub fn concat_playlist_ffmpeg_sync(
    clip_paths: Vec<String>,
    output_path: String,
    cleanup_inputs: Option<bool>,
) -> Result<String, String> {
    if clip_paths.is_empty() {
        return Err("Daftar klip kosong".to_string());
    }
    ensure_parent_dir(&output_path)?;

    let now = unique_temp_nonce();
    let temp_list_path = std::env::temp_dir().join(format!("futsaltag_concat_{}.txt", now));
    let mut cleanup = TempCleanup(vec![temp_list_path.clone()]);
    if cleanup_inputs.unwrap_or(false) {
        for p in &clip_paths {
            cleanup.0.push(PathBuf::from(p));
        }
    }

    {
        let mut file = fs::File::create(&temp_list_path)
            .map_err(|e| format!("Gagal membuat file daftar sementara: {}", e))?;
        for p in &clip_paths {
            let escaped = p.replace('\\', "/").replace('\'', "'\\''");
            writeln!(file, "file '{}'", escaped)
                .map_err(|e| format!("Gagal menulis daftar klip: {}", e))?;
        }
    }

    let can_copy = can_stream_copy_concat(&clip_paths);
    let list_str = temp_list_path.to_string_lossy().to_string();
    let copy_args = vec![
        "-y".into(),
        "-f".into(),
        "concat".into(),
        "-safe".into(),
        "0".into(),
        "-i".into(),
        list_str.clone(),
        "-c".into(),
        "copy".into(),
        "-movflags".into(),
        "+faststart".into(),
        output_path.clone(),
    ];

    if !can_copy || run_ffmpeg(&copy_args).is_err() {
        if is_export_cancelled() {
            return Err("Ekspor dibatalkan oleh pengguna.".to_string());
        }
        let (vcodec, vflags) = detect_video_encoder();
        let mut re_args = vec![
            "-y".into(),
            "-f".into(),
            "concat".into(),
            "-safe".into(),
            "0".into(),
            "-i".into(),
            list_str,
            "-c:v".into(),
            vcodec.into(),
        ];
        for f in vflags {
            re_args.push(f.into());
        }
        re_args.extend([
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-c:a".into(),
            "aac".into(),
            "-ar".into(),
            "44100".into(),
            "-ac".into(),
            "2".into(),
            "-movflags".into(),
            "+faststart".into(),
            output_path.clone(),
        ]);
        run_ffmpeg(&re_args)?;
    }

    Ok(output_path)
}

#[tauri::command]
pub async fn concat_playlist_ffmpeg(
    clip_paths: Vec<String>,
    output_path: String,
    cleanup_inputs: Option<bool>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        concat_playlist_ffmpeg_sync(clip_paths, output_path, cleanup_inputs)
    })
    .await
    .map_err(|e| format!("Task penggabungan gagal: {}", e))?
}

pub fn merge_source_videos_ffmpeg_sync(
    input_paths: Vec<String>,
    output_path: String,
) -> Result<String, String> {
    reset_ffmpeg_cancel_flag();
    if input_paths.is_empty() {
        return Err("Daftar file video sumber kosong.".to_string());
    }
    for p in &input_paths {
        if !Path::new(p).is_file() {
            return Err(format!("File video tidak ditemukan: {}", p));
        }
    }
    ensure_parent_dir(&output_path)?;

    if input_paths.len() == 1 {
        if input_paths[0] != output_path {
            fs::copy(&input_paths[0], &output_path)
                .map_err(|e| format!("Gagal menyalin file video: {}", e))?;
        }
        return Ok(output_path);
    }

    let now = unique_temp_nonce();
    let temp_list = std::env::temp_dir().join(format!("futsaltag_merge_src_{}.txt", now));
    let mut cleanup = TempCleanup(vec![temp_list.clone()]);

    {
        let mut file = fs::File::create(&temp_list)
            .map_err(|e| format!("Gagal membuat daftar penggabungan video: {}", e))?;
        for p in &input_paths {
            let escaped = p.replace('\\', "/").replace('\'', "'\\''");
            writeln!(file, "file '{}'", escaped)
                .map_err(|e| format!("Gagal menulis daftar penggabungan video: {}", e))?;
        }
    }

    let can_copy = can_stream_copy_concat(&input_paths);
    let list_str = temp_list.to_string_lossy().to_string();
    let copy_args = vec![
        "-y".into(),
        "-f".into(),
        "concat".into(),
        "-safe".into(),
        "0".into(),
        "-i".into(),
        list_str,
        "-c".into(),
        "copy".into(),
        "-movflags".into(),
        "+faststart".into(),
        output_path.clone(),
    ];

    if can_copy && run_ffmpeg(&copy_args).is_ok() {
        return Ok(output_path);
    }
    if is_export_cancelled() {
        return Err("Ekspor dibatalkan oleh pengguna.".to_string());
    }

    // Fallback: normalize heterogeneous sources to first file's even resolution + 44.1kHz stereo AAC
    let base_info = probe_video_info(&input_paths[0])?;
    let base_w = (base_info.width / 2 * 2).max(320);
    let base_h = (base_info.height / 2 * 2).max(240);
    let mut norm_parts: Vec<String> = Vec::with_capacity(input_paths.len());

    for (idx, p) in input_paths.iter().enumerate() {
        let info = probe_video_info(p)?;
        let part_path = std::env::temp_dir().join(format!("futsaltag_src_norm_{}_{}.mp4", now, idx));
        cleanup.0.push(part_path.clone());
        let part_str = part_path.to_string_lossy().to_string();
        let args = build_norm_segment_args(
            p,
            &part_str,
            0.0,
            info.duration.max(0.2),
            base_w,
            base_h,
            info.has_audio,
        );
        run_ffmpeg(&args)?;
        norm_parts.push(part_str);
    }

    concat_playlist_ffmpeg_sync(norm_parts, output_path, Some(false))
}

#[tauri::command]
pub async fn merge_source_videos_ffmpeg(
    input_paths: Vec<String>,
    output_path: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        merge_source_videos_ffmpeg_sync(input_paths, output_path)
    })
    .await
    .map_err(|e| format!("Task penggabungan video sumber gagal: {}", e))?
}

pub fn burn_telestration_clip_ffmpeg_sync(
    input_path: String,
    output_path: String,
    start_sec: f64,
    duration_sec: f64,
    freeze_sec: f64,
    pause_duration: f64,
    overlay_base64: Option<String>,
    voiceover_base64: Option<String>,
    target_height: Option<u32>,
    camera_zoom: Option<[f64; 3]>,
    freeze_stops: Option<Vec<FreezeStopSpec>>,
    append_clean_replay: Option<bool>,
    speed_segments: Option<Vec<SpeedSegmentSpec>>,
    watermark: Option<WatermarkSpec>,
) -> Result<String, String> {
    if !Path::new(&input_path).exists() {
        return Err(format!("File video input tidak ditemukan: {}", input_path));
    }
    ensure_parent_dir(&output_path)?;

    let info = probe_video_info(&input_path)?;
    let (out_w, out_h) = target_dimensions(target_height);

    let now = unique_temp_nonce();
    let temp_dir = std::env::temp_dir();
    let mut cleanup = TempCleanup(Vec::new());

    let voiceover_path = match voiceover_base64 {
        Some(ref vo) if !vo.trim().is_empty() => {
            let p = decode_base64_to_temp(vo, "futsaltag_vo", "webm")?;
            cleanup.0.push(p.clone());
            Some(p)
        }
        _ => None,
    };

    let dur_total = duration_sec.max(0.2);
    let end_sec = start_sec + dur_total;
    let stops = normalize_freeze_stops(
        freeze_stops,
        freeze_sec,
        pause_duration,
        overlay_base64,
        start_sec,
        end_sec,
    );
    let speed_segs = normalize_speed_segments(speed_segments, start_sec.max(0.0), end_sec);

    let mut parts_to_concat: Vec<String> = Vec::new();
    let mut cursor = start_sec.max(0.0);

    for (idx, stop) in stops.iter().enumerate() {
        render_partitioned_moving_slices(
            &input_path,
            cursor,
            stop.time,
            out_w,
            out_h,
            info.has_audio,
            &speed_segs,
            &format!("futsaltag_mseg_{}_{}", now, idx),
            &mut parts_to_concat,
            &mut cleanup,
        )?;

        let stop_ov_path = match stop.overlay_base64 {
            Some(ref b64) if !b64.trim().is_empty() => {
                let p = decode_base64_to_temp(b64, &format!("futsaltag_tel_ov_{}", idx), "png")?;
                cleanup.0.push(p.clone());
                Some(p)
            }
            _ => None,
        };

        let pf = temp_dir.join(format!("futsaltag_freeze_{}_{}.mp4", now, idx));
        cleanup.0.push(pf.clone());
        let pf_str = pf.to_string_lossy().to_string();
        render_freeze_segment_ffmpeg(
            &input_path,
            stop.time,
            stop.duration,
            stop_ov_path.as_ref(),
            info.width,
            info.height,
            out_w,
            out_h,
            camera_zoom,
            &pf_str,
        )?;
        parts_to_concat.push(pf_str);
        cursor = stop.time;
    }

    render_partitioned_moving_slices(
        &input_path,
        cursor,
        end_sec,
        out_w,
        out_h,
        info.has_audio,
        &speed_segs,
        &format!("futsaltag_tail_{}", now),
        &mut parts_to_concat,
        &mut cleanup,
    )?;

    if append_clean_replay.unwrap_or(false) {
        let p_replay = temp_dir.join(format!("futsaltag_replay_{}.mp4", now));
        cleanup.0.push(p_replay.clone());
        let p_replay_str = p_replay.to_string_lossy().to_string();
        let args = build_norm_segment_args(
            &input_path,
            &p_replay_str,
            start_sec.max(0.0),
            dur_total,
            out_w,
            out_h,
            info.has_audio,
        );
        run_ffmpeg(&args)?;
        parts_to_concat.push(p_replay_str);
    }

    if parts_to_concat.is_empty() {
        return Err("Tidak ada segmen video yang dihasilkan untuk telestrasi".to_string());
    }

    let base_out = if voiceover_path.is_some() {
        let pre = temp_dir.join(format!("futsaltag_premix_{}.mp4", now));
        cleanup.0.push(pre.clone());
        pre.to_string_lossy().to_string()
    } else {
        output_path.clone()
    };

    if parts_to_concat.len() == 1 {
        fs::copy(&parts_to_concat[0], &base_out)
            .map_err(|e| format!("Gagal menyalin hasil segmen video: {}", e))?;
    } else {
        concat_playlist_ffmpeg_sync(parts_to_concat, base_out.clone(), Some(false))?;
    }

    if let Some(ref vp) = voiceover_path {
        let mix_args = vec![
            "-y".into(),
            "-i".into(),
            base_out,
            "-i".into(),
            vp.to_string_lossy().to_string(),
            "-filter_complex".into(),
            "[0:a][1:a]amix=inputs=2:duration=first:dropout_transition=2:weights=1.2 4.0[aout]".into(),
            "-map".into(),
            "0:v:0".into(),
            "-map".into(),
            "[aout]".into(),
            "-c:v".into(),
            "copy".into(),
            "-c:a".into(),
            "aac".into(),
            "-ar".into(),
            "44100".into(),
            "-ac".into(),
            "2".into(),
            "-movflags".into(),
            "+faststart".into(),
            output_path.clone(),
        ];
        run_ffmpeg(&mix_args)?;
    }

    apply_watermark_overlay_ffmpeg(&output_path, watermark.as_ref())?;
    Ok(output_path)
}

#[tauri::command]
pub async fn burn_telestration_clip_ffmpeg(
    input_path: String,
    output_path: String,
    start_sec: f64,
    duration_sec: f64,
    freeze_sec: f64,
    pause_duration: f64,
    overlay_base64: Option<String>,
    voiceover_base64: Option<String>,
    target_height: Option<u32>,
    camera_zoom: Option<[f64; 3]>,
    freeze_stops: Option<Vec<FreezeStopSpec>>,
    append_clean_replay: Option<bool>,
    speed_segments: Option<Vec<SpeedSegmentSpec>>,
    watermark: Option<WatermarkSpec>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        burn_telestration_clip_ffmpeg_sync(
            input_path,
            output_path,
            start_sec,
            duration_sec,
            freeze_sec,
            pause_duration,
            overlay_base64,
            voiceover_base64,
            target_height,
            camera_zoom,
            freeze_stops,
            append_clean_replay,
            speed_segments,
            watermark,
        )
    })
    .await
    .map_err(|e| format!("Task render telestrasi gagal: {}", e))?
}

pub fn export_whatsapp_clip_ffmpeg_sync(
    input_path: String,
    output_path: String,
    start_sec: f64,
    duration_sec: f64,
    freeze_sec: Option<f64>,
    pause_duration: Option<f64>,
    overlay_base64: Option<String>,
    voiceover_base64: Option<String>,
    freeze_stops: Option<Vec<FreezeStopSpec>>,
    append_clean_replay: Option<bool>,
    speed_segments: Option<Vec<SpeedSegmentSpec>>,
    watermark: Option<WatermarkSpec>,
) -> Result<String, String> {
    if !Path::new(&input_path).exists() {
        return Err(format!("File video input tidak ditemukan: {}", input_path));
    }
    ensure_parent_dir(&output_path)?;

    let has_overlay = overlay_base64
        .as_ref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let has_vo = voiceover_base64
        .as_ref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let has_stops = freeze_stops.as_ref().map(|v| !v.is_empty()).unwrap_or(false);
    let has_speeds = speed_segments
        .as_ref()
        .map(|v| v.iter().any(|s| (s.rate - 1.0).abs() > 0.02))
        .unwrap_or(false);
    let wants_replay = append_clean_replay.unwrap_or(false);

    if has_overlay || has_vo || has_stops || has_speeds || wants_replay {
        let f_sec = freeze_sec.unwrap_or(start_sec + duration_sec / 2.0);
        let p_dur = pause_duration.unwrap_or(if has_overlay { 3.0 } else { 0.0 });
        return burn_telestration_clip_ffmpeg_sync(
            input_path,
            output_path,
            start_sec,
            duration_sec,
            f_sec,
            p_dur,
            overlay_base64,
            voiceover_base64,
            Some(720),
            None,
            freeze_stops,
            append_clean_replay,
            speed_segments,
            watermark,
        );
    }

    let info = probe_video_info(&input_path)?;
    let (vcodec, _) = detect_video_encoder();
    let pw_opt = prepare_watermark(watermark.as_ref(), 1280)?;
    let _wm_cleanup = TempCleanup(
        pw_opt
            .as_ref()
            .map(|p| vec![p.png_path.clone()])
            .unwrap_or_default(),
    );
    let mut args = vec![
        "-y".into(),
        "-ss".into(),
        format!("{:.3}", start_sec.max(0.0)),
        "-i".into(),
        input_path,
    ];
    if !info.has_audio {
        args.extend([
            "-t".into(),
            format!("{:.3}", duration_sec.max(0.2)),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "anullsrc=channel_layout=stereo:sample_rate=44100".into(),
        ]);
    }
    if let Some(ref pw) = pw_opt {
        args.extend(["-i".into(), pw.png_path.to_string_lossy().to_string()]);
    }
    args.extend(["-t".into(), format!("{:.3}", duration_sec.max(0.2))]);

    let audio_in = if info.has_audio { "0:a:0" } else { "1:a:0" };
    if let Some(ref pw) = pw_opt {
        let wm_idx = if info.has_audio { 1 } else { 2 };
        let fc = format!(
            "[0:v]scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=30[vbase];{}",
            build_watermark_overlay_stage("[vbase]", wm_idx, pw)
        );
        args.extend([
            "-filter_complex".into(),
            fc,
            "-map".into(),
            "[vout]".into(),
            "-map".into(),
            audio_in.into(),
        ]);
    } else {
        args.extend([
            "-vf".into(),
            "scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=30,format=yuv420p".into(),
            "-map".into(),
            "0:v:0".into(),
            "-map".into(),
            audio_in.into(),
        ]);
    }
    args.extend(["-c:v".into(), vcodec.into()]);
    if vcodec == "h264_videotoolbox" {
        args.extend(["-b:v".into(), "1800k".into(), "-allow_sw".into(), "1".into()]);
    } else if vcodec == "h264_nvenc" {
        args.extend(["-preset".into(), "p4".into(), "-cq".into(), "26".into()]);
    } else {
        args.extend(["-crf".into(), "26".into(), "-preset".into(), "faster".into()]);
    }

    args.extend([
        "-c:a".into(),
        "aac".into(),
        "-ar".into(),
        "44100".into(),
        "-ac".into(),
        "2".into(),
        "-b:a".into(),
        "128k".into(),
        "-movflags".into(),
        "+faststart".into(),
    ]);
    if !info.has_audio {
        // Bound infinite anullsrc when duration_sec is None
        args.push("-shortest".into());
    }
    args.push(output_path.clone());

    run_ffmpeg(&args)?;
    Ok(output_path)
}

#[tauri::command]
pub async fn export_whatsapp_clip_ffmpeg(
    input_path: String,
    output_path: String,
    start_sec: f64,
    duration_sec: f64,
    freeze_sec: Option<f64>,
    pause_duration: Option<f64>,
    overlay_base64: Option<String>,
    voiceover_base64: Option<String>,
    freeze_stops: Option<Vec<FreezeStopSpec>>,
    append_clean_replay: Option<bool>,
    speed_segments: Option<Vec<SpeedSegmentSpec>>,
    watermark: Option<WatermarkSpec>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        export_whatsapp_clip_ffmpeg_sync(
            input_path,
            output_path,
            start_sec,
            duration_sec,
            freeze_sec,
            pause_duration,
            overlay_base64,
            voiceover_base64,
            freeze_stops,
            append_clean_replay,
            speed_segments,
            watermark,
        )
    })
    .await
    .map_err(|e| format!("Task ekspor WhatsApp gagal: {}", e))?
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerticalFrameSpec {
    pub frame_base64: String,
    pub video_y: u32,
    pub video_h: u32,
    pub video_fit: String,
    #[serde(default)]
    pub focus_x: Option<f64>,
    #[serde(default)]
    pub focus_points: Option<Vec<[f64; 2]>>,
}

pub fn build_vertical_crop_x_expr(
    focus_x: Option<f64>,
    focus_points: Option<&[[f64; 2]]>,
) -> String {
    let mut pts: Vec<[f64; 2]> = focus_points
        .unwrap_or(&[])
        .iter()
        .filter(|p| p[0].is_finite() && p[1].is_finite() && p[0] >= 0.0)
        .map(|p| [p[0], p[1].clamp(0.0, 1.0)])
        .collect();
    pts.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap_or(std::cmp::Ordering::Equal));
    let mut clean: Vec<[f64; 2]> = Vec::with_capacity(pts.len());
    for p in pts {
        if let Some(last) = clean.last_mut() {
            if (p[0] - last[0]).abs() < 0.02 {
                last[1] = p[1];
                continue;
            }
        }
        clean.push(p);
    }

    if clean.len() >= 2 {
        let mut expr = format!("{:.4}", clean[clean.len() - 1][1]);
        for i in (0..clean.len() - 1).rev() {
            let [t0, x0] = clean[i];
            let [t1, x1] = clean[i + 1];
            let dt = (t1 - t0).max(0.02);
            let seg = format!(
                "{:.4}+({:.4})*(t-{:.3})/{:.3}",
                x0,
                x1 - x0,
                t0,
                dt
            );
            expr = format!("if(lt(t\\,{:.3})\\,{}\\,{})", t1, seg, expr);
        }
        if clean[0][0] > 0.001 {
            expr = format!("if(lt(t\\,{:.3})\\,{:.4}\\,{})", clean[0][0], clean[0][1], expr);
        }
        format!("clip(iw*({})-ow/2\\,0\\,iw-ow)", expr)
    } else if clean.len() == 1 {
        format!("clip(iw*{:.4}-ow/2\\,0\\,iw-ow)", clean[0][1])
    } else {
        let fx = focus_x.unwrap_or(0.5).clamp(0.0, 1.0);
        format!("(iw-ow)*{:.4}", fx)
    }
}

pub fn build_vertical_frame_filter_graph(
    out_w: u32,
    out_h: u32,
    frame_idx: usize,
    video_y: u32,
    video_h: u32,
    video_fit: &str,
    focus_x: Option<f64>,
    focus_points: Option<&[[f64; 2]]>,
) -> String {
    let vy = (video_y & !1).min(out_h.saturating_sub(2));
    let vh = (video_h & !1).clamp(2, out_h.saturating_sub(vy));
    if video_fit.eq_ignore_ascii_case("contain") {
        format!(
            "[{f}:v]scale={w}:{h},format=rgba[card];[0:v]split=2[vbg][vfg];[vbg]scale={w}:{vh}:force_original_aspect_ratio=increase,crop={w}:{vh},boxblur=20:5[vbgb];[vfg]scale={w}:{vh}:force_original_aspect_ratio=decrease[vfgs];[vbgb][vfgs]overlay=(W-w)/2:(H-h)/2,setsar=1[vid];[card][vid]overlay=0:{vy}:shortest=1,setsar=1,fps=30,format=yuv420p[vout]",
            f = frame_idx,
            w = out_w,
            h = out_h,
            vy = vy,
            vh = vh
        )
    } else {
        let x_expr = build_vertical_crop_x_expr(focus_x, focus_points);
        format!(
            "[{f}:v]scale={w}:{h},format=rgba[card];[0:v]scale={w}:{vh}:force_original_aspect_ratio=increase,crop={w}:{vh}:{x}:0,setsar=1[vid];[card][vid]overlay=0:{vy}:shortest=1,setsar=1,fps=30,format=yuv420p[vout]",
            f = frame_idx,
            w = out_w,
            h = out_h,
            vy = vy,
            vh = vh,
            x = x_expr
        )
    }
}

pub fn build_format_filter_graph(
    out_w: u32,
    out_h: u32,
    vertical_9x16: bool,
) -> (Option<String>, Option<String>) {
    if vertical_9x16 {
        let fc = format!(
            "[0:v]split=2[bg][fg];[bg]scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},boxblur=20:5[bgb];[fg]scale={w}:-2:force_original_aspect_ratio=decrease[fgs];[bgb][fgs]overlay=(W-w)/2:(H-h)/2,setsar=1,fps=30,format=yuv420p[vout]",
            w = out_w,
            h = out_h
        );
        (None, Some(fc))
    } else {
        let vf = format!(
            "scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=30,format=yuv420p",
            w = out_w,
            h = out_h
        );
        (Some(vf), None)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn export_formatted_clip_ffmpeg_sync(
    input_path: String,
    output_path: String,
    start_sec: Option<f64>,
    duration_sec: Option<f64>,
    target_height: Option<u32>,
    crf: Option<u8>,
    vertical_9x16: Option<bool>,
    remove_input: Option<bool>,
    watermark: Option<WatermarkSpec>,
    vertical_frame: Option<VerticalFrameSpec>,
) -> Result<String, String> {
    if !Path::new(&input_path).exists() {
        return Err(format!("File video input tidak ditemukan: {}", input_path));
    }
    ensure_parent_dir(&output_path)?;

    let q_crf = crf.unwrap_or(23).clamp(16, 32);
    let is_vertical = vertical_9x16.unwrap_or(false);
    let h = match target_height {
        Some(v) if v >= 2160 => 2160u32,
        Some(v) if v <= 720 => 720u32,
        _ => 1080u32,
    };
    let (base_w, base_h) = target_dimensions(Some(h));
    let (out_w, out_h) = if is_vertical {
        (base_h, base_w)
    } else {
        (base_w, base_h)
    };

    let info = probe_video_info(&input_path)?;
    let (vcodec, _) = detect_video_encoder();
    let pw_opt = prepare_watermark(watermark.as_ref(), out_w)?;
    let mut temp_files = Vec::new();
    if let Some(ref pw) = pw_opt {
        temp_files.push(pw.png_path.clone());
    }

    let vframe_spec = if is_vertical {
        match vertical_frame {
            Some(ref vf) if !vf.frame_base64.trim().is_empty() => {
                let p = decode_base64_to_temp(&vf.frame_base64, "futsaltag_vframe", "png")?;
                temp_files.push(p.clone());
                Some((p, vf))
            }
            _ => None,
        }
    } else {
        None
    };
    let _tmp_cleanup = TempCleanup(temp_files);

    let mut args = vec!["-y".into()];
    if let Some(ss) = start_sec {
        args.extend(["-ss".into(), format!("{:.3}", ss.max(0.0))]);
    }
    args.extend(["-i".into(), input_path.clone()]);
    let mut next_input_idx = 1usize;
    let effective_dur = duration_sec.map(|d| d.max(0.2)).or_else(|| {
        let rem = info.duration - start_sec.unwrap_or(0.0);
        if rem.is_finite() && rem > 0.05 {
            Some(rem.max(0.2))
        } else {
            None
        }
    });

    let audio_in = if info.has_audio {
        "0:a:0".to_string()
    } else {
        if let Some(dur) = effective_dur {
            args.extend(["-t".into(), format!("{:.3}", dur)]);
        }
        args.extend([
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "anullsrc=channel_layout=stereo:sample_rate=44100".into(),
        ]);
        let idx = next_input_idx;
        next_input_idx += 1;
        format!("{}:a:0", idx)
    };

    let vframe_idx_opt = if let Some((ref vp, _)) = vframe_spec {
        args.extend(["-loop".into(), "1".into(), "-i".into(), vp.to_string_lossy().to_string()]);
        let idx = next_input_idx;
        next_input_idx += 1;
        Some(idx)
    } else {
        None
    };

    let wm_idx_opt = if let Some(ref pw) = pw_opt {
        args.extend(["-i".into(), pw.png_path.to_string_lossy().to_string()]);
        let idx = next_input_idx;
        Some(idx)
    } else {
        None
    };

    if let Some(dur) = duration_sec.map(|d| d.max(0.2)).or_else(|| {
        if !info.has_audio { effective_dur } else { None }
    }) {
        args.extend(["-t".into(), format!("{:.3}", dur)]);
    }

    let (vf_opt, fc_opt) = if let (Some(f_idx), Some((_, vf))) = (vframe_idx_opt, &vframe_spec) {
        (
            None,
            Some(build_vertical_frame_filter_graph(
                out_w,
                out_h,
                f_idx,
                vf.video_y,
                vf.video_h,
                &vf.video_fit,
                vf.focus_x,
                vf.focus_points.as_deref(),
            )),
        )
    } else {
        build_format_filter_graph(out_w, out_h, is_vertical)
    };

    if let (Some(pw), Some(wm_idx)) = (&pw_opt, wm_idx_opt) {
        let base_fc = if let Some(fc) = fc_opt {
            fc.replace("[vout]", "[vbase]")
        } else {
            format!("[0:v]{}[vbase]", vf_opt.unwrap_or_default())
        };
        let combined_fc = format!("{};{}", base_fc, build_watermark_overlay_stage("[vbase]", wm_idx, pw));
        args.extend([
            "-filter_complex".into(),
            combined_fc,
            "-map".into(),
            "[vout]".into(),
            "-map".into(),
            audio_in,
        ]);
    } else if let Some(fc) = fc_opt {
        args.extend([
            "-filter_complex".into(),
            fc,
            "-map".into(),
            "[vout]".into(),
            "-map".into(),
            audio_in,
        ]);
    } else if let Some(vf) = vf_opt {
        args.extend([
            "-vf".into(),
            vf,
            "-map".into(),
            "0:v:0".into(),
            "-map".into(),
            audio_in,
        ]);
    }

    args.extend(["-c:v".into(), vcodec.into()]);
    if vcodec == "h264_videotoolbox" {
        let br = if h >= 2160 {
            if q_crf <= 19 {
                "28000k"
            } else if q_crf <= 24 {
                "18000k"
            } else {
                "10000k"
            }
        } else if q_crf <= 19 {
            "8000k"
        } else if q_crf <= 24 {
            "4500k"
        } else {
            "1800k"
        };
        args.extend(["-b:v".into(), br.into(), "-allow_sw".into(), "1".into()]);
    } else if vcodec == "h264_nvenc" {
        args.extend(["-preset".into(), "p4".into(), "-cq".into(), q_crf.to_string()]);
    } else {
        args.extend([
            "-crf".into(),
            q_crf.to_string(),
            "-preset".into(),
            "veryfast".into(),
        ]);
    }

    args.extend([
        "-c:a".into(),
        "aac".into(),
        "-ar".into(),
        "44100".into(),
        "-ac".into(),
        "2".into(),
        "-b:a".into(),
        "128k".into(),
        "-movflags".into(),
        "+faststart".into(),
    ]);
    if !info.has_audio {
        // Bound infinite anullsrc when duration_sec is None
        args.push("-shortest".into());
    }
    args.push(output_path.clone());

    run_ffmpeg(&args)?;
    if remove_input.unwrap_or(false) && input_path != output_path {
        let _ = fs::remove_file(&input_path);
    }
    Ok(output_path)
}

#[tauri::command]
pub async fn export_formatted_clip_ffmpeg(
    input_path: String,
    output_path: String,
    start_sec: Option<f64>,
    duration_sec: Option<f64>,
    target_height: Option<u32>,
    crf: Option<u8>,
    vertical_9x16: Option<bool>,
    remove_input: Option<bool>,
    watermark: Option<WatermarkSpec>,
    vertical_frame: Option<VerticalFrameSpec>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        export_formatted_clip_ffmpeg_sync(
            input_path,
            output_path,
            start_sec,
            duration_sec,
            target_height,
            crf,
            vertical_9x16,
            remove_input,
            watermark,
            vertical_frame,
        )
    })
    .await
    .map_err(|e| format!("Task format ekspor gagal: {}", e))?
}

pub fn save_overlay_frame_png_sync(
    dir_path: String,
    frame_index: u32,
    png_base64: String,
) -> Result<String, String> {
    fs::create_dir_all(&dir_path)
        .map_err(|e| format!("Gagal membuat folder overlay '{}': {}", dir_path, e))?;
    let clean = if let Some(idx) = png_base64.find("base64,") {
        &png_base64[idx + 7..]
    } else {
        png_base64.as_str()
    };
    let bytes = BASE64_STANDARD
        .decode(clean.trim())
        .map_err(|e| format!("Gagal decode PNG frame {}: {}", frame_index, e))?;
    let frame_path = Path::new(&dir_path).join(format!("frame_{:05}.png", frame_index));
    fs::write(&frame_path, bytes)
        .map_err(|e| format!("Gagal menulis frame {}: {}", frame_path.display(), e))?;
    Ok(frame_path.to_string_lossy().to_string())
}

#[tauri::command]
pub async fn save_overlay_frame_png(
    dir_path: String,
    frame_index: u32,
    png_base64: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        save_overlay_frame_png_sync(dir_path, frame_index, png_base64)
    })
    .await
    .map_err(|e| format!("Task simpan frame gagal: {}", e))?
}

#[tauri::command]
pub fn cleanup_temp_dir(dir_path: String) -> Result<(), String> {
    let target = PathBuf::from(&dir_path);
    let sys_tmp = std::env::temp_dir();
    if target.starts_with(&sys_tmp) && target.exists() {
        fs::remove_dir_all(&target)
            .map_err(|e| format!("Gagal membersihkan folder temp '{}': {}", dir_path, e))?;
    }
    Ok(())
}

pub fn burn_animated_telestration_clip_ffmpeg_sync(
    input_path: String,
    output_path: String,
    start_sec: f64,
    duration_sec: f64,
    overlay_frames_dir: String,
    overlay_fps: f64,
    freeze_sec: Option<f64>,
    pause_duration: Option<f64>,
    freeze_overlay_base64: Option<String>,
    camera_zoom: Option<[f64; 3]>,
    voiceover_base64: Option<String>,
    target_height: Option<u32>,
    freeze_stops: Option<Vec<FreezeStopSpec>>,
    append_clean_replay: Option<bool>,
    speed_segments: Option<Vec<SpeedSegmentSpec>>,
    watermark: Option<WatermarkSpec>,
) -> Result<String, String> {
    if !Path::new(&input_path).exists() {
        return Err(format!("File video input tidak ditemukan: {}", input_path));
    }
    if !Path::new(&overlay_frames_dir).exists() {
        return Err(format!("Folder sequence overlay tidak ditemukan: {}", overlay_frames_dir));
    }
    ensure_parent_dir(&output_path)?;

    let info = probe_video_info(&input_path)?;
    let (out_w, out_h) = target_dimensions(target_height);
    let (fit_w, fit_h, off_x, off_y) = fit_dimensions_in_box(info.width, info.height, out_w, out_h);
    let (vcodec, vflags) = encoder_flags_for_dimensions(out_w, out_h);

    let now = unique_temp_nonce();
    let temp_dir = std::env::temp_dir();
    let mut cleanup = TempCleanup(Vec::new());

    let dur_total = duration_sec.max(0.2);
    let fps_val = overlay_fps.clamp(2.0, 30.0);
    let seq_pattern = format!("{}/frame_%05d.png", overlay_frames_dir.replace('\\', "/"));

    let moving_burned = temp_dir.join(format!("futsaltag_anim_moving_{}.mp4", now));
    cleanup.0.push(moving_burned.clone());
    let moving_str = moving_burned.to_string_lossy().to_string();

    let mut anim_args = vec![
        "-y".into(),
        "-accurate_seek".into(),
        "-ss".into(),
        format!("{:.3}", start_sec.max(0.0)),
        "-i".into(),
        input_path.clone(),
        "-framerate".into(),
        format!("{:.3}", fps_val),
        "-i".into(),
        seq_pattern,
    ];
    if !info.has_audio {
        anim_args.extend([
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "anullsrc=channel_layout=stereo:sample_rate=44100".into(),
        ]);
    }
    let anim_fc = if info.has_audio {
        format!(
            "[0:v]trim=duration={dur:.3},setpts=PTS-STARTPTS,scale={fw}:{fh}:flags=lanczos,pad={w}:{h}:{ox}:{oy},setsar=1,fps=30,format=rgb24[bg];[1:v]setpts=PTS-STARTPTS,scale={fw}:{fh}:flags=lanczos,fps=30,format=rgba[fg];[bg][fg]overlay={ox}:{oy}:format=rgb:eof_action=pass,format=yuv420p[v];[0:a:0]atrim=duration={dur:.3},asetpts=PTS-STARTPTS,aresample=async=1[a]",
            dur = dur_total,
            fw = fit_w,
            fh = fit_h,
            w = out_w,
            h = out_h,
            ox = off_x,
            oy = off_y
        )
    } else {
        format!(
            "[0:v]trim=duration={dur:.3},setpts=PTS-STARTPTS,scale={fw}:{fh}:flags=lanczos,pad={w}:{h}:{ox}:{oy},setsar=1,fps=30,format=rgb24[bg];[1:v]setpts=PTS-STARTPTS,scale={fw}:{fh}:flags=lanczos,fps=30,format=rgba[fg];[bg][fg]overlay={ox}:{oy}:format=rgb:eof_action=pass,format=yuv420p[v]",
            dur = dur_total,
            fw = fit_w,
            fh = fit_h,
            w = out_w,
            h = out_h,
            ox = off_x,
            oy = off_y
        )
    };
    anim_args.extend(["-filter_complex".into(), anim_fc, "-map".into(), "[v]".into()]);
    if info.has_audio {
        anim_args.extend(["-map".into(), "[a]".into()]);
    } else {
        anim_args.extend(["-map".into(), "2:a:0".into()]);
    }
    anim_args.extend(["-t".into(), format!("{:.3}", dur_total), "-c:v".into(), vcodec.into()]);
    for f in &vflags {
        anim_args.push((*f).into());
    }
    anim_args.extend([
        "-c:a".into(),
        "aac".into(),
        "-ar".into(),
        "44100".into(),
        "-ac".into(),
        "2".into(),
        "-b:a".into(),
        "128k".into(),
        "-movflags".into(),
        "+faststart".into(),
        moving_str.clone(),
    ]);
    run_ffmpeg(&anim_args)?;

    finalize_animated_moving_mp4(
        &input_path,
        &moving_str,
        &output_path,
        start_sec,
        dur_total,
        info.width,
        info.height,
        info.has_audio,
        out_w,
        out_h,
        freeze_sec,
        pause_duration,
        freeze_overlay_base64,
        camera_zoom,
        voiceover_base64,
        freeze_stops,
        append_clean_replay,
        speed_segments,
        watermark,
        &now,
        &mut cleanup,
    )
}

#[allow(clippy::too_many_arguments)]
fn finalize_animated_moving_mp4(
    input_path: &str,
    moving_str: &str,
    output_path: &str,
    start_sec: f64,
    dur_total: f64,
    info_width: u32,
    info_height: u32,
    info_has_audio: bool,
    out_w: u32,
    out_h: u32,
    freeze_sec: Option<f64>,
    pause_duration: Option<f64>,
    freeze_overlay_base64: Option<String>,
    camera_zoom: Option<[f64; 3]>,
    voiceover_base64: Option<String>,
    freeze_stops: Option<Vec<FreezeStopSpec>>,
    append_clean_replay: Option<bool>,
    speed_segments: Option<Vec<SpeedSegmentSpec>>,
    watermark: Option<WatermarkSpec>,
    now: &str,
    cleanup: &mut TempCleanup,
) -> Result<String, String> {
    let temp_dir = std::env::temp_dir();
    let voiceover_path = match voiceover_base64 {
        Some(ref vo) if !vo.trim().is_empty() => {
            let p = decode_base64_to_temp(vo, "futsaltag_anim_vo", "webm")?;
            cleanup.0.push(p.clone());
            Some(p)
        }
        _ => None,
    };

    let pause_dur = pause_duration.unwrap_or(0.0);
    let clean_replay = append_clean_replay.unwrap_or(false);
    let stops = normalize_freeze_stops(
        freeze_stops,
        freeze_sec.unwrap_or(start_sec + dur_total * 0.5),
        pause_dur,
        freeze_overlay_base64,
        start_sec,
        start_sec + dur_total,
    );

    let base_out = if voiceover_path.is_some() {
        let pre = temp_dir.join(format!("futsaltag_anim_premix_{}.mp4", now));
        cleanup.0.push(pre.clone());
        pre.to_string_lossy().to_string()
    } else {
        output_path.to_string()
    };

    let rel_speed_segs: Vec<SpeedSegmentSpec> = normalize_speed_segments(
        speed_segments,
        start_sec.max(0.0),
        start_sec.max(0.0) + dur_total,
    )
    .into_iter()
    .map(|s| SpeedSegmentSpec {
        start_sec: (s.start_sec - start_sec.max(0.0)).max(0.0),
        end_sec: (s.end_sec - start_sec.max(0.0)).clamp(0.0, dur_total),
        rate: s.rate,
    })
    .collect();

    if !stops.is_empty() || !rel_speed_segs.is_empty() || clean_replay {
        let mut parts: Vec<String> = Vec::new();
        let mut cursor_offset = 0.0;

        for (idx, stop) in stops.iter().enumerate() {
            let stop_offset = (stop.time - start_sec).clamp(0.0, dur_total);
            render_partitioned_moving_slices(
                moving_str,
                cursor_offset,
                stop_offset,
                out_w,
                out_h,
                true,
                &rel_speed_segs,
                &format!("futsaltag_anim_m_{}_{}", now, idx),
                &mut parts,
                cleanup,
            )?;

            let freeze_overlay_path = match stop.overlay_base64 {
                Some(ref b64) if !b64.trim().is_empty() => {
                    let p = decode_base64_to_temp(
                        b64,
                        &format!("futsaltag_anim_freeze_ov_{}", idx),
                        "png",
                    )?;
                    cleanup.0.push(p.clone());
                    Some(p)
                }
                _ => None,
            };

            let pf = temp_dir.join(format!("futsaltag_anim_freeze_{}_{}.mp4", now, idx));
            cleanup.0.push(pf.clone());
            let pf_str = pf.to_string_lossy().to_string();
            render_freeze_segment_ffmpeg(
                input_path,
                stop.time,
                stop.duration,
                freeze_overlay_path.as_ref(),
                info_width,
                info_height,
                out_w,
                out_h,
                camera_zoom,
                &pf_str,
            )?;
            parts.push(pf_str);
            cursor_offset = stop_offset;
        }

        render_partitioned_moving_slices(
            moving_str,
            cursor_offset,
            dur_total,
            out_w,
            out_h,
            true,
            &rel_speed_segs,
            &format!("futsaltag_anim_tail_{}", now),
            &mut parts,
            cleanup,
        )?;

        if clean_replay {
            let p_replay = temp_dir.join(format!("futsaltag_anim_replay_{}.mp4", now));
            cleanup.0.push(p_replay.clone());
            let p_replay_str = p_replay.to_string_lossy().to_string();
            let args = build_norm_segment_args(
                input_path,
                &p_replay_str,
                start_sec.max(0.0),
                dur_total,
                out_w,
                out_h,
                info_has_audio,
            );
            run_ffmpeg(&args)?;
            parts.push(p_replay_str);
        }

        if parts.len() == 1 {
            fs::copy(&parts[0], &base_out)
                .map_err(|e| format!("Gagal menyalin segmen animasi: {}", e))?;
        } else {
            concat_playlist_ffmpeg_sync(parts, base_out.clone(), Some(false))?;
        }
    } else {
        fs::copy(moving_str, &base_out)
            .map_err(|e| format!("Gagal menyalin video animasi: {}", e))?;
    }

    if let Some(ref vp) = voiceover_path {
        let mix_args = vec![
            "-y".into(),
            "-i".into(),
            base_out,
            "-i".into(),
            vp.to_string_lossy().to_string(),
            "-filter_complex".into(),
            "[0:a][1:a]amix=inputs=2:duration=first:dropout_transition=2:weights=1.2 4.0[aout]".into(),
            "-map".into(),
            "0:v:0".into(),
            "-map".into(),
            "[aout]".into(),
            "-c:v".into(),
            "copy".into(),
            "-c:a".into(),
            "aac".into(),
            "-ar".into(),
            "44100".into(),
            "-ac".into(),
            "2".into(),
            "-movflags".into(),
            "+faststart".into(),
            output_path.to_string(),
        ];
        run_ffmpeg(&mix_args)?;
    }

    let out_owned = output_path.to_string();
    apply_watermark_overlay_ffmpeg(&out_owned, watermark.as_ref())?;
    Ok(out_owned)
}

struct AnimatedPipeSession {
    child: Child,
    stdin: Option<ChildStdin>,
    stderr_handle: Option<JoinHandle<String>>,
    moving_path: PathBuf,
    input_path: String,
    start_sec: f64,
    duration_sec: f64,
    out_w: u32,
    out_h: u32,
    info_width: u32,
    info_height: u32,
    info_has_audio: bool,
    expected_frame_bytes: usize,
    frames_written: u32,
}

static ANIMATED_PIPE_SESSIONS: OnceLock<Mutex<HashMap<String, AnimatedPipeSession>>> =
    OnceLock::new();

fn animated_pipe_sessions() -> &'static Mutex<HashMap<String, AnimatedPipeSession>> {
    ANIMATED_PIPE_SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn start_animated_overlay_pipe_sync(
    input_path: String,
    start_sec: f64,
    duration_sec: f64,
    overlay_width: u32,
    overlay_height: u32,
    overlay_fps: f64,
    target_height: Option<u32>,
) -> Result<String, String> {
    if !Path::new(&input_path).exists() {
        return Err(format!("File video input tidak ditemukan: {}", input_path));
    }
    if overlay_width == 0 || overlay_height == 0 {
        return Err("Dimensi overlay pipe tidak valid.".to_string());
    }
    if EXPORT_CANCELLED.load(Ordering::SeqCst) {
        return Err("Ekspor dibatalkan oleh pengguna.".to_string());
    }

    let info = probe_video_info(&input_path)?;
    let (out_w, out_h) = target_dimensions(target_height);
    let (fit_w, fit_h, off_x, off_y) = fit_dimensions_in_box(info.width, info.height, out_w, out_h);
    let (vcodec, vflags) = encoder_flags_for_dimensions(out_w, out_h);

    let now_nonce = unique_temp_nonce();
    let session_id = format!("pipe_{}", now_nonce);
    let moving_path = std::env::temp_dir().join(format!("futsaltag_pipe_moving_{}.mp4", now_nonce));
    let moving_str = moving_path.to_string_lossy().to_string();

    let dur_total = duration_sec.max(0.2);
    let fps_val = overlay_fps.clamp(2.0, 30.0);
    let mut anim_args = vec![
        "-y".into(),
        "-v".into(),
        "error".into(),
        "-accurate_seek".into(),
        "-ss".into(),
        format!("{:.3}", start_sec.max(0.0)),
        "-i".into(),
        input_path.clone(),
        "-f".into(),
        "rawvideo".into(),
        "-pix_fmt".into(),
        "rgba".into(),
        "-s".into(),
        format!("{}x{}", overlay_width, overlay_height),
        "-framerate".into(),
        format!("{:.3}", fps_val),
        "-i".into(),
        "pipe:0".into(),
    ];
    if !info.has_audio {
        anim_args.extend([
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "anullsrc=channel_layout=stereo:sample_rate=44100".into(),
        ]);
    }
    let anim_fc = if info.has_audio {
        format!(
            "[0:v]trim=duration={dur:.3},setpts=PTS-STARTPTS,scale={fw}:{fh}:flags=lanczos,pad={w}:{h}:{ox}:{oy},setsar=1,fps=30,format=rgb24[bg];[1:v]setpts=PTS-STARTPTS,scale={fw}:{fh}:flags=lanczos,fps=30,format=rgba[fg];[bg][fg]overlay={ox}:{oy}:format=rgb:eof_action=pass,format=yuv420p[v];[0:a:0]atrim=duration={dur:.3},asetpts=PTS-STARTPTS,aresample=async=1[a]",
            dur = dur_total,
            fw = fit_w,
            fh = fit_h,
            w = out_w,
            h = out_h,
            ox = off_x,
            oy = off_y
        )
    } else {
        format!(
            "[0:v]trim=duration={dur:.3},setpts=PTS-STARTPTS,scale={fw}:{fh}:flags=lanczos,pad={w}:{h}:{ox}:{oy},setsar=1,fps=30,format=rgb24[bg];[1:v]setpts=PTS-STARTPTS,scale={fw}:{fh}:flags=lanczos,fps=30,format=rgba[fg];[bg][fg]overlay={ox}:{oy}:format=rgb:eof_action=pass,format=yuv420p[v]",
            dur = dur_total,
            fw = fit_w,
            fh = fit_h,
            w = out_w,
            h = out_h,
            ox = off_x,
            oy = off_y
        )
    };
    anim_args.extend(["-filter_complex".into(), anim_fc, "-map".into(), "[v]".into()]);
    if info.has_audio {
        anim_args.extend(["-map".into(), "[a]".into()]);
    } else {
        anim_args.extend(["-map".into(), "2:a:0".into()]);
    }
    anim_args.extend(["-t".into(), format!("{:.3}", dur_total), "-c:v".into(), vcodec.into()]);
    for f in &vflags {
        anim_args.push((*f).into());
    }
    anim_args.extend([
        "-c:a".into(),
        "aac".into(),
        "-ar".into(),
        "44100".into(),
        "-ac".into(),
        "2".into(),
        "-b:a".into(),
        "128k".into(),
        "-movflags".into(),
        "+faststart".into(),
        moving_str,
    ]);

    let ffmpeg = resolve_bin("ffmpeg");
    let mut child = silent_command(&ffmpeg)
        .args(&anim_args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Gagal memulai pipe FFmpeg ({}): {}", ffmpeg, e))?;

    let stdin = child.stdin.take();
    let stderr_handle = child.stderr.take().map(|err| {
        std::thread::spawn(move || {
            let mut buf = String::new();
            let mut reader = BufReader::new(err);
            let _ = reader.read_to_string(&mut buf);
            buf
        })
    });

    let expected_frame_bytes = (overlay_width as usize)
        .checked_mul(overlay_height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "Ukuran frame overlay melebihi batas.".to_string())?;

    let session = AnimatedPipeSession {
        child,
        stdin,
        stderr_handle,
        moving_path,
        input_path,
        start_sec,
        duration_sec: dur_total,
        out_w,
        out_h,
        info_width: info.width,
        info_height: info.height,
        info_has_audio: info.has_audio,
        expected_frame_bytes,
        frames_written: 0,
    };

    let mut map = animated_pipe_sessions()
        .lock()
        .map_err(|_| "Session pipe terkunci.".to_string())?;
    map.insert(session_id.clone(), session);
    Ok(session_id)
}

pub fn write_animated_overlay_frame_sync(session_id: &str, bytes: &[u8]) -> Result<(), String> {
    if EXPORT_CANCELLED.load(Ordering::SeqCst) {
        return Err("Ekspor dibatalkan oleh pengguna.".to_string());
    }
    let mut map = animated_pipe_sessions()
        .lock()
        .map_err(|_| "Session pipe terkunci.".to_string())?;
    let session = map
        .get_mut(session_id)
        .ok_or_else(|| format!("Session pipe '{}' tidak ditemukan.", session_id))?;
    if bytes.len() != session.expected_frame_bytes {
        return Err(format!(
            "Ukuran frame RGBA tidak cocok: {} byte (harus {} byte).",
            bytes.len(),
            session.expected_frame_bytes
        ));
    }
    let stdin = session
        .stdin
        .as_mut()
        .ok_or_else(|| "Stdin pipe FFmpeg sudah ditutup.".to_string())?;
    stdin
        .write_all(bytes)
        .map_err(|e| format!("Gagal menulis frame RGBA ke pipe FFmpeg: {}", e))?;
    session.frames_written = session.frames_written.saturating_add(1);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn finish_animated_overlay_pipe_sync(
    session_id: String,
    output_path: String,
    freeze_sec: Option<f64>,
    pause_duration: Option<f64>,
    freeze_overlay_base64: Option<String>,
    camera_zoom: Option<[f64; 3]>,
    voiceover_base64: Option<String>,
    freeze_stops: Option<Vec<FreezeStopSpec>>,
    append_clean_replay: Option<bool>,
    speed_segments: Option<Vec<SpeedSegmentSpec>>,
    watermark: Option<WatermarkSpec>,
) -> Result<String, String> {
    let mut session = {
        let mut map = animated_pipe_sessions()
            .lock()
            .map_err(|_| "Session pipe terkunci.".to_string())?;
        map.remove(&session_id)
            .ok_or_else(|| format!("Session pipe '{}' tidak ditemukan.", session_id))?
    };

    let mut cleanup = TempCleanup(vec![session.moving_path.clone()]);
    drop(session.stdin.take());

    let status = loop {
        if EXPORT_CANCELLED.load(Ordering::SeqCst) {
            let _ = session.child.kill();
            let _ = session.child.wait();
            if let Some(h) = session.stderr_handle.take() {
                let _ = h.join();
            }
            return Err("Ekspor dibatalkan oleh pengguna.".to_string());
        }
        match session.child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(format!("Gagal memantau pipe FFmpeg: {}", e)),
        }
    };

    let stderr_txt = session
        .stderr_handle
        .take()
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    if !status.success() {
        let tail: Vec<&str> = stderr_txt.lines().rev().take(8).collect();
        let summary = tail.into_iter().rev().collect::<Vec<_>>().join(" | ");
        return Err(format!("Pipe FFmpeg gagal: {}", summary));
    }
    if session.frames_written == 0 {
        return Err("Tidak ada frame overlay yang dikirim ke pipe FFmpeg.".to_string());
    }

    ensure_parent_dir(&output_path)?;
    let moving_str = session.moving_path.to_string_lossy().to_string();
    let now = unique_temp_nonce();

    finalize_animated_moving_mp4(
        &session.input_path,
        &moving_str,
        &output_path,
        session.start_sec,
        session.duration_sec,
        session.info_width,
        session.info_height,
        session.info_has_audio,
        session.out_w,
        session.out_h,
        freeze_sec,
        pause_duration,
        freeze_overlay_base64,
        camera_zoom,
        voiceover_base64,
        freeze_stops,
        append_clean_replay,
        speed_segments,
        watermark,
        &now,
        &mut cleanup,
    )
}

pub fn abort_animated_overlay_pipe_sync(session_id: &str) {
    let session = animated_pipe_sessions()
        .lock()
        .ok()
        .and_then(|mut map| map.remove(session_id));
    if let Some(mut s) = session {
        drop(s.stdin.take());
        let _ = s.child.kill();
        let _ = s.child.wait();
        if let Some(h) = s.stderr_handle.take() {
            let _ = h.join();
        }
        let _ = fs::remove_file(&s.moving_path);
    }
}

#[tauri::command]
pub async fn start_animated_overlay_pipe(
    input_path: String,
    start_sec: f64,
    duration_sec: f64,
    overlay_width: u32,
    overlay_height: u32,
    overlay_fps: f64,
    target_height: Option<u32>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        start_animated_overlay_pipe_sync(
            input_path,
            start_sec,
            duration_sec,
            overlay_width,
            overlay_height,
            overlay_fps,
            target_height,
        )
    })
    .await
    .map_err(|e| format!("Task mulai pipe FFmpeg gagal: {}", e))?
}

#[tauri::command]
pub async fn write_animated_overlay_frame(request: tauri::ipc::Request<'_>) -> Result<(), String> {
    let session_id = request
        .headers()
        .get("x-session-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .ok_or_else(|| "Header x-session-id tidak ditemukan.".to_string())?;
    let bytes = match request.body() {
        tauri::ipc::InvokeBody::Raw(data) => data.clone(),
        _ => return Err("Body frame overlay harus berupa raw binary RGBA.".to_string()),
    };
    tauri::async_runtime::spawn_blocking(move || {
        write_animated_overlay_frame_sync(&session_id, &bytes)
    })
    .await
    .map_err(|e| format!("Task tulis frame pipe gagal: {}", e))?
}

#[tauri::command]
pub async fn finish_animated_overlay_pipe(
    session_id: String,
    output_path: String,
    freeze_sec: Option<f64>,
    pause_duration: Option<f64>,
    freeze_overlay_base64: Option<String>,
    camera_zoom: Option<[f64; 3]>,
    voiceover_base64: Option<String>,
    freeze_stops: Option<Vec<FreezeStopSpec>>,
    append_clean_replay: Option<bool>,
    speed_segments: Option<Vec<SpeedSegmentSpec>>,
    watermark: Option<WatermarkSpec>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        finish_animated_overlay_pipe_sync(
            session_id,
            output_path,
            freeze_sec,
            pause_duration,
            freeze_overlay_base64,
            camera_zoom,
            voiceover_base64,
            freeze_stops,
            append_clean_replay,
            speed_segments,
            watermark,
        )
    })
    .await
    .map_err(|e| format!("Task selesai pipe FFmpeg gagal: {}", e))?
}

#[tauri::command]
pub async fn abort_animated_overlay_pipe(session_id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        abort_animated_overlay_pipe_sync(&session_id);
    })
    .await
    .map_err(|e| format!("Task batal pipe FFmpeg gagal: {}", e))
}

#[tauri::command]
pub async fn burn_animated_telestration_clip_ffmpeg(
    input_path: String,
    output_path: String,
    start_sec: f64,
    duration_sec: f64,
    overlay_frames_dir: String,
    overlay_fps: f64,
    freeze_sec: Option<f64>,
    pause_duration: Option<f64>,
    freeze_overlay_base64: Option<String>,
    camera_zoom: Option<[f64; 3]>,
    voiceover_base64: Option<String>,
    target_height: Option<u32>,
    freeze_stops: Option<Vec<FreezeStopSpec>>,
    append_clean_replay: Option<bool>,
    speed_segments: Option<Vec<SpeedSegmentSpec>>,
    watermark: Option<WatermarkSpec>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        burn_animated_telestration_clip_ffmpeg_sync(
            input_path,
            output_path,
            start_sec,
            duration_sec,
            overlay_frames_dir,
            overlay_fps,
            freeze_sec,
            pause_duration,
            freeze_overlay_base64,
            camera_zoom,
            voiceover_base64,
            target_height,
            freeze_stops,
            append_clean_replay,
            speed_segments,
            watermark,
        )
    })
    .await
    .map_err(|e| format!("Task render telestrasi animasi gagal: {}", e))?
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnlineToolsStatus {
    pub yt_dlp_available: bool,
    pub yt_dlp_path: Option<String>,
    pub yt_dlp_version: Option<String>,
    pub ffmpeg_available: bool,
}

pub fn is_direct_stream_url(url: &str) -> bool {
    let trimmed = url.trim().to_ascii_lowercase();
    if trimmed.starts_with("rtsp://") || trimmed.starts_with("rtmp://") || trimmed.starts_with("rtmps://") {
        return true;
    }
    let path_only = trimmed.split(['?', '#']).next().unwrap_or("");
    [".mp4", ".mov", ".m4v", ".webm", ".mkv", ".m3u8", ".ts"]
        .iter()
        .any(|ext| path_only.ends_with(ext))
}

fn validate_online_url(url: &str) -> Result<String, String> {
    let u = url.trim();
    if u.is_empty() {
        return Err("URL video tidak boleh kosong.".to_string());
    }
    let low = u.to_ascii_lowercase();
    if !(low.starts_with("https://")
        || low.starts_with("http://")
        || low.starts_with("rtsp://")
        || low.starts_with("rtmp://")
        || low.starts_with("rtmps://"))
    {
        return Err("URL harus diawali https://, http://, rtsp://, atau rtmp://.".to_string());
    }
    Ok(u.to_string())
}

fn enriched_tool_path() -> String {
    let cur = std::env::var("PATH").unwrap_or_default();
    if !cfg!(target_os = "macos") {
        return cur;
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let mut parts: Vec<String> = cur
        .split(':')
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect();
    let mut extras = vec![
        "/opt/homebrew/bin".to_string(),
        "/usr/local/bin".to_string(),
    ];
    if !home.is_empty() {
        extras.push(format!("{}/.bun/bin", home));
        extras.push(format!("{}/.deno/bin", home));
    }
    for ex in extras {
        if !parts.iter().any(|p| p == &ex) {
            parts.push(ex);
        }
    }
    parts.join(":")
}

fn run_command_output_with_timeout(
    mut cmd: Command,
    timeout: Duration,
) -> Option<std::process::Output> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;

    let out_handle = child.stdout.take().map(|mut stdout| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout.read_to_end(&mut buf);
            buf
        })
    });
    let err_handle = child.stderr.take().map(|mut stderr| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stderr.read_to_end(&mut buf);
            buf
        })
    });

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };

    let stdout = out_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr = err_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    status.map(|st| std::process::Output {
        status: st,
        stdout,
        stderr,
    })
}

fn resolve_yt_dlp(app: Option<&tauri::AppHandle>, custom_path: Option<&str>) -> Option<String> {
    use tauri::Manager;
    let bin_name = if cfg!(target_os = "windows") {
        "yt-dlp.exe"
    } else {
        "yt-dlp"
    };

    if let Some(cp) = custom_path {
        let p = Path::new(cp.trim());
        if !cp.trim().is_empty() && p.is_file() {
            return Some(p.to_string_lossy().to_string());
        }
    }

    if let Some(app_handle) = app {
        if let Ok(data_dir) = app_handle.path().app_data_dir() {
            let p = data_dir.join("tools").join(bin_name);
            if p.is_file() {
                return Some(p.to_string_lossy().to_string());
            }
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for candidate in [
                dir.join(bin_name),
                dir.join("resources").join("bin").join(bin_name),
                dir.join("bin").join(bin_name),
            ] {
                if candidate.is_file() {
                    return Some(candidate.to_string_lossy().to_string());
                }
            }
        }
    }

    #[cfg(unix)]
    for candidate in ["/opt/homebrew/bin/yt-dlp", "/usr/local/bin/yt-dlp"] {
        if Path::new(candidate).is_file() {
            return Some(candidate.to_string());
        }
    }

    let mut probe = silent_command(bin_name);
    probe.env("PATH", enriched_tool_path()).arg("--version");
    if run_command_output_with_timeout(probe, Duration::from_secs(3))
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        return Some(bin_name.to_string());
    }
    None
}

#[tauri::command]
pub async fn check_online_tools_status(
    app: tauri::AppHandle,
    custom_yt_dlp_path: Option<String>,
) -> Result<OnlineToolsStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let ffmpeg_bin = resolve_bin("ffmpeg");
        let mut ff_cmd = silent_command(&ffmpeg_bin);
        ff_cmd.arg("-version");
        let ffmpeg_available = run_command_output_with_timeout(ff_cmd, Duration::from_secs(3))
            .map(|o| o.status.success())
            .unwrap_or(false);

        let yt_path = resolve_yt_dlp(Some(&app), custom_yt_dlp_path.as_deref());
        let yt_ver = yt_path.as_ref().and_then(|p| {
            let mut yt_cmd = silent_command(p);
            yt_cmd.env("PATH", enriched_tool_path()).arg("--version");
            run_command_output_with_timeout(yt_cmd, Duration::from_secs(5))
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        });

        OnlineToolsStatus {
            yt_dlp_available: yt_path.is_some(),
            yt_dlp_path: yt_path,
            yt_dlp_version: yt_ver,
            ffmpeg_available,
        }
    })
    .await
    .map_err(|e| format!("Task pemeriksaan tool online gagal: {}", e))
}

#[tauri::command]
pub async fn install_yt_dlp_tool(app: tauri::AppHandle) -> Result<String, String> {
    use tauri::Manager;
    let data_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("Gagal mengakses folder AppData: {}", e))?;
    let tools_dir = data_dir.join("tools");
    fs::create_dir_all(&tools_dir)
        .map_err(|e| format!("Gagal membuat folder tools: {}", e))?;

    let (bin_name, dl_url) = if cfg!(target_os = "windows") {
        (
            "yt-dlp.exe",
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe",
        )
    } else if cfg!(target_os = "macos") {
        (
            "yt-dlp",
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_macos",
        )
    } else {
        (
            "yt-dlp",
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp",
        )
    };

    let target = tools_dir.join(bin_name);
    let target_str = target.to_string_lossy().to_string();

    tauri::async_runtime::spawn_blocking(move || {
        let out = silent_command("curl")
            .args(["-L", "--fail", "--silent", "--show-error", "-o", &target_str, dl_url])
            .output()
            .map_err(|e| format!("Gagal menjalankan curl untuk mengunduh yt-dlp: {}", e))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!("Unduhan yt-dlp gagal: {}", err.trim()));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&target, fs::Permissions::from_mode(0o755));
        }
        let ver_ok = silent_command(&target_str)
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !ver_ok {
            let _ = fs::remove_file(&target);
            return Err("File yt-dlp yang diunduh tidak valid.".to_string());
        }
        Ok(target_str)
    })
    .await
    .map_err(|e| format!("Task instalasi yt-dlp terhenti: {}", e))?
}

#[tauri::command]
pub async fn download_online_video_ffmpeg(
    app: tauri::AppHandle,
    url: String,
    output_path: String,
    custom_yt_dlp_path: Option<String>,
) -> Result<String, String> {
    reset_ffmpeg_cancel_flag();
    let clean_url = validate_online_url(&url)?;
    let direct_stream = is_direct_stream_url(&clean_url);
    let out_clone = output_path.clone();

    tauri::async_runtime::spawn_blocking(move || {
        ensure_parent_dir(&out_clone)?;
        let yt_path = resolve_yt_dlp(Some(&app), custom_yt_dlp_path.as_deref());
        let ffmpeg_bin = resolve_bin("ffmpeg");
        if direct_stream {
            let copy_args = vec![
                "-y".into(),
                "-i".into(),
                clean_url.clone(),
                "-c".into(),
                "copy".into(),
                "-movflags".into(),
                "+faststart".into(),
                out_clone.clone(),
            ];
            if run_ffmpeg(&copy_args).is_ok() && Path::new(&out_clone).is_file() {
                return Ok(out_clone);
            }
            let (vcodec, _) = detect_video_encoder();
            let mut reenc_args = vec![
                "-y".into(),
                "-i".into(),
                clean_url,
                "-c:v".into(),
                vcodec.into(),
            ];
            if vcodec == "h264_nvenc" {
                reenc_args.extend(["-preset".into(), "p4".into(), "-cq".into(), "23".into()]);
            } else if vcodec == "h264_videotoolbox" {
                reenc_args.extend(["-b:v".into(), "3500k".into(), "-allow_sw".into(), "1".into()]);
            } else {
                reenc_args.extend(["-preset".into(), "veryfast".into(), "-crf".into(), "23".into()]);
            }
            reenc_args.extend([
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-c:a".into(),
                "aac".into(),
                "-ar".into(),
                "44100".into(),
                "-ac".into(),
                "2".into(),
                "-movflags".into(),
                "+faststart".into(),
                out_clone.clone(),
            ]);
            run_ffmpeg(&reenc_args)?;
            return Ok(out_clone);
        }

        let yt = yt_path.ok_or_else(|| {
            "yt-dlp belum terpasang. Klik 'Pasang yt-dlp Otomatis' atau pilih Stream Langsung YouTube.".to_string()
        })?;

        let mut args: Vec<String> = vec![
            "--no-playlist".into(),
            "--no-part".into(),
            "-f".into(),
            "bv*[vcodec^=avc1][ext=mp4]+ba[ext=m4a]/bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/b".into(),
            "--merge-output-format".into(),
            "mp4".into(),
            "-o".into(),
            out_clone.clone(),
        ];

        if let Some(ff_parent) = Path::new(&ffmpeg_bin).parent() {
            if !ff_parent.as_os_str().is_empty() {
                args.extend([
                    "--ffmpeg-location".into(),
                    ff_parent.to_string_lossy().to_string(),
                ]);
            }
        }
        args.push(clean_url);

        let out = silent_command(&yt)
            .env("PATH", enriched_tool_path())
            .args(&args)
            .output()
            .map_err(|e| format!("Gagal menjalankan yt-dlp ({}): {}", yt, e))?;

        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let tail: Vec<&str> = stderr.lines().rev().take(6).collect();
            let summary = tail.into_iter().rev().collect::<Vec<_>>().join(" | ");
            return Err(format!("Unduhan yt-dlp gagal: {}", summary));
        }

        if !Path::new(&out_clone).is_file() {
            return Err("Unduhan selesai tetapi file MP4 output tidak ditemukan.".to_string());
        }
        if let Ok(dl_info) = probe_video_info(&out_clone) {
            if dl_info.has_audio
                && !matches!(dl_info.audio_codec.as_deref(), Some("aac" | "mp3"))
            {
                let tmp_aac = format!("{}.aac_tmp.mp4", out_clone);
                let fix_args = vec![
                    "-y".into(),
                    "-i".into(),
                    out_clone.clone(),
                    "-map".into(),
                    "0:v:0".into(),
                    "-map".into(),
                    "0:a:0".into(),
                    "-c:v".into(),
                    "copy".into(),
                    "-c:a".into(),
                    "aac".into(),
                    "-ar".into(),
                    "44100".into(),
                    "-ac".into(),
                    "2".into(),
                    "-b:a".into(),
                    "192k".into(),
                    "-movflags".into(),
                    "+faststart".into(),
                    tmp_aac.clone(),
                ];
                if run_ffmpeg(&fix_args).is_ok() && Path::new(&tmp_aac).is_file() {
                    let _ = fs::remove_file(&out_clone);
                    let _ = fs::rename(&tmp_aac, &out_clone);
                } else {
                    let _ = fs::remove_file(&tmp_aac);
                }
            }
        }
        Ok(out_clone)
    })
    .await
    .map_err(|e| format!("Task unduhan video terhenti: {}", e))?
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureDeviceList {
    pub video_devices: Vec<String>,
    pub audio_devices: Vec<String>,
}

static DSHOW_CAPTURE_PROC: OnceLock<Mutex<Option<Child>>> = OnceLock::new();

pub fn parse_dshow_devices_output(output: &str) -> CaptureDeviceList {
    let mut video_devices = Vec::new();
    let mut audio_devices = Vec::new();
    let mut section: Option<&str> = None;

    for raw_line in output.lines() {
        let line = raw_line.trim();
        if line.contains("DirectShow video devices") {
            section = Some("video");
            continue;
        }
        if line.contains("DirectShow audio devices") {
            section = Some("audio");
            continue;
        }
        if line.contains("Alternative name") {
            continue;
        }
        let Some(first_q) = line.find('"') else {
            continue;
        };
        let rest = &line[first_q + 1..];
        let Some(second_q) = rest.find('"') else {
            continue;
        };
        let dev_name = rest[..second_q].trim().to_string();
        if dev_name.is_empty() {
            continue;
        }
        let after = rest[second_q + 1..].to_ascii_lowercase();
        if after.contains("(video)") || (after.contains("video") && !after.contains("(audio)")) {
            if !video_devices.contains(&dev_name) {
                video_devices.push(dev_name);
            }
        } else if after.contains("(audio)") {
            if !audio_devices.contains(&dev_name) {
                audio_devices.push(dev_name);
            }
        } else if after.contains("(none)") {
            continue;
        } else if section == Some("video") && !video_devices.contains(&dev_name) {
            video_devices.push(dev_name);
        } else if section == Some("audio") && !audio_devices.contains(&dev_name) {
            audio_devices.push(dev_name);
        }
    }

    CaptureDeviceList {
        video_devices,
        audio_devices,
    }
}

pub fn parse_avfoundation_devices_output(output: &str) -> CaptureDeviceList {
    let mut video_devices = Vec::new();
    let mut audio_devices = Vec::new();
    let mut section: Option<&str> = None;

    for raw_line in output.lines() {
        let line = raw_line.trim();
        if line.contains("AVFoundation video devices:") {
            section = Some("video");
            continue;
        }
        if line.contains("AVFoundation audio devices:") {
            section = Some("audio");
            continue;
        }
        let Some(open_idx) = line.rfind('[') else {
            continue;
        };
        let rest = &line[open_idx + 1..];
        let Some(close_idx) = rest.find(']') else {
            continue;
        };
        let idx_str = rest[..close_idx].trim();
        if idx_str.is_empty() || !idx_str.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let dev_name = rest[close_idx + 1..].trim();
        if dev_name.is_empty() {
            continue;
        }
        let entry = format!("{}: {}", idx_str, dev_name);
        if section == Some("video") && !video_devices.contains(&entry) {
            video_devices.push(entry);
        } else if section == Some("audio") && !audio_devices.contains(&entry) {
            audio_devices.push(entry);
        }
    }

    CaptureDeviceList {
        video_devices,
        audio_devices,
    }
}

#[tauri::command]
pub async fn list_capture_devices_ffmpeg() -> Result<CaptureDeviceList, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let ffmpeg = resolve_bin("ffmpeg");
        let args = if cfg!(target_os = "windows") {
            vec!["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"]
        } else if cfg!(target_os = "macos") {
            vec!["-hide_banner", "-list_devices", "true", "-f", "avfoundation", "-i", ""]
        } else {
            return CaptureDeviceList {
                video_devices: vec![],
                audio_devices: vec![],
            };
        };

        let mut cmd = silent_command(&ffmpeg);
        cmd.args(args);
        match run_command_output_with_timeout(cmd, Duration::from_secs(5)) {
            Some(o) => {
                let combined = format!(
                    "{}\n{}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                );
                if cfg!(target_os = "macos") {
                    parse_avfoundation_devices_output(&combined)
                } else {
                    parse_dshow_devices_output(&combined)
                }
            }
            None => CaptureDeviceList {
                video_devices: vec![],
                audio_devices: vec![],
            },
        }
    })
    .await
    .map_err(|e| format!("Task pembacaan perangkat kamera gagal: {}", e))
}

#[tauri::command]
pub fn start_capture_temp_file(output_path: String) -> Result<String, String> {
    ensure_parent_dir(&output_path)?;
    let part_path = format!("{}.part.webm", output_path);
    fs::write(&part_path, &[])
        .map_err(|e| format!("Gagal menyiapkan file rekaman sementara '{}': {}", part_path, e))?;
    Ok(part_path)
}

#[tauri::command]
pub fn append_capture_chunk(temp_path: String, chunk_base64: String) -> Result<u64, String> {
    let clean = chunk_base64.trim();
    if clean.is_empty() {
        return Ok(fs::metadata(&temp_path).map(|m| m.len()).unwrap_or(0));
    }
    let bytes = BASE64_STANDARD
        .decode(clean)
        .map_err(|e| format!("Gagal decode chunk rekaman: {}", e))?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&temp_path)
        .map_err(|e| format!("Gagal membuka file rekaman '{}': {}", temp_path, e))?;
    file.write_all(&bytes)
        .map_err(|e| format!("Gagal menulis chunk rekaman: {}", e))?;
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    Ok(len)
}

#[tauri::command]
pub async fn finalize_capture_mp4_ffmpeg(
    temp_path: String,
    output_path: String,
) -> Result<String, String> {
    reset_ffmpeg_cancel_flag();
    if !Path::new(&temp_path).is_file() {
        return Err(format!("File sementara rekaman tidak ditemukan: {}", temp_path));
    }
    ensure_parent_dir(&output_path)?;
    let t_clone = temp_path.clone();
    let out_clone = output_path.clone();

    tauri::async_runtime::spawn_blocking(move || {
        let (vcodec, _) = detect_video_encoder();
        let mut args = vec![
            "-y".into(),
            "-fflags".into(),
            "+genpts".into(),
            "-i".into(),
            t_clone.clone(),
            "-c:v".into(),
            vcodec.into(),
        ];
        if vcodec == "h264_nvenc" {
            args.extend(["-preset".into(), "p4".into(), "-cq".into(), "22".into()]);
        } else if vcodec == "h264_videotoolbox" {
            args.extend(["-b:v".into(), "4500k".into(), "-allow_sw".into(), "1".into()]);
        } else {
            args.extend(["-preset".into(), "veryfast".into(), "-crf".into(), "22".into()]);
        }
        args.extend([
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-c:a".into(),
            "aac".into(),
            "-ar".into(),
            "44100".into(),
            "-ac".into(),
            "2".into(),
            "-movflags".into(),
            "+faststart".into(),
            out_clone.clone(),
        ]);

        let res = run_ffmpeg(&args);
        if res.is_err() {
            let has_audio = probe_video_info(&t_clone).map(|i| i.has_audio).unwrap_or(false);
            let aac_retry_ok = if has_audio {
                let sw_aac_args = vec![
                    "-y".into(),
                    "-fflags".into(),
                    "+genpts".into(),
                    "-i".into(),
                    t_clone.clone(),
                    "-c:v".into(),
                    "libx264".into(),
                    "-preset".into(),
                    "veryfast".into(),
                    "-crf".into(),
                    "22".into(),
                    "-pix_fmt".into(),
                    "yuv420p".into(),
                    "-c:a".into(),
                    "aac".into(),
                    "-ar".into(),
                    "44100".into(),
                    "-ac".into(),
                    "2".into(),
                    "-movflags".into(),
                    "+faststart".into(),
                    out_clone.clone(),
                ];
                run_ffmpeg(&sw_aac_args).is_ok()
            } else {
                false
            };
            if !aac_retry_ok {
                // Fallback bila stream webcam benar-benar tidak memiliki audio
                let no_audio_args = vec![
                    "-y".into(),
                    "-fflags".into(),
                    "+genpts".into(),
                    "-i".into(),
                    t_clone.clone(),
                    "-an".into(),
                    "-c:v".into(),
                    "libx264".into(),
                    "-preset".into(),
                    "veryfast".into(),
                    "-crf".into(),
                    "22".into(),
                    "-pix_fmt".into(),
                    "yuv420p".into(),
                    "-movflags".into(),
                    "+faststart".into(),
                    out_clone.clone(),
                ];
                run_ffmpeg(&no_audio_args)?;
            }
        }

        let _ = fs::remove_file(&t_clone);
        Ok(out_clone)
    })
    .await
    .map_err(|e| format!("Task finalisasi rekaman MP4 terhenti: {}", e))?
}

#[tauri::command]
pub async fn start_dshow_capture_ffmpeg(
    video_device: String,
    audio_device: Option<String>,
    output_path: String,
    fps: Option<u32>,
    width: Option<u32>,
    height: Option<u32>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if !cfg!(target_os = "windows") && !cfg!(target_os = "macos") {
            return Err("Mode FFmpeg Capture saat ini tersedia di Windows dan macOS.".to_string());
        }
        let clean_v = video_device.trim();
        if clean_v.is_empty() {
            return Err("Nama perangkat video tidak boleh kosong.".to_string());
        }
        ensure_parent_dir(&output_path)?;

        let lock = DSHOW_CAPTURE_PROC.get_or_init(|| Mutex::new(None));
        let mut guard = lock
            .lock()
            .map_err(|_| "Gagal mengunci status proses capture FFmpeg.".to_string())?;
        if guard.is_some() {
            return Err("Rekaman FFmpeg Capture masih berjalan. Hentikan dulu sebelum memulai baru.".to_string());
        }

        let (format_name, input_spec, use_audio) = if cfg!(target_os = "macos") {
            let extract_idx = |raw: &str| -> String {
                let trimmed = raw.trim();
                if let Some((prefix, _)) = trimmed.split_once(':') {
                    let p = prefix.trim();
                    if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) {
                        return p.to_string();
                    }
                }
                trimmed.to_string()
            };
            let v_idx = extract_idx(clean_v);
            match audio_device {
                Some(ref a) if !a.trim().is_empty() => {
                    ("avfoundation", format!("{}:{}", v_idx, extract_idx(a)), true)
                }
                _ => ("avfoundation", format!("{}:none", v_idx), false),
            }
        } else {
            match audio_device {
                Some(ref a) if !a.trim().is_empty() => {
                    ("dshow", format!("video={}:audio={}", clean_v, a.trim()), true)
                }
                _ => ("dshow", format!("video={}", clean_v), false),
            }
        };

        let fr = fps.unwrap_or(30).clamp(15, 60);
        let w = width.unwrap_or(1280).clamp(640, 3840);
        let h = height.unwrap_or(720).clamp(360, 2160);
        let (vcodec, _) = detect_video_encoder();
        let ffmpeg = resolve_bin("ffmpeg");

        let mut args = vec![
            "-y".into(),
            "-nostats".into(),
            "-loglevel".into(),
            "error".into(),
            "-f".into(),
            format_name.into(),
        ];
        if format_name == "dshow" {
            args.extend(["-rtbufsize".into(), "256M".into()]);
        }
        args.extend([
            "-framerate".into(),
            fr.to_string(),
            "-video_size".into(),
            format!("{}x{}", w, h),
            "-i".into(),
            input_spec,
            "-c:v".into(),
            vcodec.into(),
        ]);
        if vcodec == "h264_nvenc" {
            args.extend(["-preset".into(), "p4".into(), "-cq".into(), "22".into()]);
        } else if vcodec == "h264_videotoolbox" {
            args.extend(["-b:v".into(), "4500k".into(), "-allow_sw".into(), "1".into()]);
        } else {
            args.extend(["-preset".into(), "veryfast".into(), "-crf".into(), "22".into()]);
        }
        args.extend(["-pix_fmt".into(), "yuv420p".into()]);
        if use_audio {
            args.extend(["-c:a".into(), "aac".into(), "-ar".into(), "44100".into()]);
        } else {
            args.push("-an".into());
        }
        args.extend([
            "-movflags".into(),
            "+frag_keyframe+empty_moov".into(),
            output_path.clone(),
        ]);

        let child = silent_command(&ffmpeg)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Gagal memulai FFmpeg DirectShow: {}", e))?;

        *guard = Some(child);
        Ok(output_path)
    })
    .await
    .map_err(|e| format!("Task mulai capture FFmpeg terhenti: {}", e))?
}

#[tauri::command]
pub async fn stop_dshow_capture_ffmpeg(output_path: String) -> Result<String, String> {
    let lock = DSHOW_CAPTURE_PROC.get_or_init(|| Mutex::new(None));
    let child_opt = {
        let mut guard = lock
            .lock()
            .map_err(|_| "Gagal mengunci status proses capture DirectShow.".to_string())?;
        guard.take()
    };

    let Some(mut child) = child_opt else {
        return Err("Tidak ada sesi rekaman FFmpeg DirectShow yang sedang aktif.".to_string());
    };

    tauri::async_runtime::spawn_blocking(move || {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(b"q\n");
            let _ = stdin.flush();
        }
        let status = child
            .wait()
            .map_err(|e| format!("Gagal menunggu FFmpeg DirectShow berhenti: {}", e))?;
        if !Path::new(&output_path).is_file() {
            let mut err_buf = String::new();
            if let Some(mut se) = child.stderr.take() {
                let _ = se.read_to_string(&mut err_buf);
            }
            return Err(format!(
                "Rekaman DirectShow tidak menghasilkan file MP4 (exit {:?}): {}",
                status.code(),
                err_buf.trim()
            ));
        }

        // Remux cepat agar moov atom ada di depan (+faststart)
        let fast_tmp = format!("{}.faststart.mp4", output_path);
        let remux_args = vec![
            "-y".into(),
            "-i".into(),
            output_path.clone(),
            "-c".into(),
            "copy".into(),
            "-movflags".into(),
            "+faststart".into(),
            fast_tmp.clone(),
        ];
        if run_ffmpeg(&remux_args).is_ok() && Path::new(&fast_tmp).is_file() {
            let _ = fs::rename(&fast_tmp, &output_path);
        } else {
            let _ = fs::remove_file(&fast_tmp);
        }
        Ok(output_path)
    })
    .await
    .map_err(|e| format!("Task penghentian capture DirectShow terhenti: {}", e))?
}

fn preferred_hwaccel() -> Option<&'static str> {
    if std::env::var("FUTSALTAG_FFMPEG_CPU_DECODE").ok().as_deref() == Some("1") {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        return Some("videotoolbox");
    }
    #[cfg(target_os = "windows")]
    {
        return Some("d3d11va");
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

fn build_extract_rgb_args(
    input_path: &str,
    start_sec: f64,
    dur: f64,
    sample_fps: f64,
    out_w: u32,
    out_h: u32,
    hwaccel: Option<&str>,
) -> Vec<String> {
    let mut args = vec!["-v".to_string(), "error".to_string()];
    if let Some(mode) = hwaccel {
        args.push("-hwaccel".to_string());
        args.push(mode.to_string());
    }
    args.extend([
        "-accurate_seek".to_string(),
        "-ss".to_string(),
        format!("{:.3}", start_sec.max(0.0)),
        "-i".to_string(),
        input_path.to_string(),
        "-t".to_string(),
        format!("{:.3}", dur),
        "-vf".to_string(),
        format!(
            "setpts=PTS-STARTPTS,fps={:.3}:start_time=0:round=near,scale={}:{}",
            sample_fps, out_w, out_h
        ),
        "-f".to_string(),
        "rawvideo".to_string(),
        "-pix_fmt".to_string(),
        "rgb24".to_string(),
        "-".to_string(),
    ]);
    args
}

fn run_extract_rgb_frames_once(
    input_path: &str,
    start_sec: f64,
    dur: f64,
    sample_fps: f64,
    out_w: u32,
    out_h: u32,
    hwaccel: Option<&str>,
) -> Result<Vec<(f64, Vec<u8>)>, String> {
    let frame_bytes = (out_w * out_h * 3) as usize;
    let ffmpeg = resolve_bin("ffmpeg");
    let args = build_extract_rgb_args(input_path, start_sec, dur, sample_fps, out_w, out_h, hwaccel);

    let mut child = silent_command(&ffmpeg)
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Gagal menjalankan FFmpeg frame extractor: {}", e))?;

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Gagal membuka stdout FFmpeg".to_string())?;
    let mut raw = Vec::new();
    stdout
        .read_to_end(&mut raw)
        .map_err(|e| format!("Gagal membaca raw frames: {}", e))?;

    let status = child
        .wait()
        .map_err(|e| format!("Gagal menunggu FFmpeg: {}", e))?;
    if !status.success() && raw.len() < frame_bytes {
        let mut err_buf = String::new();
        if let Some(mut se) = child.stderr.take() {
            let _ = se.read_to_string(&mut err_buf);
        }
        return Err(format!("FFmpeg frame extraction gagal: {}", err_buf.trim()));
    }

    let mut frames = Vec::new();
    for (idx, chunk) in raw.chunks_exact(frame_bytes).enumerate() {
        let t = start_sec + (idx as f64) / sample_fps;
        frames.push((t, chunk.to_vec()));
    }
    Ok(frames)
}

pub fn extract_rgb_frames(
    input_path: &str,
    start_sec: f64,
    end_sec: f64,
    fps: f64,
    out_w: u32,
    out_h: u32,
) -> Result<Vec<(f64, Vec<u8>)>, String> {
    if !Path::new(input_path).exists() {
        return Err(format!("File video tidak ditemukan: {}", input_path));
    }
    let dur = (end_sec - start_sec).max(0.2);
    let sample_fps = fps.clamp(1.0, 30.0);

    if let Some(hw) = preferred_hwaccel() {
        if let Ok(frames) =
            run_extract_rgb_frames_once(input_path, start_sec, dur, sample_fps, out_w, out_h, Some(hw))
        {
            if !frames.is_empty() {
                return Ok(frames);
            }
        }
    }
    run_extract_rgb_frames_once(input_path, start_sec, dur, sample_fps, out_w, out_h, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ffmpeg_probe_and_burn_telestration_pipeline() {
        let ffmpeg = resolve_bin("ffmpeg");
        assert!(
            Path::new(&ffmpeg).exists() || ffmpeg == "ffmpeg",
            "ffmpeg resolver should return valid path"
        );

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let src_mp4 = std::env::temp_dir().join(format!("futsaltag_test_src_{}.mp4", now));
        let out_mp4 = std::env::temp_dir().join(format!("futsaltag_test_out_{}.mp4", now));
        let _cleanup = TempCleanup(vec![src_mp4.clone(), out_mp4.clone()]);

        // Generate 2s synthetic 720p test video + audio
        let gen_args = vec![
            "-y".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "testsrc2=size=1280x720:rate=30:duration=2".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "sine=frequency=440:sample_rate=44100:duration=2".into(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-c:a".into(),
            "aac".into(),
            src_mp4.to_string_lossy().to_string(),
        ];
        run_ffmpeg(&gen_args).expect("synthetic test mp4 generation failed");

        let info = probe_video_info(&src_mp4.to_string_lossy()).expect("ffprobe failed");
        assert_eq!(info.width, 1280);
        assert_eq!(info.height, 720);
        assert!(info.has_audio);

        // 1x1 transparent PNG in base64
        let tiny_png_b64 = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        let res = burn_telestration_clip_ffmpeg_sync(
            src_mp4.to_string_lossy().to_string(),
            out_mp4.to_string_lossy().to_string(),
            0.0,
            2.0,
            1.0,
            1.0,
            Some(tiny_png_b64.to_string()),
            None,
            Some(720),
            None,
            None,
            None,
            None,
            None,
        );
        assert!(res.is_ok(), "burn_telestration_clip_ffmpeg failed: {:?}", res);

        let out_info = probe_video_info(&out_mp4.to_string_lossy()).expect("output ffprobe failed");
        assert_eq!(out_info.width, 1280);
        assert_eq!(out_info.height, 720);
        assert!(out_info.duration >= 2.5, "output duration should include 1s freeze");
    }

    #[test]
    fn test_full_e2e_export_workflows_windows() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let tmp = std::env::temp_dir();

        let src_mp4 = tmp.join(format!("futsaltag_e2e_src_{}.mp4", now));
        let vo_webm = tmp.join(format!("futsaltag_e2e_vo_{}.webm", now));
        let clip_copy_mp4 = tmp.join(format!("futsaltag_e2e_copy_{}.mp4", now));
        let clip_norm_mp4 = tmp.join(format!("futsaltag_e2e_norm_{}.mp4", now));
        let tel_mp4 = tmp.join(format!("futsaltag_e2e_tel_{}.mp4", now));
        let anim_mp4 = tmp.join(format!("futsaltag_e2e_anim_{}.mp4", now));
        let merged_mp4 = tmp.join(format!("futsaltag_e2e_merged_{}.mp4", now));
        let wa_plain_mp4 = tmp.join(format!("futsaltag_e2e_wa_plain_{}.mp4", now));
        let wa_rich_mp4 = tmp.join(format!("futsaltag_e2e_wa_rich_{}.mp4", now));
        let anim_frames_dir = tmp.join(format!("futsaltag_e2e_frames_{}", now));

        let _cleanup = TempCleanup(vec![
            src_mp4.clone(),
            vo_webm.clone(),
            clip_copy_mp4.clone(),
            clip_norm_mp4.clone(),
            tel_mp4.clone(),
            anim_mp4.clone(),
            merged_mp4.clone(),
            wa_plain_mp4.clone(),
            wa_rich_mp4.clone(),
        ]);

        // 1. Generate synthetic 6s 1280x720 MP4 + 2s WebM (libopus) voiceover
        let gen_video_args = vec![
            "-y".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "testsrc2=size=1280x720:rate=30:duration=6".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "sine=frequency=440:sample_rate=44100:duration=6".into(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-c:a".into(),
            "aac".into(),
            src_mp4.to_string_lossy().to_string(),
        ];
        run_ffmpeg(&gen_video_args).expect("failed generating 6s synthetic test mp4");

        let gen_vo_args = vec![
            "-y".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "sine=frequency=880:sample_rate=48000:duration=2".into(),
            "-c:a".into(),
            "libopus".into(),
            "-b:a".into(),
            "64k".into(),
            vo_webm.to_string_lossy().to_string(),
        ];
        run_ffmpeg(&gen_vo_args).expect("failed generating 2s synthetic webm voiceover");

        let vo_bytes = fs::read(&vo_webm).expect("failed reading synthetic webm voiceover");
        let vo_b64 = format!("data:audio/webm;base64,{}", BASE64_STANDARD.encode(&vo_bytes));
        let tiny_png_b64 = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

        // 2. Verify probe_video_info
        let info = probe_video_info(&src_mp4.to_string_lossy()).expect("probe_video_info failed");
        assert_eq!(info.width, 1280);
        assert_eq!(info.height, 720);
        assert!(info.has_audio);
        assert!(info.duration >= 5.5, "expected duration >= 5.5, got {}", info.duration);

        // 3. Verify render_video_clip_ffmpeg (fast_copy = true & fast_copy = false 720p)
        render_video_clip_ffmpeg_sync(
            src_mp4.to_string_lossy().to_string(),
            clip_copy_mp4.to_string_lossy().to_string(),
            0.5,
            2.0,
            Some(true),
            None,
            None,
        )
        .expect("render_video_clip_ffmpeg (fast_copy=true) failed");
        let copy_info = probe_video_info(&clip_copy_mp4.to_string_lossy()).expect("probe copy clip failed");
        assert!(copy_info.duration >= 1.5, "copy clip duration too short: {}", copy_info.duration);

        render_video_clip_ffmpeg_sync(
            src_mp4.to_string_lossy().to_string(),
            clip_norm_mp4.to_string_lossy().to_string(),
            0.5,
            2.0,
            Some(false),
            Some(720),
            None,
        )
        .expect("render_video_clip_ffmpeg (fast_copy=false, 720p) failed");
        let norm_info = probe_video_info(&clip_norm_mp4.to_string_lossy()).expect("probe norm clip failed");
        assert!(norm_info.duration >= 1.5, "norm clip duration too short: {}", norm_info.duration);

        // 4. Verify burn_telestration_clip_ffmpeg with PNG overlay + WebM voiceover + freeze + camera zoom
        burn_telestration_clip_ffmpeg_sync(
            src_mp4.to_string_lossy().to_string(),
            tel_mp4.to_string_lossy().to_string(),
            2.0,
            2.5,
            3.2,
            1.5,
            Some(tiny_png_b64.to_string()),
            Some(vo_b64.clone()),
            Some(720),
            Some([0.5, 0.5, 1.35]),
            None,
            None,
            None,
            None,
        )
        .expect("burn_telestration_clip_ffmpeg with voiceover+zoom failed");
        let tel_info = probe_video_info(&tel_mp4.to_string_lossy()).expect("probe tel clip failed");
        assert!(tel_info.has_audio, "telestrated clip must have audio");
        assert!(tel_info.duration >= 3.0, "telestrated clip duration too short: {}", tel_info.duration);

        // 5. Verify animated keyframe sequence burn-in + cleanup_temp_dir
        let anim_dir_str = anim_frames_dir.to_string_lossy().to_string();
        for idx in 0..6u32 {
            save_overlay_frame_png_sync(anim_dir_str.clone(), idx, tiny_png_b64.to_string())
                .expect("save_overlay_frame_png failed");
        }
        burn_animated_telestration_clip_ffmpeg_sync(
            src_mp4.to_string_lossy().to_string(),
            anim_mp4.to_string_lossy().to_string(),
            1.0,
            2.0,
            anim_dir_str.clone(),
            6.0,
            Some(2.0),
            Some(1.0),
            Some(tiny_png_b64.to_string()),
            Some([0.45, 0.55, 1.25]),
            Some(vo_b64.clone()),
            Some(720),
            None,
            None,
            None,
            None,
        )
        .expect("burn_animated_telestration_clip_ffmpeg failed");
        cleanup_temp_dir(anim_dir_str).expect("cleanup_temp_dir failed");
        assert!(!anim_frames_dir.exists(), "temp overlay frames dir should be removed");
        let anim_info = probe_video_info(&anim_mp4.to_string_lossy()).expect("probe anim clip failed");
        assert!(anim_info.duration >= 2.5, "animated clip duration too short: {}", anim_info.duration);

        // 6. Verify concat_playlist_ffmpeg merging Clip 1 + Telestrated Clip 2
        concat_playlist_ffmpeg_sync(
            vec![
                clip_norm_mp4.to_string_lossy().to_string(),
                tel_mp4.to_string_lossy().to_string(),
            ],
            merged_mp4.to_string_lossy().to_string(),
            Some(false),
        )
        .expect("concat_playlist_ffmpeg failed");
        let merged_info = probe_video_info(&merged_mp4.to_string_lossy()).expect("probe merged clip failed");
        assert!(merged_info.duration >= 4.5, "merged duration too short: {}", merged_info.duration);

        // 7. Verify export_whatsapp_clip_ffmpeg (plain 720p and overlay+voiceover 720p)
        export_whatsapp_clip_ffmpeg_sync(
            src_mp4.to_string_lossy().to_string(),
            wa_plain_mp4.to_string_lossy().to_string(),
            1.0,
            2.5,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .expect("export_whatsapp_clip_ffmpeg (plain) failed");
        let wa_plain_info = probe_video_info(&wa_plain_mp4.to_string_lossy()).expect("probe wa plain failed");
        let wa_plain_size = fs::metadata(&wa_plain_mp4).expect("stat wa plain failed").len();
        assert_eq!(wa_plain_info.height, 720);
        assert!(wa_plain_info.has_audio);
        assert!(wa_plain_size < 5_000_000, "wa plain file too large: {}", wa_plain_size);

        export_whatsapp_clip_ffmpeg_sync(
            src_mp4.to_string_lossy().to_string(),
            wa_rich_mp4.to_string_lossy().to_string(),
            1.0,
            2.5,
            Some(2.2),
            Some(1.0),
            Some(tiny_png_b64.to_string()),
            Some(vo_b64),
            None,
            None,
            None,
            None,
        )
        .expect("export_whatsapp_clip_ffmpeg (rich) failed");
        let wa_rich_info = probe_video_info(&wa_rich_mp4.to_string_lossy()).expect("probe wa rich failed");
        let wa_rich_size = fs::metadata(&wa_rich_mp4).expect("stat wa rich failed").len();
        assert_eq!(wa_rich_info.height, 720);
        assert!(wa_rich_info.has_audio);
        assert!(wa_rich_size < 5_000_000, "wa rich file too large: {}", wa_rich_size);
    }

    #[test]
    fn test_normalize_freeze_stops() {
        let stops = vec![
            FreezeStopSpec { time: 25.0, duration: 2.5, overlay_base64: None },
            FreezeStopSpec { time: 8.0, duration: 3.0, overlay_base64: None },
            FreezeStopSpec { time: 12.02, duration: 1.5, overlay_base64: None },
            FreezeStopSpec { time: 12.04, duration: 2.0, overlay_base64: None }, // dup within 0.05s
            FreezeStopSpec { time: 14.0, duration: 0.1, overlay_base64: None },  // below 0.2s
        ];
        let out = normalize_freeze_stops(Some(stops), 15.0, 3.0, None, 10.0, 20.0);
        assert_eq!(out.len(), 3);
        assert!((out[0].time - 10.0).abs() < 1e-6);
        assert!((out[1].time - 12.02).abs() < 1e-6);
        assert!((out[2].time - 20.0).abs() < 1e-6);

        let fallback = normalize_freeze_stops(None, 15.0, 3.0, Some("ov".into()), 10.0, 20.0);
        assert_eq!(fallback.len(), 1);
        assert!((fallback[0].time - 15.0).abs() < 1e-6);

        let none = normalize_freeze_stops(None, 15.0, 0.0, None, 10.0, 20.0);
        assert!(none.is_empty());
    }

    #[test]
    fn test_multi_freeze_stops_with_clean_replay_e2e() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let tmp = std::env::temp_dir();
        let src_mp4 = tmp.join(format!("futsaltag_mfs_src_{}.mp4", now));
        let out_tel_mp4 = tmp.join(format!("futsaltag_mfs_tel_{}.mp4", now));
        let out_wa_mp4 = tmp.join(format!("futsaltag_mfs_wa_{}.mp4", now));
        let _cleanup = TempCleanup(vec![
            src_mp4.clone(),
            out_tel_mp4.clone(),
            out_wa_mp4.clone(),
        ]);

        let gen_args = vec![
            "-y".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "testsrc2=size=1280x720:rate=30:duration=3".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "sine=frequency=440:sample_rate=44100:duration=3".into(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-c:a".into(),
            "aac".into(),
            src_mp4.to_string_lossy().to_string(),
        ];
        run_ffmpeg(&gen_args).expect("failed generating 3s synthetic test mp4");

        let tiny_png_b64 = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        let stops = vec![
            FreezeStopSpec {
                time: 0.8,
                duration: 1.0,
                overlay_base64: Some(tiny_png_b64.to_string()),
            },
            FreezeStopSpec {
                time: 2.0,
                duration: 1.5,
                overlay_base64: Some(tiny_png_b64.to_string()),
            },
        ];
        let clip_dur = 3.0;
        let total_freeze = 1.0 + 1.5;

        burn_telestration_clip_ffmpeg_sync(
            src_mp4.to_string_lossy().to_string(),
            out_tel_mp4.to_string_lossy().to_string(),
            0.0,
            clip_dur,
            0.8,
            1.0,
            Some(tiny_png_b64.to_string()),
            None,
            Some(720),
            None,
            Some(stops.clone()),
            Some(true),
            None,
            None,
        )
        .expect("burn_telestration_clip_ffmpeg multi-stop + clean replay failed");

        let tel_info =
            probe_video_info(&out_tel_mp4.to_string_lossy()).expect("probe mfs tel failed");
        assert_eq!(tel_info.width, 1280);
        assert_eq!(tel_info.height, 720);
        assert!(tel_info.has_audio);
        assert!(
            tel_info.duration >= clip_dur * 2.0 + total_freeze - 0.15,
            "expected multi-freeze + clean replay duration >= {:.2}s, got {:.3}s",
            clip_dur * 2.0 + total_freeze - 0.15,
            tel_info.duration
        );

        export_whatsapp_clip_ffmpeg_sync(
            src_mp4.to_string_lossy().to_string(),
            out_wa_mp4.to_string_lossy().to_string(),
            0.0,
            clip_dur,
            Some(0.8),
            Some(1.0),
            Some(tiny_png_b64.to_string()),
            None,
            Some(stops),
            Some(true),
            None,
            None,
        )
        .expect("export_whatsapp_clip_ffmpeg multi-stop + clean replay failed");

        let wa_info = probe_video_info(&out_wa_mp4.to_string_lossy()).expect("probe mfs wa failed");
        assert_eq!(wa_info.height, 720);
        assert!(wa_info.has_audio);
        assert!(
            wa_info.duration >= clip_dur * 2.0 + total_freeze - 0.15,
            "expected WhatsApp multi-freeze + clean replay duration >= {:.2}s, got {:.3}s",
            clip_dur * 2.0 + total_freeze - 0.15,
            wa_info.duration
        );
    }

    #[test]
    fn test_build_format_filter_graph_landscape_and_vertical() {
        assert_eq!(target_dimensions(Some(2160)), (3840, 2160));
        assert_eq!(target_dimensions(Some(1080)), (1920, 1080));
        assert_eq!(target_dimensions(Some(720)), (1280, 720));

        let (vf_land, fc_land) = build_format_filter_graph(1920, 1080, false);
        assert!(fc_land.is_none());
        let vf = vf_land.unwrap();
        assert!(vf.contains("scale=1920:1080"));
        assert!(vf.contains("pad=1920:1080"));

        let (vf_vert, fc_vert) = build_format_filter_graph(720, 1280, true);
        assert!(vf_vert.is_none());
        let fc = fc_vert.unwrap();
        assert!(fc.contains("boxblur=20:5"));
        assert!(fc.contains("crop=720:1280"));
        assert!(fc.contains("[vout]"));
    }

    #[test]
    fn test_merge_source_videos_ffmpeg() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let p1 = std::env::temp_dir().join(format!("futsaltag_msrc1_{}.mp4", now));
        let p2 = std::env::temp_dir().join(format!("futsaltag_msrc2_{}.mp4", now));
        let merged = std::env::temp_dir().join(format!("futsaltag_msrc_out_{}.mp4", now));
        let _cleanup = TempCleanup(vec![p1.clone(), p2.clone(), merged.clone()]);

        for p in [&p1, &p2] {
            let args = vec![
                "-y".into(),
                "-f".into(),
                "lavfi".into(),
                "-i".into(),
                "color=c=blue:s=320x240:d=1.0:r=25".into(),
                "-f".into(),
                "lavfi".into(),
                "-i".into(),
                "anullsrc=r=44100:cl=stereo".into(),
                "-t".into(),
                "1.0".into(),
                "-c:v".into(),
                "libx264".into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-c:a".into(),
                "aac".into(),
                p.to_string_lossy().to_string(),
            ];
            run_ffmpeg(&args).expect("generate sample video part failed");
        }

        merge_source_videos_ffmpeg_sync(
            vec![
                p1.to_string_lossy().to_string(),
                p2.to_string_lossy().to_string(),
            ],
            merged.to_string_lossy().to_string(),
        )
        .expect("merge_source_videos_ffmpeg failed");

        let info = probe_video_info(&merged.to_string_lossy()).expect("probe merged source failed");
        assert!(info.duration >= 1.85, "expected merged >= 1.85s, got {:.3}s", info.duration);
    }

    #[test]
    fn test_online_url_classification_and_validation() {
        assert!(is_direct_stream_url("https://cdn.example.com/match_1.mp4?token=abc"));
        assert!(is_direct_stream_url("https://live.example.com/stream/playlist.m3u8"));
        assert!(is_direct_stream_url("rtsp://192.168.1.10:554/stream1"));
        assert!(!is_direct_stream_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ"));
        assert!(!is_direct_stream_url("https://youtu.be/dQw4w9WgXcQ"));

        assert!(validate_online_url("").is_err());
        assert!(validate_online_url("ftp://example.com/a.mp4").is_err());
        assert_eq!(
            validate_online_url("  https://youtu.be/abc123  ").unwrap(),
            "https://youtu.be/abc123"
        );
    }

    #[test]
    fn test_dshow_device_parsing_and_capture_chunk_finalize() {
        let sample_dshow = r#"
[dshow @ 000001] "HD Pro Webcam C920" (video)
[dshow @ 000001]   Alternative name "@device_pnp_usb#vid_046d"
[dshow @ 000001] "Cam Link 4K" (video)
[dshow @ 000001] "Microphone (USB Audio)" (audio)
DirectShow video devices
[dshow @ 000002]  "OBS Virtual Camera"
DirectShow audio devices
[dshow @ 000002]  "Stereo Mix"
"#;
        let parsed = parse_dshow_devices_output(sample_dshow);
        assert_eq!(
            parsed.video_devices,
            vec!["HD Pro Webcam C920", "Cam Link 4K", "OBS Virtual Camera"]
        );
        assert_eq!(
            parsed.audio_devices,
            vec!["Microphone (USB Audio)", "Stereo Mix"]
        );

        let sample_avf = r#"
[AVFoundation indev @ 0x123] AVFoundation video devices:
[AVFoundation indev @ 0x123] [0] FaceTime HD Camera
[AVFoundation indev @ 0x123] [1] Capture screen 0
[AVFoundation indev @ 0x123] AVFoundation audio devices:
[AVFoundation indev @ 0x123] [0] MacBook Air Microphone
"#;
        let avf = parse_avfoundation_devices_output(sample_avf);
        assert_eq!(
            avf.video_devices,
            vec!["0: FaceTime HD Camera", "1: Capture screen 0"]
        );
        assert_eq!(avf.audio_devices, vec!["0: MacBook Air Microphone"]);

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let src_webm = std::env::temp_dir().join(format!("futsaltag_cap_src_{}.webm", now));
        let out_mp4 = std::env::temp_dir().join(format!("futsaltag_cap_out_{}.mp4", now));
        let part_path = start_capture_temp_file(out_mp4.to_string_lossy().to_string())
            .expect("start_capture_temp_file failed");
        let _cleanup = TempCleanup(vec![
            src_webm.clone(),
            out_mp4.clone(),
            PathBuf::from(&part_path),
        ]);

        let gen_args = vec![
            "-y".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "color=c=green:s=320x240:d=1.0:r=25".into(),
            "-c:v".into(),
            "libvpx".into(),
            src_webm.to_string_lossy().to_string(),
        ];
        run_ffmpeg(&gen_args).expect("generate sample webm failed");
        let raw_bytes = fs::read(&src_webm).expect("read webm bytes failed");
        let mid = raw_bytes.len() / 2;
        append_capture_chunk(part_path.clone(), BASE64_STANDARD.encode(&raw_bytes[..mid]))
            .expect("append chunk 1 failed");
        let written =
            append_capture_chunk(part_path.clone(), BASE64_STANDARD.encode(&raw_bytes[mid..]))
                .expect("append chunk 2 failed");
        assert_eq!(written as usize, raw_bytes.len());

        tauri::async_runtime::block_on(finalize_capture_mp4_ffmpeg(
            part_path.clone(),
            out_mp4.to_string_lossy().to_string(),
        ))
        .expect("finalize_capture_mp4_ffmpeg failed");

        let info = probe_video_info(&out_mp4.to_string_lossy()).expect("probe finalized mp4 failed");
        assert!(info.duration >= 0.85, "expected finalized >= 0.85s, got {:.3}s", info.duration);
        assert!(!Path::new(&part_path).exists(), "part file should be cleaned up");
    }

    #[test]
    fn test_speed_segment_partition_and_atempo_chain() {
        assert_eq!(build_atempo_chain(0.5), "atempo=0.5000");
        assert_eq!(build_atempo_chain(0.25), "atempo=0.5000,atempo=0.5000");
        assert_eq!(build_atempo_chain(2.0), "atempo=2.0000");
        assert_eq!(build_atempo_chain(4.0), "atempo=2.0000,atempo=2.0000");

        let segs = normalize_speed_segments(
            Some(vec![
                SpeedSegmentSpec { start_sec: 12.0, end_sec: 14.0, rate: 0.5 },
                SpeedSegmentSpec { start_sec: 13.0, end_sec: 15.0, rate: 0.25 },
                SpeedSegmentSpec { start_sec: 16.0, end_sec: 17.0, rate: 1.0 },
            ]),
            10.0,
            20.0,
        );
        assert_eq!(segs.len(), 2);
        assert!((segs[0].start_sec - 12.0).abs() < 1e-6);
        assert!((segs[0].end_sec - 14.0).abs() < 1e-6);
        assert!((segs[1].start_sec - 14.0).abs() < 1e-6);
        assert!((segs[1].end_sec - 15.0).abs() < 1e-6);

        let slices = partition_moving_slices(10.0, 18.0, &segs);
        assert_eq!(slices.len(), 4);
        assert!((slices[0].2 - 1.0).abs() < 1e-6);
        assert!((slices[1].2 - 0.5).abs() < 1e-6);
        assert!((slices[2].2 - 0.25).abs() < 1e-6);
        assert!((slices[3].2 - 1.0).abs() < 1e-6);
    }

    #[test]
    fn test_slow_mo_and_watermark_e2e_ffmpeg() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let tmp = std::env::temp_dir();
        let src_mp4 = tmp.join(format!("futsaltag_slm_src_{}.mp4", now));
        let out_slm_mp4 = tmp.join(format!("futsaltag_slm_out_{}.mp4", now));
        let out_wm_mp4 = tmp.join(format!("futsaltag_wm_plain_{}.mp4", now));
        let _cleanup = TempCleanup(vec![
            src_mp4.clone(),
            out_slm_mp4.clone(),
            out_wm_mp4.clone(),
        ]);

        let gen_args = vec![
            "-y".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "testsrc2=size=640x360:rate=30:duration=3".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "sine=frequency=440:sample_rate=44100:duration=3".into(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-c:a".into(),
            "aac".into(),
            src_mp4.to_string_lossy().to_string(),
        ];
        run_ffmpeg(&gen_args).expect("generate 3s slow-mo source mp4 failed");

        let tiny_png_b64 = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        let wm = WatermarkSpec {
            image_base64: tiny_png_b64.to_string(),
            position: "bottom-right".to_string(),
            opacity: 0.8,
            scale_ratio: 0.1,
        };

        // 3s source with [1.0..2.5] at 0.5x -> 1.0 + 3.0 + 0.5 = 4.5s output
        burn_telestration_clip_ffmpeg_sync(
            src_mp4.to_string_lossy().to_string(),
            out_slm_mp4.to_string_lossy().to_string(),
            0.0,
            3.0,
            1.5,
            0.0,
            None,
            None,
            Some(720),
            None,
            None,
            Some(false),
            Some(vec![SpeedSegmentSpec {
                start_sec: 1.0,
                end_sec: 2.5,
                rate: 0.5,
            }]),
            Some(wm.clone()),
        )
        .expect("burn_telestration_clip_ffmpeg slow-mo + watermark failed");

        let slm_info = probe_video_info(&out_slm_mp4.to_string_lossy()).expect("probe slm out failed");
        assert!(slm_info.has_audio);
        assert!(
            slm_info.duration >= 4.1,
            "expected 0.5x slow-mo clip duration >= 4.1s, got {:.3}s",
            slm_info.duration
        );

        render_video_clip_ffmpeg_sync(
            src_mp4.to_string_lossy().to_string(),
            out_wm_mp4.to_string_lossy().to_string(),
            0.0,
            2.0,
            Some(true),
            None,
            Some(wm),
        )
        .expect("render_video_clip_ffmpeg with watermark failed");

        let wm_info = probe_video_info(&out_wm_mp4.to_string_lossy()).expect("probe wm out failed");
        assert!(wm_info.duration >= 1.7, "expected watermarked clip >= 1.7s, got {:.3}s", wm_info.duration);
    }

    #[test]
    fn test_render_still_slide_and_concat_ffmpeg() {
        let dir = std::env::temp_dir().join(format!(
            "futsaltag_still_slide_test_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let src_mp4 = dir.join("clip.mp4");
        let slide_mp4 = dir.join("slide.mp4");
        let merged_mp4 = dir.join("merged.mp4");
        let _cleanup = TempCleanup(vec![src_mp4.clone(), slide_mp4.clone(), merged_mp4.clone()]);

        let (vcodec, vflags) = detect_video_encoder();
        let mut gen_args = vec![
            "-y".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "color=c=navy:s=1280x720:r=30:d=1.5".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "anullsrc=channel_layout=stereo:sample_rate=44100".into(),
            "-t".into(),
            "1.5".into(),
            "-c:v".into(),
            vcodec.into(),
        ];
        for f in vflags {
            gen_args.push(f.into());
        }
        gen_args.extend(["-pix_fmt".into(), "yuv420p".into(), "-c:a".into(), "aac".into(), "-shortest".into(), src_mp4.to_string_lossy().to_string()]);
        run_ffmpeg(&gen_args).expect("generate sample clip failed");

        let tiny_png_b64 = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        render_still_slide_ffmpeg_sync(
            tiny_png_b64.to_string(),
            slide_mp4.to_string_lossy().to_string(),
            2.0,
            Some(720),
            Some(false),
        )
        .expect("render_still_slide_ffmpeg failed");

        let slide_info = probe_video_info(&slide_mp4.to_string_lossy()).expect("probe slide mp4 failed");
        assert!(slide_info.has_audio);
        assert!(slide_info.duration >= 1.8 && slide_info.duration <= 2.3);

        concat_playlist_ffmpeg_sync(
            vec![
                slide_mp4.to_string_lossy().to_string(),
                src_mp4.to_string_lossy().to_string(),
            ],
            merged_mp4.to_string_lossy().to_string(),
            Some(false),
        )
        .expect("concat slide + clip failed");

        let merged_info = probe_video_info(&merged_mp4.to_string_lossy()).expect("probe merged mp4 failed");
        assert!(merged_info.duration >= 3.1, "expected merged >= 3.1s, got {:.3}s", merged_info.duration);

        // Also test image sequence -> MP4 (Coach Board animation export)
        let anim_mp4 = dir.join("coachboard_anim.mp4");
        let frames = vec![tiny_png_b64.to_string(); 12];
        render_frames_mp4_ffmpeg_sync(
            frames,
            24,
            anim_mp4.to_string_lossy().to_string(),
        )
        .expect("render_frames_mp4_ffmpeg_sync failed");
        let anim_info = probe_video_info(&anim_mp4.to_string_lossy()).expect("probe anim mp4 failed");
        assert!(anim_info.duration >= 0.4, "expected anim >= 0.4s, got {:.3}s", anim_info.duration);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_fit_dimensions_in_box_preserves_aspect_and_centering() {
        assert_eq!(fit_dimensions_in_box(1920, 1080, 1280, 720), (1280, 720, 0, 0));
        assert_eq!(fit_dimensions_in_box(1440, 1080, 1280, 720), (960, 720, 160, 0));
        assert_eq!(fit_dimensions_in_box(1920, 800, 1280, 720), (1280, 532, 0, 94));
    }

    #[test]
    fn test_export_cancel_flag_aborts_run_ffmpeg() {
        let local_cancel = AtomicBool::new(true);
        let res = run_ffmpeg_with_cancel(&["-version".into()], &local_cancel);
        assert!(res.is_err());
        assert!(res.unwrap_err().contains("dibatalkan"));
    }

    #[test]
    fn test_resolve_bin_returns_runnable_ffmpeg_and_rejects_missing() {
        assert!(!is_runnable_bin(
            Path::new("/nonexistent/futsaltag_missing_bin_12345"),
            "-version"
        ));
        let ffmpeg = resolve_bin("ffmpeg");
        assert!(
            is_runnable_bin(Path::new(&ffmpeg), "-version"),
            "resolved ffmpeg '{}' must be runnable",
            ffmpeg
        );
    }

    #[test]
    fn test_ensure_playable_audio_converts_opus_and_skips_aac() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let dir = std::env::temp_dir().join(format!("futsaltag_audio_compat_{}", now));
        let cache_dir = dir.join("cache");
        fs::create_dir_all(&dir).unwrap();

        let opus_mp4 = dir.join("opus_in_mp4.mp4");
        let aac_mp4 = dir.join("aac_in_mp4.mp4");

        let gen_opus = vec![
            "-y".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "testsrc2=size=640x360:rate=30:duration=2".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "sine=frequency=440:sample_rate=48000:duration=2".into(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-c:a".into(),
            "libopus".into(),
            "-b:a".into(),
            "64k".into(),
            opus_mp4.to_string_lossy().to_string(),
        ];
        run_ffmpeg(&gen_opus).expect("synthetic opus mp4 failed");

        let gen_aac = vec![
            "-y".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "testsrc2=size=640x360:rate=30:duration=2".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "sine=frequency=440:sample_rate=44100:duration=2".into(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-c:a".into(),
            "aac".into(),
            aac_mp4.to_string_lossy().to_string(),
        ];
        run_ffmpeg(&gen_aac).expect("synthetic aac mp4 failed");

        let opus_info = probe_video_info(&opus_mp4.to_string_lossy()).unwrap();
        assert_eq!(opus_info.audio_codec.as_deref(), Some("opus"));

        let aac_info = probe_video_info(&aac_mp4.to_string_lossy()).unwrap();
        assert_eq!(aac_info.audio_codec.as_deref(), Some("aac"));

        let res_opus = ensure_playable_audio_video_sync(&cache_dir, &opus_mp4.to_string_lossy())
            .expect("ensure_playable_audio_video_sync opus failed");
        assert!(res_opus.converted);
        let compat_info = probe_video_info(&res_opus.playable_path).unwrap();
        assert!(compat_info.has_audio);
        assert_eq!(compat_info.audio_codec.as_deref(), Some("aac"));

        let res_aac = ensure_playable_audio_video_sync(&cache_dir, &aac_mp4.to_string_lossy())
            .expect("ensure_playable_audio_video_sync aac failed");
        assert!(!res_aac.converted);
        assert_eq!(res_aac.playable_path, aac_mp4.to_string_lossy());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_merge_heterogeneous_audio_normalizes_cleanly() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let dir = std::env::temp_dir().join(format!("futsaltag_merge_het_{}", now));
        fs::create_dir_all(&dir).unwrap();
        let p1 = dir.join("p1_48k_stereo.mp4");
        let p2 = dir.join("p2_44k_mono.mp4");
        let out = dir.join("merged.mp4");

        run_ffmpeg(&[
            "-y".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "testsrc2=size=640x360:rate=30:duration=2".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "sine=frequency=440:sample_rate=48000:duration=2".into(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-c:a".into(),
            "aac".into(),
            "-ar".into(),
            "48000".into(),
            "-ac".into(),
            "2".into(),
            p1.to_string_lossy().to_string(),
        ])
        .expect("p1 gen failed");

        run_ffmpeg(&[
            "-y".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "testsrc2=size=640x360:rate=30:duration=2".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "sine=frequency=880:sample_rate=44100:duration=2".into(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-c:a".into(),
            "aac".into(),
            "-ar".into(),
            "44100".into(),
            "-ac".into(),
            "1".into(),
            p2.to_string_lossy().to_string(),
        ])
        .expect("p2 gen failed");

        merge_source_videos_ffmpeg_sync(
            vec![
                p1.to_string_lossy().to_string(),
                p2.to_string_lossy().to_string(),
            ],
            out.to_string_lossy().to_string(),
        )
        .expect("merge heterogeneous failed");

        let info = probe_video_info(&out.to_string_lossy()).unwrap();
        assert!(info.has_audio);
        assert_eq!(info.audio_codec.as_deref(), Some("aac"));
        assert_eq!(info.audio_sample_rate, 44100);
        assert_eq!(info.audio_channels, 2);
        assert!(info.duration >= 3.5, "merged duration too short: {}", info.duration);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_animated_overlay_pipe_streaming_and_validation() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let src_mp4 = std::env::temp_dir().join(format!("futsaltag_pipe_src_{}.mp4", now));
        let out_mp4 = std::env::temp_dir().join(format!("futsaltag_pipe_out_{}.mp4", now));
        let _cleanup = TempCleanup(vec![src_mp4.clone(), out_mp4.clone()]);

        run_ffmpeg(&[
            "-y".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "testsrc2=size=1280x720:rate=30:duration=1".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "sine=frequency=440:sample_rate=44100:duration=1".into(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-c:a".into(),
            "aac".into(),
            src_mp4.to_string_lossy().to_string(),
        ])
        .expect("pipe test src generation failed");

        let sid = start_animated_overlay_pipe_sync(
            src_mp4.to_string_lossy().to_string(),
            0.0,
            1.0,
            640,
            360,
            10.0,
            Some(720),
        )
        .expect("start_animated_overlay_pipe_sync failed");

        assert!(
            write_animated_overlay_frame_sync(&sid, &[0u8; 128]).is_err(),
            "mismatched RGBA byte size must fail"
        );

        let mut frame = vec![0u8; 640 * 360 * 4];
        for px in frame.chunks_exact_mut(4).take(640 * 20) {
            px[0] = 0;
            px[1] = 240;
            px[2] = 255;
            px[3] = 200;
        }
        for _ in 0..10 {
            write_animated_overlay_frame_sync(&sid, &frame)
                .expect("write_animated_overlay_frame_sync failed");
        }

        let final_path = finish_animated_overlay_pipe_sync(
            sid,
            out_mp4.to_string_lossy().to_string(),
            None,
            Some(0.0),
            None,
            None,
            None,
            None,
            Some(false),
            None,
            None,
        )
        .expect("finish_animated_overlay_pipe_sync failed");

        let info = probe_video_info(&final_path).expect("probe pipe output failed");
        assert_eq!(info.width, 1280);
        assert_eq!(info.height, 720);
        assert!(info.has_audio);
        assert!(info.duration >= 0.8, "pipe output too short: {}", info.duration);
    }

    #[test]
    fn test_extract_rgb_frames_with_hwaccel_and_fallback() {
        let hw_args = build_extract_rgb_args("sample.mp4", 1.0, 2.0, 10.0, 320, 180, Some("videotoolbox"));
        let hw_idx = hw_args.iter().position(|a| a == "-hwaccel").expect("missing -hwaccel");
        let in_idx = hw_args.iter().position(|a| a == "-i").expect("missing -i");
        assert!(hw_idx < in_idx);
        assert_eq!(hw_args[hw_idx + 1], "videotoolbox");

        let cpu_args = build_extract_rgb_args("sample.mp4", 1.0, 2.0, 10.0, 320, 180, None);
        assert!(!cpu_args.iter().any(|a| a == "-hwaccel"));

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let src_mp4 = std::env::temp_dir().join(format!("futsaltag_hwdecode_{}.mp4", now));
        let _cleanup = TempCleanup(vec![src_mp4.clone()]);

        run_ffmpeg(&[
            "-y".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "testsrc2=size=640x360:rate=30:duration=1".into(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            src_mp4.to_string_lossy().to_string(),
        ])
        .expect("hwdecode test src generation failed");

        let frames = extract_rgb_frames(&src_mp4.to_string_lossy(), 0.0, 1.0, 5.0, 320, 180)
            .expect("extract_rgb_frames failed");
        assert!(frames.len() >= 4, "expected >=4 frames, got {}", frames.len());
        for (_, buf) in &frames {
            assert_eq!(buf.len(), 320 * 180 * 3);
        }
    }

    #[test]
    fn test_export_formatted_clip_with_vertical_frame_zoom_and_contain() {
        assert_eq!(build_vertical_crop_x_expr(Some(0.0), None), "(iw-ow)*0.0000");
        assert_eq!(build_vertical_crop_x_expr(Some(0.5), None), "(iw-ow)*0.5000");
        assert_eq!(build_vertical_crop_x_expr(Some(1.0), None), "(iw-ow)*1.0000");
        assert_eq!(
            build_vertical_crop_x_expr(None, Some(&[[0.0, 0.25]])),
            "clip(iw*0.2500-ow/2\\,0\\,iw-ow)"
        );
        let dyn_expr = build_vertical_crop_x_expr(None, Some(&[[0.0, 0.2], [0.5, 0.5], [1.0, 0.8]]));
        assert!(dyn_expr.contains("if(lt(t\\,0.500)"));
        assert!(dyn_expr.contains("if(lt(t\\,1.000)"));

        let zoom_fc = build_vertical_frame_filter_graph(720, 1280, 1, 266, 706, "zoom", Some(0.0), None);
        assert!(zoom_fc.contains("[1:v]scale=720:1280,format=rgba[card]"));
        assert!(zoom_fc.contains("force_original_aspect_ratio=increase,crop=720:706:(iw-ow)*0.0000:0"));
        assert!(zoom_fc.contains("[card][vid]overlay=0:266:shortest=1"));

        let contain_fc = build_vertical_frame_filter_graph(720, 1280, 2, 267, 707, "contain", None, None);
        assert!(contain_fc.contains("[2:v]scale=720:1280,format=rgba[card]"));
        assert!(contain_fc.contains("boxblur=20:5[vbgb]"));
        assert!(contain_fc.contains("force_original_aspect_ratio=decrease[vfgs]"));
        assert!(contain_fc.contains("[card][vid]overlay=0:266:shortest=1"));

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let src_mp4 = std::env::temp_dir().join(format!("futsaltag_vf_src_{}.mp4", now));
        let silent_mp4 = std::env::temp_dir().join(format!("futsaltag_vf_silent_{}.mp4", now));
        let frame_png = std::env::temp_dir().join(format!("futsaltag_vf_card_{}.png", now));
        let out_zoom = std::env::temp_dir().join(format!("futsaltag_vf_zoom_{}.mp4", now));
        let out_left = std::env::temp_dir().join(format!("futsaltag_vf_left_{}.mp4", now));
        let out_contain = std::env::temp_dir().join(format!("futsaltag_vf_contain_{}.mp4", now));
        let out_silent = std::env::temp_dir().join(format!("futsaltag_vf_silent_out_{}.mp4", now));
        let _cleanup = TempCleanup(vec![
            src_mp4.clone(),
            silent_mp4.clone(),
            frame_png.clone(),
            out_zoom.clone(),
            out_left.clone(),
            out_contain.clone(),
            out_silent.clone(),
        ]);

        run_ffmpeg(&[
            "-y".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "testsrc2=size=1280x720:rate=30:duration=1".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "sine=frequency=440:sample_rate=44100:duration=1".into(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-c:a".into(),
            "aac".into(),
            src_mp4.to_string_lossy().to_string(),
        ])
        .expect("vf src generation failed");

        run_ffmpeg(&[
            "-y".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "testsrc2=size=1280x720:rate=30:duration=1".into(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            silent_mp4.to_string_lossy().to_string(),
        ])
        .expect("vf silent src generation failed");

        run_ffmpeg(&[
            "-y".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "color=c=white:s=720x1280:d=1".into(),
            "-frames:v".into(),
            "1".into(),
            frame_png.to_string_lossy().to_string(),
        ])
        .expect("vf card png generation failed");

        let png_bytes = fs::read(&frame_png).expect("read card png failed");
        let b64 = format!("data:image/png;base64,{}", BASE64_STANDARD.encode(png_bytes));

        let cases = [
            ("zoom-dyn", &src_mp4, &out_zoom, Some(1.0), "zoom", None, Some(vec![[0.0, 0.2], [0.5, 0.5], [1.0, 0.8]])),
            ("zoom-left", &src_mp4, &out_left, Some(1.0), "zoom", Some(0.0), None),
            ("contain", &src_mp4, &out_contain, Some(1.0), "contain", None, None),
            ("silent-shortest", &silent_mp4, &out_silent, None, "zoom", Some(0.5), None),
        ];
        for (label, inp, out_p, dur_opt, fit, fx, fpts) in cases {
            let res = export_formatted_clip_ffmpeg_sync(
                inp.to_string_lossy().to_string(),
                out_p.to_string_lossy().to_string(),
                Some(0.0),
                dur_opt,
                Some(720),
                Some(23),
                Some(true),
                Some(false),
                None,
                Some(VerticalFrameSpec {
                    frame_base64: b64.clone(),
                    video_y: 266,
                    video_h: 706,
                    video_fit: fit.to_string(),
                    focus_x: fx,
                    focus_points: fpts,
                }),
            )
            .unwrap_or_else(|e| panic!("vertical frame {} export failed: {}", label, e));

            let info = probe_video_info(&res).expect("probe vf output failed");
            assert_eq!(info.width, 720, "{}", label);
            assert_eq!(info.height, 1280, "{}", label);
            assert!(info.has_audio, "{}", label);
            assert!(info.duration >= 0.8 && info.duration <= 1.5, "{} duration out of bounds: {}", label, info.duration);
        }
    }

    #[test]
    fn test_run_command_output_with_timeout_fast_and_slow() {
        let ffmpeg = resolve_bin("ffmpeg");
        let mut fast = silent_command(&ffmpeg);
        fast.arg("-version");
        let fast_out = run_command_output_with_timeout(fast, Duration::from_secs(3))
            .expect("fast ffmpeg -version should succeed within 3s");
        assert!(fast_out.status.success());

        #[cfg(unix)]
        let slow = {
            let mut c = silent_command("sleep");
            c.arg("5");
            c
        };
        #[cfg(windows)]
        let slow = {
            let mut c = silent_command("ping");
            c.args(["-n", "6", "127.0.0.1"]);
            c
        };
        let t0 = Instant::now();
        let slow_out = run_command_output_with_timeout(slow, Duration::from_millis(150));
        assert!(slow_out.is_none(), "slow command should time out");
        assert!(t0.elapsed() < Duration::from_millis(1500), "timeout took too long: {:?}", t0.elapsed());
    }

    #[test]
    fn test_unique_temp_nonce_never_collides_across_threads() {
        let handles: Vec<_> = (0..8)
            .map(|_| {
                std::thread::spawn(|| {
                    (0..32).map(|_| unique_temp_nonce()).collect::<Vec<_>>()
                })
            })
            .collect();
        let mut set = std::collections::HashSet::new();
        for h in handles {
            for n in h.join().expect("nonce thread should finish") {
                set.insert(n);
            }
        }
        assert_eq!(set.len(), 256, "unique_temp_nonce collided across threads");
    }
}
