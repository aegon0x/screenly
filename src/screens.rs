//! Video screenshots, following Upload-Assistant's `takescreens.py`:
//! * frames evenly spaced from 5 % to 90 % of the runtime (`valid_ss_time`)
//! * fast seek, first video stream only, PNG with `compression_level` + `pred mixed`
//! * HDR (PQ/HLG) tone-mapped to SDR with zscale + tonemap, falling back to plain capture
//! * PAR-corrected scaling for anamorphic sources
//! * optional frame-number overlay
//! * frames ≤ 75 KB (black/blank) or over the host limit are retaken at
//!   +5 s, +10 s, −10 s, +100 s, −100 s offsets

use crate::config::ScreenSettings;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Extensions offered in the file picker. Anything ffprobe can read works — files with
/// other extensions are accepted too (pick "All files" or drag them in).
pub const VIDEO_EXTS: &[&str] = &[
    "mkv", "mk3d", "mp4", "m4v", "mov", "qt", "avi", "divx", "xvid", "wmv", "asf", "webm", "ogv", "ogm", "flv", "f4v",
    "ts", "m2ts", "mts", "m2t", "tp", "trp", "mpg", "mpeg", "mpe", "m1v", "m2v", "mpv", "vob", "evo", "3gp", "3g2",
    "rm", "rmvb", "mxf", "dv", "nut", "y4m", "ivf", "wtv", "dvr-ms",
    // raw elementary streams
    "264", "h264", "avc", "x264", "265", "h265", "hevc", "x265", "vc1", "obu", "av1", "vvc", "266",
];
const MIN_GOOD_BYTES: u64 = 75_000;
const RETAKE_OFFSETS: [f64; 5] = [5.0, 10.0, -10.0, 100.0, -100.0];
pub const TONEMAP_ALGORITHMS: &[&str] = &["mobius", "hable", "reinhard", "clip", "linear", "gamma"];

#[derive(Clone, Debug)]
pub struct VideoInfo {
    pub duration: f64,
    pub fps: f64,
    pub width: u32,
    pub height: u32,
    pub sar: (u32, u32),
    pub codec: String,
    pub transfer: String,
    pub hdr: bool,
    /// Raw elementary stream (.264/.hevc/…): no container index or duration, so the
    /// duration comes from counting frames and seeking decodes up to the timestamp.
    pub raw: bool,
}

impl VideoInfo {
    pub fn hdr_label(&self) -> &'static str {
        match self.transfer.as_str() {
            "smpte2084" => "HDR10 / PQ",
            "arib-std-b67" => "HLG",
            _ => "SDR",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Tools {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Shot {
    pub path: PathBuf,
    pub time: f64,
    pub size: u64,
    pub tonemapped: bool,
    pub retaken: bool,
    pub warning: Option<String>,
    /// Small RGBA preview: ([w, h], pixels).
    pub thumb: Option<([usize; 2], Vec<u8>)>,
}

pub struct CaptureOpts {
    pub ffmpeg: PathBuf,
    pub compression: u32,
    pub tonemap: bool,
    pub algorithm: String,
    pub desat: f32,
    pub overlay: bool,
    pub max_bytes: Option<u64>,
    /// Final file names already used in this capture run.
    pub taken: std::sync::Mutex<std::collections::HashSet<PathBuf>>,
}

fn command(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

fn which(name: &str) -> Option<PathBuf> {
    let file = exe(name);
    let from_path = std::env::var_os("PATH")
        .and_then(|p| std::env::split_paths(&p).map(|d| d.join(&file)).find(|p| p.is_file()));
    from_path.or_else(|| winget_ffmpeg_dir().map(|d| d.join(&file)).filter(|p| p.is_file()))
}

/// Gyan's winget FFmpeg package is not always on PATH.
fn winget_ffmpeg_dir() -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Microsoft/WinGet/Packages");
    std::fs::read_dir(base)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("Gyan.FFmpeg"))
        .flat_map(|e| std::fs::read_dir(e.path()).into_iter().flatten().flatten())
        .map(|e| e.path().join("bin"))
        .find(|p| p.join(exe("ffmpeg")).is_file())
}

/// Configured paths win; otherwise use ffprobe from PATH and the ffmpeg next to it
/// (same build), falling back to any ffmpeg on PATH.
pub fn find_tools(s: &ScreenSettings) -> Result<Tools, String> {
    let configured = |p: &str| Some(PathBuf::from(p.trim())).filter(|p| !p.as_os_str().is_empty());
    let ffprobe = configured(&s.ffprobe_path)
        .or_else(|| which("ffprobe"))
        .ok_or("ffprobe not found — install FFmpeg (winget install Gyan.FFmpeg) or set its path in Settings")?;
    let ffmpeg = configured(&s.ffmpeg_path)
        .or_else(|| ffprobe.parent().map(|d| d.join(exe("ffmpeg"))).filter(|p| p.is_file()))
        .or_else(|| which("ffmpeg"))
        .ok_or("ffmpeg not found — install FFmpeg (winget install Gyan.FFmpeg) or set its path in Settings")?;
    for p in [&ffmpeg, &ffprobe] {
        if !p.is_file() {
            return Err(format!("Not found: {}", p.display()));
        }
    }
    Ok(Tools { ffmpeg, ffprobe })
}

fn parse_rate(s: &str) -> Option<f64> {
    let (n, d) = s.split_once('/').unwrap_or((s, "1"));
    let (n, d): (f64, f64) = (n.trim().parse().ok()?, d.trim().parse().ok()?);
    (d != 0.0 && n > 0.0).then(|| n / d)
}

pub fn probe(ffprobe: &Path, video: &Path) -> Result<VideoInfo, String> {
    let out = command(ffprobe)
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries"])
        .arg("stream=codec_name,width,height,sample_aspect_ratio,avg_frame_rate,r_frame_rate,color_transfer,duration:format=duration")
        .args(["-of", "json"])
        .arg(video)
        .output()
        .map_err(|e| format!("Could not run ffprobe: {e}"))?;
    if !out.status.success() {
        return Err(format!("ffprobe failed: {}", last_line(&out.stderr)));
    }
    let mut info = parse_probe(&String::from_utf8_lossy(&out.stdout))?;
    if info.raw {
        let frames = count_frames(ffprobe, video)?;
        info.duration = frames as f64 / info.fps;
    }
    if info.duration <= 0.0 {
        return Err("Could not read the video duration".into());
    }
    Ok(info)
}

/// Count video packets (= frames for raw streams). Reads the whole file, but fast.
fn count_frames(ffprobe: &Path, video: &Path) -> Result<u64, String> {
    let out = command(ffprobe)
        .args(["-v", "error", "-select_streams", "v:0", "-count_packets", "-show_entries", "stream=nb_read_packets", "-of", "csv=p=0"])
        .arg(video)
        .output()
        .map_err(|e| format!("Could not run ffprobe: {e}"))?;
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .trim_end_matches(',')
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| "Could not count the frames of this raw video stream".to_string())
}

fn parse_probe(json: &str) -> Result<VideoInfo, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("ffprobe output unreadable: {e}"))?;
    let st = v.get("streams").and_then(|s| s.get(0)).ok_or("No video stream found")?;
    let text = |o: &Value, k: &str| o.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let num = |o: &Value, k: &str| o.get(k).and_then(|x| x.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| x.as_f64()));
    let duration = v
        .get("format")
        .and_then(|f| num(f, "duration"))
        .or_else(|| num(st, "duration"))
        .filter(|d| *d > 0.0);
    let raw = duration.is_none();
    let codec = text(st, "codec_name");
    let valid = |f: &f64| *f > 0.0 && *f < 1000.0;
    let fps = if raw {
        // Raw streams: the demuxer's avg rate is a 25 fps guess; r_frame_rate comes from
        // the bitstream timing (H.264 counts fields, so it's twice the frame rate).
        parse_rate(&text(st, "r_frame_rate"))
            .map(|r| if codec == "h264" { r / 2.0 } else { r })
            .filter(valid)
            .or_else(|| parse_rate(&text(st, "avg_frame_rate")).filter(valid))
    } else {
        parse_rate(&text(st, "avg_frame_rate")).filter(valid).or_else(|| parse_rate(&text(st, "r_frame_rate")).filter(valid))
    }
    .unwrap_or(24.0);
    let duration = duration.unwrap_or(0.0);
    let width = st.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
    let height = st.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
    if width == 0 || height == 0 {
        return Err("Could not read the video resolution".into());
    }
    let sar = text(st, "sample_aspect_ratio")
        .split_once(':')
        .and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)))
        .filter(|(a, b)| *a > 0 && *b > 0)
        .unwrap_or((1, 1));
    let transfer = text(st, "color_transfer");
    let hdr = matches!(transfer.as_str(), "smpte2084" | "arib-std-b67");
    Ok(VideoInfo { duration, fps, width, height, sar, codec, transfer, hdr, raw })
}

/// Upload-Assistant's `valid_ss_time`: usable range 5 %–90 %, equal frame intervals.
pub fn timestamps(count: u32, duration: f64, fps: f64) -> Vec<f64> {
    let count = count.max(1) as i64;
    let total_frames = (duration * fps) as i64;
    let start = (total_frames as f64 * 0.05) as i64;
    let end = (total_frames as f64 * 0.9) as i64;
    let usable = (end - start).max(0);
    let interval = if count > 1 { usable / count } else { usable };
    (0..count).map(|i| (start + i * interval) as f64 / fps).collect()
}

fn round_even(v: f64) -> u32 {
    let r = v.round() as u32;
    r - r % 2
}

/// Escape a value for use inside a single-quoted ffmpeg filter option.
fn filter_quote(s: &str) -> String {
    s.replace('\\', "/").replace(':', "\\:").replace('\'', "")
}

fn filter_chain(o: &CaptureOpts, info: &VideoInfo, t: f64, tonemap: bool, overlay: bool) -> String {
    let mut f: Vec<String> = Vec::new();
    let (sn, sd) = info.sar;
    let out_h = info.height;
    if sn != sd {
        let w = round_even(info.width as f64 * sn as f64 / sd as f64);
        f.push(format!("scale={w}:{}", round_even(out_h as f64)));
    }
    if tonemap {
        f.push("zscale=transfer=linear:npl=100".into());
        f.push("format=gbrpf32le".into());
        f.push("zscale=primaries=bt709".into());
        f.push(format!("tonemap=tonemap={}:desat={}", o.algorithm, o.desat));
        f.push("zscale=transfer=bt709:matrix=bt709:range=tv".into());
    }
    if overlay {
        let size = ((out_h as f64 / 1080.0) * 30.0).round().max(14.0) as u32;
        let font = if cfg!(windows) {
            let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
            format!("fontfile='{}':", filter_quote(&format!("{dir}/Fonts/arial.ttf")))
        } else {
            String::new()
        };
        let mut lines = vec![format!("Frame Number\\: {}", (t * info.fps).round() as u64)];
        if tonemap {
            lines.push("Tonemapped HDR".into());
        }
        for (i, text) in lines.iter().enumerate() {
            let y = 10 + i as u32 * (size + 10);
            f.push(format!(
                "drawtext={font}text='{text}':fontcolor=white:fontsize={size}:x=10:y={y}:box=1:boxcolor=black@0.5:boxborderw=6"
            ));
        }
    }
    f.push("format=rgb24".into());
    f.join(",")
}

/// The most useful line of ffmpeg's error output: skip the generic wrap-up lines
/// ("Terminating thread…", "Conversion failed!") that only say *that* it failed.
fn last_line(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let generic = |l: &str| {
        let l = l.to_ascii_lowercase();
        l.contains("terminating thread") || l.contains("conversion failed") || l.contains("error while filtering")
            || l.contains("nothing was written") || l.contains("error closing") || l.contains("task finished with error")
    };
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines
        .iter()
        .find(|l| !generic(l))
        .or_else(|| lines.last())
        .map(|l| l.to_string())
        .unwrap_or_else(|| "unknown error".into())
}

fn run_capture(o: &CaptureOpts, info: &VideoInfo, video: &Path, t: f64, out: &Path, tonemap: bool, overlay: bool) -> Result<(), String> {
    let _ = std::fs::remove_file(out);
    let seek = format!("{t:.3}");
    let mut cmd = command(&o.ffmpeg);
    cmd.args(["-y", "-loglevel", "error", "-hide_banner"]);
    if info.raw {
        // No index to jump to: give the real frame rate, then decode up to `t` (exact frame).
        cmd.args(["-framerate", &format!("{}", info.fps)]).arg("-i").arg(video).args(["-ss", &seek]);
    } else {
        cmd.args(["-ss", &seek]).arg("-i").arg(video);
    }
    let child = cmd
        .args(["-map", "0:v:0", "-an", "-sn", "-frames:v", "1"])
        .args(["-vf", &filter_chain(o, info, t, tonemap, overlay)])
        .args(["-compression_level", &o.compression.to_string(), "-pred", "mixed"])
        .arg(out)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not run ffmpeg: {e}"))?;
    // Remember the process so closing the app can stop it (see `shutdown`).
    let pid = child.id();
    RUNNING.lock().unwrap().push(pid);
    let output = child.wait_with_output();
    RUNNING.lock().unwrap().retain(|p| *p != pid);
    let output = output.map_err(|e| format!("ffmpeg did not finish: {e}"))?;
    if output.status.success() && out.is_file() {
        Ok(())
    } else {
        Err(format!("ffmpeg failed: {}", last_line(&output.stderr)))
    }
}

/// One capture. Falls back step by step so a frame is always produced when possible:
/// without the frame-number overlay, then without tone-mapping (e.g. ffmpeg lacking zscale).
/// Returns (size, tone-mapped, note about a dropped overlay).
fn capture(o: &CaptureOpts, info: &VideoInfo, video: &Path, t: f64, out: &Path) -> Result<(u64, bool, Option<String>), String> {
    let want_tm = o.tonemap && info.hdr;
    let mut note = None;
    let mut attempts: Vec<(bool, bool)> = vec![(want_tm, o.overlay)];
    if o.overlay {
        attempts.push((want_tm, false));
    }
    if want_tm {
        attempts.push((false, false));
    }
    let mut first_err: Option<String> = None;
    let mut done = None;
    for (tm, ov) in attempts {
        match run_capture(o, info, video, t, out, tm, ov) {
            Ok(()) => {
                done = Some(tm);
                if o.overlay && !ov {
                    note = Some(format!("Frame number could not be drawn: {}", first_err.clone().unwrap_or_default()));
                }
                break;
            }
            Err(e) => {
                first_err.get_or_insert(e);
            }
        }
    }
    let tonemapped = done.ok_or_else(|| first_err.unwrap_or_else(|| "ffmpeg failed".into()))?;
    let size = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
    Ok((size, tonemapped, note))
}

fn problem(size: u64, max: Option<u64>) -> Option<String> {
    if size <= MIN_GOOD_BYTES {
        Some("Very small image — possibly a black or blank frame".into())
    } else if let Some(m) = max.filter(|m| size > *m) {
        Some(format!("{:.1} MB is over the selected host's {} MB limit", size as f64 / 1e6, m / 1_000_000))
    } else {
        None
    }
}

/// `Movie.Name.mkv,02_06_34.png` — the video's file name plus the frame time.
pub fn shot_file_name(video: &Path, t: f64) -> String {
    let name = video.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "video".into());
    let s = t.max(0.0) as u64;
    format!("{name},{:02}_{:02}_{:02}.png", s / 3600, (s / 60) % 60, s % 60)
}

/// Capture at `t` into `dir`, retaking at offsets when the frame looks blank or is over
/// the host limit; the file is named after the video and the final frame time.
pub fn shoot(o: &CaptureOpts, info: &VideoInfo, video: &Path, t: f64, dir: &Path, index: usize) -> Result<Shot, String> {
    // The folder may have been cleaned up in the meantime (cleanup removes empty folders).
    std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let tmp = dir.join(format!(".capture-{}-{index}.png", std::process::id()));
    let shot = shoot_to(o, info, video, t, &tmp);
    let mut shot = match shot {
        Ok(s) => s,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
    };
    // Unique final name (two frames can share a second in very short clips).
    let final_path = {
        let mut taken = o.taken.lock().unwrap();
        let base = shot_file_name(video, shot.time);
        let mut p = dir.join(&base);
        let mut n = 2;
        while taken.contains(&p) {
            p = dir.join(base.replace(".png", &format!(" ({n}).png")));
            n += 1;
        }
        taken.insert(p.clone());
        p
    };
    let _ = std::fs::remove_file(&final_path);
    std::fs::rename(&tmp, &final_path).map_err(|e| format!("Could not save {}: {e}", final_path.display()))?;
    shot.path = final_path;
    Ok(shot)
}

fn shoot_to(o: &CaptureOpts, info: &VideoInfo, video: &Path, t: f64, out: &Path) -> Result<Shot, String> {
    let (mut size, mut tonemapped, mut note) = capture(o, info, video, t, out)?;
    let mut time = t;
    let mut retaken = false;
    if problem(size, o.max_bytes).is_some() {
        let last = (info.duration - 1.0).max(0.0);
        for off in RETAKE_OFFSETS {
            let t2 = (t + off).clamp(0.0, last);
            if let Ok((s2, tm2, n2)) = capture(o, info, video, t2, out) {
                (size, tonemapped, time, retaken, note) = (s2, tm2, t2, true, n2);
                if problem(s2, o.max_bytes).is_none() {
                    break;
                }
            }
        }
    }
    Ok(Shot {
        path: out.to_path_buf(),
        time,
        size,
        tonemapped,
        retaken,
        warning: problem(size, o.max_bytes).or(note),
        thumb: thumbnail(out, 360),
    })
}

fn thumbnail(path: &Path, width: u32) -> Option<([usize; 2], Vec<u8>)> {
    let img = image::open(path).ok()?;
    let h = (img.height() as f64 * width as f64 / img.width().max(1) as f64).round().max(1.0) as u32;
    let small = image::imageops::thumbnail(&img, width, h);
    Some(([small.width() as usize, small.height() as usize], small.into_raw()))
}

/// ffmpeg processes currently capturing (process ids).
static RUNNING: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

/// Called when the app closes: stop ffmpeg captures still running (they are separate
/// processes and would otherwise finish writing after Screenly exits), then delete this
/// process's half-written `.capture-…` files.
pub fn shutdown() {
    let pids: Vec<u32> = std::mem::take(&mut *RUNNING.lock().unwrap());
    for pid in &pids {
        let _ = command(Path::new("taskkill")).args(["/F", "/T", "/PID", &pid.to_string()]).output();
    }
    let prefix = format!(".capture-{}-", std::process::id());
    let Ok(dirs) = std::fs::read_dir(temp_base()) else { return };
    for dir in dirs.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        if let Ok(files) = std::fs::read_dir(&dir) {
            for f in files.flatten() {
                if f.file_name().to_string_lossy().starts_with(&prefix) {
                    let _ = std::fs::remove_file(f.path());
                }
            }
        }
        let _ = std::fs::remove_dir(&dir); // only when empty
    }
}

/// Where screenshots go when no output folder is set: `%TEMP%\Screenly`.
/// Everything in here is temporary and cleaned up automatically.
pub fn temp_base() -> PathBuf {
    std::env::temp_dir().join(crate::config::APP_NAME)
}

/// True for screenshots Screenly wrote to its temp folder (never the user's own folder).
pub fn is_temp_capture(path: &Path) -> bool {
    path.starts_with(temp_base())
}

/// Delete a temp screenshot and its video folder once that folder is empty.
pub fn remove_temp_capture(path: &Path) {
    if !is_temp_capture(path) {
        return;
    }
    let _ = std::fs::remove_file(path);
    if let Some(dir) = path.parent().filter(|d| *d != temp_base()) {
        let _ = std::fs::remove_dir(dir); // only succeeds when empty
    }
}

/// Remove temp screenshot folders left behind by a crash or a killed app (older than `max_age`).
pub fn purge_stale_temp(max_age: std::time::Duration) {
    let Ok(entries) = std::fs::read_dir(temp_base()) else { return };
    for e in entries.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > max_age);
        if old {
            let p = e.path();
            let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        }
    }
}

/// `<output dir or %TEMP%\Screenly>\<video name>`.
pub fn output_dir(s: &ScreenSettings, video: &Path) -> PathBuf {
    let base = Some(PathBuf::from(s.output_dir.trim()))
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(temp_base);
    base.join(file_stem(video))
}

pub fn file_stem(video: &Path) -> String {
    let stem = video.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "video".into());
    stem.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect()
}

pub fn fmt_time(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_follow_upload_assistant() {
        // 1000 s @ 24 fps, 4 shots: frames 1200 + i * (21600 - 1200) / 4
        let t = timestamps(4, 1000.0, 24.0);
        assert_eq!(t, vec![50.0, 262.5, 475.0, 687.5]);
        assert_eq!(timestamps(1, 100.0, 25.0), vec![5.0]);
    }

    #[test]
    fn temp_capture_cleanup() {
        let dir = temp_base().join("cleanup-test-video.mkv");
        std::fs::create_dir_all(&dir).unwrap();
        let shot = dir.join("cleanup-test-video.mkv,00_00_01.png");
        std::fs::write(&shot, b"x").unwrap();
        assert!(is_temp_capture(&shot));
        remove_temp_capture(&shot);
        assert!(!shot.exists() && !dir.exists(), "file and empty folder removed");

        // Files outside the temp folder are never touched.
        let mine = std::env::temp_dir().join("screenly-not-temp-capture.png");
        std::fs::write(&mine, b"x").unwrap();
        assert!(!is_temp_capture(&mine));
        remove_temp_capture(&mine);
        assert!(mine.exists());
        let _ = std::fs::remove_file(mine);
    }

    #[test]
    fn shot_names_use_video_name_and_time() {
        let v = Path::new("D:/x/Drishyam.The.Conclusion.2026.1080p.NF.WEBRip.DD5.1.x265-MHYSA.mkv");
        assert_eq!(shot_file_name(v, 7594.9), "Drishyam.The.Conclusion.2026.1080p.NF.WEBRip.DD5.1.x265-MHYSA.mkv,02_06_34.png");
    }

    #[test]
    fn raw_stream_probe() {
        let json = r#"{"streams":[{"codec_name":"h264","width":1280,"height":720,"r_frame_rate":"48/1","avg_frame_rate":"25/1"}],"format":{}}"#;
        let i = parse_probe(json).unwrap();
        assert!(i.raw);
        assert_eq!(i.fps, 24.0);
    }

    #[test]
    fn probe_json_parsed() {
        let json = r#"{"streams":[{"codec_name":"hevc","width":3840,"height":2160,"sample_aspect_ratio":"1:1",
            "avg_frame_rate":"24000/1001","color_transfer":"smpte2084"}],"format":{"duration":"5400.5"}}"#;
        let i = parse_probe(json).unwrap();
        assert!(i.hdr);
        assert_eq!((i.width, i.height, i.sar), (3840, 2160, (1, 1)));
        assert!((i.fps - 23.976).abs() < 0.001);
        assert_eq!(i.hdr_label(), "HDR10 / PQ");
    }

    /// Real ffmpeg run: `cargo test -- --ignored`. Generates SDR + HDR-tagged clips and captures them.
    #[test]
    #[ignore]
    fn end_to_end_capture() {
        let tools = find_tools(&ScreenSettings::default()).expect("ffmpeg/ffprobe");
        let dir = std::env::temp_dir().join("screenly-e2e");
        std::fs::create_dir_all(&dir).unwrap();
        let make = |name: &str, extra: &[&str]| {
            let out = dir.join(name);
            let st = command(&tools.ffmpeg)
                .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=24:duration=60"])
                .args(extra)
                .arg(&out)
                .status()
                .unwrap();
            assert!(st.success(), "could not generate {name}");
            out
        };
        let sdr = make("sdr.mkv", &["-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"]);
        let hdr = make(
            "hdr.mkv",
            &["-vf", "setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc",
              "-c:v", "libx265", "-preset", "ultrafast", "-pix_fmt", "yuv420p10le",
              "-x265-params", "log-level=error:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc"],
        );
        let raw = make("raw.264", &["-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-f", "h264"]);
        let raw_info = probe(&tools.ffprobe, &raw).unwrap();
        assert!(raw_info.raw);
        assert!((raw_info.fps - 24.0).abs() < 0.01, "raw fps {}", raw_info.fps);
        assert!((raw_info.duration - 60.0).abs() < 0.1, "raw duration {}", raw_info.duration);
        for (video, is_hdr, overlay) in [(&sdr, false, false), (&sdr, false, true), (&hdr, true, true), (&raw, false, true)] {
            let info = probe(&tools.ffprobe, video).unwrap();
            assert_eq!(info.hdr, is_hdr, "HDR detection for {}", video.display());
            let o = CaptureOpts {
                ffmpeg: tools.ffmpeg.clone(),
                compression: 6,
                tonemap: true,
                algorithm: "mobius".into(),
                desat: 10.0,
                overlay,
                max_bytes: Some(10_000_000),
                taken: Default::default(),
            };
            let times = timestamps(3, info.duration, info.fps);
            for (i, t) in times.iter().enumerate() {
                // Output folder deliberately missing (as after a Retake cleanup): must be recreated.
                let out_dir = dir.join("missing-output-folder");
                if i == 0 {
                    let _ = std::fs::remove_dir_all(&out_dir);
                }
                let shot = shoot(&o, &info, video, *t, &out_dir, i).unwrap();
                assert_eq!(shot.path.file_name().unwrap().to_string_lossy(), shot_file_name(video, shot.time));
                assert!(shot.size > 0 && shot.thumb.is_some());
                assert_eq!(shot.tonemapped, info.hdr, "tonemap state for {}", video.display());
                println!("{} @ {:.2}s -> {} bytes tonemapped={} retaken={} warn={:?}",
                    file_stem(video), shot.time, shot.size, shot.tonemapped, shot.retaken, shot.warning);
            }
        }
    }

    #[test]
    fn anamorphic_scale_and_tonemap_chain() {
        let o = CaptureOpts {
            ffmpeg: PathBuf::new(),
            compression: 6,
            tonemap: true,
            algorithm: "mobius".into(),
            desat: 10.0,
            overlay: false,
            max_bytes: None,
            taken: Default::default(),
        };
        let info = VideoInfo { duration: 1.0, fps: 25.0, width: 720, height: 576, sar: (64, 45), codec: "mpeg2video".into(), transfer: String::new(), hdr: false, raw: false };
        let chain = filter_chain(&o, &info, 0.0, false, false);
        assert_eq!(chain, "scale=1024:576,format=rgb24");
        assert!(filter_chain(&o, &info, 0.0, true, false).contains("tonemap=tonemap=mobius:desat=10"));
        assert!(filter_chain(&o, &info, 0.0, false, true).contains("drawtext="));
    }

    #[test]
    fn ffmpeg_error_skips_generic_lines() {
        let err = b"[vf#0:0 @ 0x1] Error reinitializing filters!\n[out#0/image2 @ 0x2] Terminating thread with return code -22\nConversion failed!\n";
        assert_eq!(last_line(err), "[vf#0:0 @ 0x1] Error reinitializing filters!");
        assert_eq!(last_line(b"Conversion failed!\n"), "Conversion failed!");
    }
}
