//! Image host clients. Imgbox/Pixhost/Lostimg follow imghost.py; the rest follow the
//! upload code in Upload-Assistant (Audionut / wastaken7) and upbrr.

use crate::config::{AuthMethod, BbStyle, HostId, Settings, ThumbMode, UploadTarget};
use base64::Engine;
use regex::Regex;
use reqwest::blocking::{multipart, Client, RequestBuilder};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;
use url::Url;

const CLASSIC_EXTS: &[&str] = &["gif", "jpeg", "jpg", "png"];
pub const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];

/// URLs returned by a host. `small` / `medium` are the host's own previews (if any);
/// `thumb` is the one chosen for the BBCode.
#[derive(Clone, Debug, PartialEq)]
pub struct Uploaded {
    pub thumb: String,
    pub raw: String,
    pub viewer: String,
    pub small: Option<String>,
    pub medium: Option<String>,
}

impl Uploaded {
    fn same(url: String) -> Self {
        Self { thumb: url.clone(), raw: url.clone(), viewer: url, small: None, medium: None }
    }

    fn new(raw: String, viewer: String, small: Option<String>, medium: Option<String>) -> Self {
        let thumb = medium.clone().or_else(|| small.clone()).unwrap_or_else(|| raw.clone());
        Self { thumb, raw, viewer, small, medium }
    }

    /// Pick the BBCode thumbnail for a mode, falling back to what the host returned.
    pub fn choose(&mut self, mode: ThumbMode) {
        let pick = match mode {
            ThumbMode::Native | ThumbMode::Small => self.small.clone().or_else(|| self.medium.clone()),
            ThumbMode::Medium => self.medium.clone().or_else(|| self.small.clone()),
            ThumbMode::Full | ThumbMode::Custom => None,
        };
        self.thumb = pick.unwrap_or_else(|| self.raw.clone());
    }
}

#[derive(Clone, Debug)]
pub struct UploadOutput {
    pub direct_url: String,
    pub bbcode: String,
}

pub fn is_supported_image(path: &Path) -> bool {
    ext_of(path).map(|e| IMAGE_EXTS.contains(&e.as_str())).unwrap_or(false)
}

fn ext_of(path: &Path) -> Option<String> {
    path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase())
}

const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

fn new_client() -> Result<Client, String> {
    use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, ACCEPT_LANGUAGE};
    // Browser-like defaults: some hosts (Imgbox) reject bare clients with a fake 503.
    // Per-request headers (e.g. Accept: application/json) still take precedence.
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"));
    headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("en-US,en;q=0.9"));
    Client::builder()
        .cookie_store(true)
        .user_agent(BROWSER_UA)
        .default_headers(headers)
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| format!("Could not create HTTP client: {e}"))
}

fn preview(body: &str) -> String {
    let p: String = body.chars().take(300).collect();
    p.replace(['\n', '\r'], " ")
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "image.png".into())
}

fn file_part(path: &Path) -> Result<multipart::Part, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Cannot read file: {e}"))?;
    let mime = match ext_of(path).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        _ => "application/octet-stream",
    };
    multipart::Part::bytes(bytes)
        .file_name(file_name(path))
        .mime_str(mime)
        .map_err(|e| e.to_string())
}

fn b64_file(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Cannot read file: {e}"))?;
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// Send a request; return (status, body) or a readable error.
fn send(req: RequestBuilder, host: &str) -> Result<(u16, String), String> {
    let resp = req.send().map_err(|e| format!("{host} request failed: {e}"))?;
    let status = resp.status().as_u16();
    let body = resp.text().map_err(|e| format!("{host} response unreadable: {e}"))?;
    Ok((status, body))
}

fn ok_json(status: u16, body: &str, host: &str) -> Result<Value, String> {
    let v: Option<Value> = serde_json::from_str(body).ok();
    if !(200..300).contains(&status) {
        let msg = v.as_ref().and_then(error_message).unwrap_or_else(|| preview(body));
        return Err(format!("{host} HTTP {status}: {msg}"));
    }
    v.ok_or_else(|| format!("{host} returned non-JSON: {}", preview(body)))
}

fn error_message(v: &Value) -> Option<String> {
    let e = v.get("error")?;
    e.get("message")
        .and_then(Value::as_str)
        .or_else(|| e.as_str())
        .map(str::to_string)
        .filter(|s| !s.is_empty())
}

fn s(v: &Value, path: &[&str]) -> Option<String> {
    let mut cur = v;
    for p in path {
        cur = cur.get(p)?;
    }
    cur.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn validate(path: &Path, host: HostId) -> Result<(), String> {
    let info = host.info();
    if info.classic_formats_only && !ext_of(path).map(|e| CLASSIC_EXTS.contains(&e.as_str())).unwrap_or(false) {
        return Err(format!("{} only accepts PNG, JPG and GIF", info.name));
    }
    if let Some(max) = info.max_bytes {
        let size = std::fs::metadata(path).map_err(|e| format!("Cannot read file: {e}"))?.len();
        if size > max {
            return Err(format!(
                "File too big for {} ({:.1} MB, limit {} MB)",
                info.name,
                size as f64 / 1e6,
                max / 1_000_000
            ));
        }
    }
    Ok(())
}

/// Resize to `width` px wide (never upscale) and save as a JPEG in the temp folder.
pub fn make_thumbnail(path: &Path, width: u32) -> Result<std::path::PathBuf, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let img = image::open(path).map_err(|e| format!("Cannot read image for thumbnail: {e}"))?;
    let img = if img.width() > width { img.resize(width, u32::MAX, image::imageops::FilterType::Lanczos3) } else { img };
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "image".into());
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("screenly-thumbs-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let out = dir.join(format!("{stem}_thumb.jpg"));
    let file = std::fs::File::create(&out).map_err(|e| e.to_string())?;
    image::codecs::jpeg::JpegEncoder::new_with_quality(std::io::BufWriter::new(file), 90)
        .encode_image(&img.to_rgb8())
        .map_err(|e| format!("Cannot write thumbnail: {e}"))?;
    Ok(out)
}

pub fn build_bbcode(style: BbStyle, host: Option<HostId>, u: &Uploaded) -> String {
    let has_thumb = u.thumb != u.raw;
    let upper = host == Some(HostId::Imgbox);
    let (url_o, url_c, img_o, img_c) = if upper {
        ("[URL=", "[/URL]", "[IMG]", "[/IMG]")
    } else {
        ("[url=", "[/url]", "[img]", "[/img]")
    };
    match style {
        BbStyle::FullImage => format!("{img_o}{}{img_c}", u.raw),
        BbStyle::ThumbToFull if has_thumb => format!("{url_o}{}]{img_o}{}{img_c}{url_c}", u.raw, u.thumb),
        BbStyle::ThumbToViewer if u.viewer != u.thumb => format!("{url_o}{}]{img_o}{}{img_c}{url_c}", u.viewer, u.thumb),
        _ => format!("{img_o}{}{img_c}", u.raw),
    }
}

// ================================================================= Uploader

struct ImgboxToken {
    token_id: String,
    token_secret: String,
    gallery_id: String,
    gallery_secret: String,
    /// Anonymous sessions must send the CSRF token with each upload.
    csrf: Option<String>,
}

/// Ready-to-use session for one upload target. `Sync`, so workers can share it.
pub struct Uploader {
    client: Client,
    target: UploadTarget,
    settings: Settings,
    imgbox: Option<ImgboxToken>,
}

impl Uploader {
    pub fn prepare(target: UploadTarget, settings: &Settings, log: &dyn Fn(String)) -> Result<Self, String> {
        settings.target_ready(target)?;
        let client = new_client()?;
        let imgbox = if target == UploadTarget::Host(HostId::Imgbox) {
            Some(match settings.auth(HostId::Imgbox) {
                AuthMethod::Login => {
                    log("Logging into Imgbox…".into());
                    let h = settings.host(HostId::Imgbox);
                    imgbox_login(&client, h.username.trim(), &h.password)?
                }
                _ => {
                    log("Opening anonymous Imgbox session…".into());
                    imgbox_anonymous(&client)?
                }
            })
        } else {
            None
        };
        log("Uploading…".into());
        Ok(Self { client, target, settings: settings.clone(), imgbox })
    }

    pub fn upload(&self, path: &Path) -> Result<UploadOutput, String> {
        let style = self.settings.bbcode_style;
        match self.target {
            UploadTarget::Host(host) => {
                validate(path, host)?;
                let mut u = self.upload_to(host, path)?;
                let mode = self.settings.thumb_mode(host);
                u.choose(mode);
                if mode == ThumbMode::Custom {
                    // Our own resized copy, uploaded as a second image.
                    let thumb = make_thumbnail(path, self.settings.host(host).thumbnail_size)?;
                    let result = self.upload_to(host, &thumb);
                    let _ = std::fs::remove_file(&thumb);
                    u.thumb = result.map_err(|e| format!("Thumbnail upload: {e}"))?.raw;
                }
                Ok(UploadOutput { bbcode: build_bbcode(style, Some(host), &u), direct_url: u.raw })
            }
            UploadTarget::PixhostLostimg => {
                validate(path, HostId::Pixhost)?;
                let thumb = self.upload_to(HostId::Pixhost, path).map_err(|e| format!("Pixhost thumbnail: {e}"))?;
                let full = self.upload_to(HostId::Lostimg, path).map_err(|e| format!("Lostimg full image: {e}"))?;
                let u = Uploaded::new(full.raw.clone(), full.raw, thumb.small, None);
                Ok(UploadOutput { bbcode: build_bbcode(style, None, &u), direct_url: u.raw })
            }
        }
    }

    fn upload_to(&self, host: HostId, path: &Path) -> Result<Uploaded, String> {
        let c = &self.client;
        let st = &self.settings;
        let key = st.api_key(host);
        let thumb = st.host(host).thumbnail_size;
        match host {
            HostId::Imgbox => {
                let t = self.imgbox.as_ref().ok_or("Imgbox session not ready")?;
                imgbox_upload(c, path, t, thumb)
            }
            HostId::Pixhost => pixhost_upload(c, path, thumb),
            HostId::Lostimg => lostimg_upload(c, path, &key, &st.host(host).expiration),
            HostId::Catbox => catbox_upload(c, path, &key),
            HostId::ImgBB => imgbb_style(c, path, "https://api.imgbb.com/1/upload", &key, "ImgBB"),
            HostId::Dalexni => imgbb_style(c, path, "https://dalexni.com/1/upload", &key, "Dalexni"),
            HostId::PtpImg => ptpimg_upload(c, path, &key),
            HostId::PtScreens => chevereto_multipart(c, path, "https://ptscreens.com/api/1/upload", &key, false, "PTScreens"),
            HostId::OnlyImage => chevereto_multipart(c, path, "https://onlyimage.org/api/1/upload", &key, false, "OnlyImage"),
            HostId::PassTheImage => chevereto_multipart(c, path, "https://passtheima.ge/api/1/upload", &key, false, "PassTheImage"),
            HostId::Reelflix => chevereto_multipart(c, path, "https://img.reelflix.cc/api/1/upload", &key, false, "Reelflix"),
            HostId::LuminaPix => chevereto_multipart(c, path, "https://luminapix.eu/api/1/upload", &key, true, "LuminaPix"),
            HostId::Lensdump => chevereto_b64(c, path, "https://lensdump.com/api/1/upload", &key, "image", "Lensdump"),
            HostId::Utppm => chevereto_b64(c, path, "https://utp.pm/api/1/upload", &key, "source", "UTPPM"),
            HostId::ThrImg => thrimg_upload(c, path, &key),
            HostId::SeedpoolCdn => seedpool_upload(c, path, &key),
            HostId::Samaritano => samaritano_upload(c, path, &key),
            HostId::MidnightScene => zipline_upload(c, path, "https://img.midnightscene.cc/api/upload", &key, "MidnightScene"),
            HostId::Bioma => zipline_upload(c, path, "https://img.thebioma.space/api/upload", &key, "BiOMA"),
            HostId::Zipline => zipline_upload(c, path, &st.endpoint(host), &key, "Zipline"),
            HostId::ShareX => sharex_upload(c, path, &st.endpoint(host), &key),
            HostId::HdbImg => {
                let h = st.host(host);
                hdb_upload(c, path, h.username.trim(), h.password.trim())
            }
        }
    }
}

/// "Test connection" from the Settings page.
pub fn test_host(id: HostId, s: &Settings) -> Result<String, String> {
    s.host_ready(id)?;
    let client = new_client()?;
    match (id, s.auth(id)) {
        (HostId::Imgbox, AuthMethod::Login) => {
            let h = s.host(id);
            imgbox_login(&client, h.username.trim(), &h.password)?;
            Ok("Logged in — upload token issued".into())
        }
        (HostId::Imgbox, _) => {
            imgbox_anonymous(&client)?;
            Ok("Anonymous upload token issued".into())
        }
        _ => {
            let target = if id.info().needs_url { s.endpoint(id) } else { id.info().website.to_string() };
            let parsed = Url::parse(&target).map_err(|e| format!("Invalid URL: {e}"))?;
            let base = format!("{}://{}/", parsed.scheme(), parsed.host_str().unwrap_or_default());
            let r = client.get(&base).send().map_err(|e| format!("{} unreachable: {e}", id.name()))?;
            let code = r.status().as_u16();
            if code < 500 {
                let what = match s.auth(id) {
                    AuthMethod::Anonymous => "anonymous uploads ready".to_string(),
                    _ => format!("{} set — verified on first upload", id.info().key_label.to_lowercase()),
                };
                Ok(format!("{} reachable — {what}", id.name()))
            } else {
                Err(format!("{} returned HTTP {code}", id.name()))
            }
        }
    }
}

// ================================================================= Imgbox

/// GET an Imgbox HTML page. Imgbox answers non-browser requests with a fake
/// "under heavy load" 503, so the client sends browser headers (see `new_client`).
fn imgbox_page(client: &Client, url: &str) -> Result<String, String> {
    let (status, body) = send(client.get(url), "Imgbox")?;
    if status == 200 {
        return Ok(body);
    }
    if body.contains("heavy load") {
        Err(format!("Imgbox is busy (HTTP {status}: \"under heavy load\") — try again in a minute"))
    } else {
        Err(format!("Imgbox returned HTTP {status}: {}", preview(&body)))
    }
}

fn imgbox_login(client: &Client, user: &str, pass: &str) -> Result<ImgboxToken, String> {
    let page = imgbox_page(client, "https://imgbox.com/login")?;
    let auth = imgbox_csrf(&page).ok_or_else(|| format!("Imgbox login form not found: {}", preview(&page)))?;

    let (status, body) = send(
        client
            .post("https://imgbox.com/login")
            .header("Origin", "https://imgbox.com")
            .header("Referer", "https://imgbox.com/login")
            .form(&[("utf8", "✓"), ("authenticity_token", auth.as_str()), ("user[login]", user), ("user[password]", pass)]),
        "Imgbox",
    )?;
    if !body.contains("My Images") {
        return Err(if status >= 500 {
            format!("Imgbox is busy (HTTP {status}) — try again in a minute")
        } else {
            "Imgbox login failed — check username and password".into()
        });
    }

    let (status, token) = send(imgbox_ajax(client.get("https://imgbox.com/ajax/token/generate"), &auth), "Imgbox")?;
    let re = Regex::new(r#"\{"ok":(.+?),"token_id":(.+?),"token_secret":"(.+?)"\}"#).unwrap();
    let caps = re
        .captures(&token)
        .ok_or_else(|| format!("Imgbox did not issue an upload token (HTTP {status}): {}", preview(&token)))?;
    if &caps[1] != "true" {
        return Err("Imgbox refused to issue an upload token".into());
    }
    Ok(ImgboxToken {
        token_id: caps[2].to_string(),
        token_secret: caps[3].to_string(),
        gallery_id: "null".into(),
        gallery_secret: "null".into(),
        csrf: None,
    })
}

fn imgbox_csrf(page: &str) -> Option<String> {
    [
        r#"name="authenticity_token"[^>]*value="([^"]+)""#,
        r#"name='authenticity_token'[^>]*value='([^']+)'"#,
        r#"name="csrf-token" content="([^"]+)""#,
        r#"content="([^"]+)" name="csrf-token""#,
    ]
        .iter()
        .find_map(|p| Regex::new(p).ok()?.captures(page)?.get(1).map(|m| m.as_str().trim().to_string()))
        .filter(|s| !s.is_empty())
}

fn imgbox_ajax(req: RequestBuilder, csrf: &str) -> RequestBuilder {
    req.header("Origin", "https://imgbox.com")
        .header("Referer", "https://imgbox.com/")
        .header("Accept", "application/json, text/javascript, */*; q=0.01")
        .header("X-Requested-With", "XMLHttpRequest")
        .header("X-CSRF-Token", csrf)
}

/// Anonymous session (upbrr method): CSRF from the home page, then a token via AJAX.
fn imgbox_anonymous(client: &Client) -> Result<ImgboxToken, String> {
    let page = imgbox_page(client, "https://imgbox.com/")?;
    let lower = page.to_lowercase();
    if lower.contains("cf-chl-") || lower.contains("checking your browser") {
        return Err("Imgbox is showing a browser challenge — try again later or use account login".into());
    }
    let csrf = imgbox_csrf(&page).ok_or("Imgbox page changed (no CSRF token)")?;
    let (status, body) = send(imgbox_ajax(client.post("https://imgbox.com/ajax/token/generate"), &csrf), "Imgbox")?;
    let v = ok_json(status, &body, "Imgbox")?;
    let field = |k: &str| match v.get(k) {
        Some(Value::String(s)) if !s.trim().is_empty() => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => "null".into(),
    };
    let token = ImgboxToken {
        token_id: field("token_id"),
        token_secret: field("token_secret"),
        gallery_id: field("gallery_id"),
        gallery_secret: field("gallery_secret"),
        csrf: Some(csrf),
    };
    if token.token_id == "null" || token.token_secret == "null" {
        return Err("Imgbox anonymous token response was incomplete".into());
    }
    Ok(token)
}

fn imgbox_upload(client: &Client, path: &Path, t: &ImgboxToken, thumb: u32) -> Result<Uploaded, String> {
    let form = multipart::Form::new()
        .text("token_id", t.token_id.clone())
        .text("token_secret", t.token_secret.clone())
        .text("content_type", "1")
        .text("thumbnail_size", format!("{thumb}r"))
        .text("gallery_id", t.gallery_id.clone())
        .text("gallery_secret", t.gallery_secret.clone())
        .text("comments_enabled", "0")
        .part("files[]", file_part(path)?);
    let mut req = client.post("https://imgbox.com/upload/process").multipart(form);
    if let Some(csrf) = &t.csrf {
        req = imgbox_ajax(req, csrf);
    }
    let (status, body) = send(req, "Imgbox")?;
    if !(200..300).contains(&status) {
        return Err(format!("Imgbox HTTP {status}: {}", preview(&body)));
    }
    let v: Option<Value> = serde_json::from_str(&body).ok();
    let thumb_url = v
        .as_ref()
        .and_then(|v| find_json_str(v, "thumbnail_url"))
        .or_else(|| find_response_value(&body, "thumbnail_url"))
        .ok_or_else(|| format!("Imgbox response had no thumbnail URL: {}", preview(&body)))?;
    let thumb_url = absolutize(thumb_url);
    let viewer = v.as_ref().and_then(|v| find_json_str(v, "image_url")).map(absolutize).unwrap_or_else(|| thumb_url.clone());
    let raw = match v.as_ref().and_then(|v| find_json_str(v, "original_url")) {
        Some(orig) => absolutize(orig),
        None => {
            let direct = imgbox_direct_url(&thumb_url)?;
            verify_image(client, &direct)?;
            direct
        }
    };
    Ok(Uploaded::new(raw, viewer, Some(thumb_url), None))
}

fn absolutize(u: String) -> String {
    if u.starts_with("//") {
        format!("https:{u}")
    } else {
        u
    }
}

fn find_json_str(v: &Value, key: &str) -> Option<String> {
    match v {
        Value::Object(map) => {
            if let Some(Value::String(s)) = map.get(key) {
                if !s.is_empty() {
                    return Some(s.clone());
                }
            }
            map.values().find_map(|c| find_json_str(c, key))
        }
        Value::Array(items) => items.iter().find_map(|c| find_json_str(c, key)),
        _ => None,
    }
}

fn find_response_value(body: &str, key: &str) -> Option<String> {
    let re = Regex::new(&format!(r#""{}"\s*:\s*"(.+?)""#, regex::escape(key))).ok()?;
    let raw = re.captures(body)?.get(1)?.as_str().to_string();
    serde_json::from_str::<String>(&format!("\"{raw}\"")).ok().or_else(|| Some(raw.replace("\\/", "/")))
}

/// thumbs2.imgbox.com/aa/bb/xyz_t.png -> images2.imgbox.com/aa/bb/xyz_o.png
fn imgbox_direct_url(thumb: &str) -> Result<String, String> {
    let mut u = Url::parse(thumb).map_err(|e| format!("Bad Imgbox thumbnail URL: {e}"))?;
    let host = u.host_str().unwrap_or_default().to_string();
    let new_host = Regex::new(r"^thumbs(\d*)\.").unwrap().replace(&host, "images${1}.").into_owned();
    let new_path = Regex::new(r"_t(\.[a-zA-Z0-9]+)$").unwrap().replace(u.path(), "_o${1}").into_owned();
    u.set_host(Some(&new_host)).map_err(|e| e.to_string())?;
    u.set_path(&new_path);
    Ok(u.to_string())
}

fn verify_image(client: &Client, url: &str) -> Result<(), String> {
    let r = client.get(url).send().map_err(|e| format!("Could not verify full-image URL: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("Full-image URL returned HTTP {} ({url})", r.status().as_u16()));
    }
    let ct = r
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !ct.starts_with("image/") {
        return Err(format!("Full-image URL is not an image ({url})"));
    }
    Ok(())
}

// ================================================================= Pixhost

fn pixhost_upload(client: &Client, path: &Path, thumb: u32) -> Result<Uploaded, String> {
    let form = multipart::Form::new()
        .text("content_type", "0")
        .text("max_th_size", thumb.to_string())
        .part("img", file_part(path)?);
    let req = client.post("https://api.pixhost.cc/images").header("Accept", "application/json").multipart(form);
    let (status, body) = send(req, "Pixhost")?;
    let v = ok_json(status, &body, "Pixhost")?;
    let (Some(show), Some(th)) = (s(&v, &["show_url"]), s(&v, &["th_url"])) else {
        return Err(format!("Pixhost response missing show_url/th_url: {}", preview(&body)));
    };
    // Prefer the exact original from the show page; fall back to the thumb→image rewrite.
    let raw = pixhost_direct_url(client, &show)
        .or_else(|_| pixhost_cc_to_to(&th.replace("https://t", "https://img").replace("/thumbs/", "/images/")))?;
    Ok(Uploaded::new(raw, show, Some(th), None))
}

fn pixhost_direct_url(client: &Client, show_url: &str) -> Result<String, String> {
    let (status, body) = send(client.get(show_url), "Pixhost")?;
    if !(200..300).contains(&status) {
        return Err(format!("Pixhost show page returned HTTP {status}"));
    }
    let re = Regex::new(r#"(?is)<script\b[^>]*\btype=["']application/ld\+json["'][^>]*>(.*?)</script\s*>"#).unwrap();
    let json = re.captures(&body).and_then(|c| c.get(1)).ok_or("Pixhost show page has no original image URL")?.as_str();
    let v: Value = serde_json::from_str(json.trim()).map_err(|e| format!("Pixhost JSON-LD unreadable: {e}"))?;
    let content = s(&v, &["contentUrl"]).ok_or("Pixhost show page has no contentUrl")?;
    pixhost_cc_to_to(&content)
}

fn pixhost_cc_to_to(content: &str) -> Result<String, String> {
    let mut u = Url::parse(content).map_err(|e| format!("Bad Pixhost URL: {e}"))?;
    if let Some(host) = u.host_str().map(str::to_string) {
        const SUFFIX: &str = ".pixhost.cc";
        if host.to_ascii_lowercase().ends_with(SUFFIX) {
            let new_host = format!("{}.pixhost.to", &host[..host.len() - SUFFIX.len()]);
            u.set_host(Some(&new_host)).map_err(|e| e.to_string())?;
        }
    }
    Ok(u.to_string())
}

// ================================================================= Lostimg / Catbox / PTPimg

/// Lostimg API: multipart `file[]`, optional `expiration`; rate limited (HTTP 429 with
/// Retry-After), so wait and retry a couple of times before giving up.
fn lostimg_upload(client: &Client, path: &Path, key: &str, expiration: &str) -> Result<Uploaded, String> {
    let mut attempt = 0;
    let (status, body) = loop {
        let mut form = multipart::Form::new().part("file[]", file_part(path)?);
        if !expiration.is_empty() && expiration != "never" {
            form = form.text("expiration", expiration.to_string());
        }
        let resp = client
            .post("https://lostimg.cc/api/v1/images")
            .header("Accept", "application/json")
            .bearer_auth(key)
            .multipart(form)
            .send()
            .map_err(|e| format!("Lostimg request failed: {e}"))?;
        let status = resp.status().as_u16();
        if status == 429 && attempt < 2 {
            let wait = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok())
                .unwrap_or(10)
                .clamp(1, 60);
            attempt += 1;
            std::thread::sleep(Duration::from_secs(wait));
            continue;
        }
        let body = resp.text().map_err(|e| format!("Lostimg response unreadable: {e}"))?;
        break (status, body);
    };
    if status == 429 {
        return Err("Lostimg rate limit reached — try again in a minute".into());
    }
    let v = ok_json(status, &body, "Lostimg")?;
    if let Some(url) = s(&v, &["url"]) {
        return Ok(Uploaded::same(url));
    }
    if let Some(url) = v.get("urls").and_then(Value::as_array).and_then(|a| a.first()).and_then(Value::as_str) {
        return Ok(Uploaded::same(url.to_string()));
    }
    Err(error_message(&v).map(|e| format!("Lostimg error: {e}")).unwrap_or_else(|| format!("Lostimg response had no url: {}", preview(&body))))
}

fn catbox_upload(client: &Client, path: &Path, userhash: &str) -> Result<Uploaded, String> {
    let mut form = multipart::Form::new().text("reqtype", "fileupload");
    if !userhash.is_empty() {
        form = form.text("userhash", userhash.to_string());
    }
    let form = form.part("fileToUpload", file_part(path)?);
    let (status, body) = send(client.post("https://catbox.moe/user/api.php").multipart(form), "Catbox")?;
    let url = body.trim().to_string();
    let valid = Url::parse(&url).map(|u| u.scheme() == "https" && u.host_str() == Some("files.catbox.moe")).unwrap_or(false);
    if status != 200 || !valid {
        return Err(format!("Catbox upload failed (HTTP {status}): {}", preview(&body)));
    }
    Ok(Uploaded::same(url))
}

fn ptpimg_upload(client: &Client, path: &Path, key: &str) -> Result<Uploaded, String> {
    let form = multipart::Form::new()
        .text("format", "json")
        .text("api_key", key.to_string())
        .part("file-upload[0]", file_part(path)?);
    let req = client.post("https://ptpimg.me/upload.php").header("Referer", "https://ptpimg.me/index.php").multipart(form);
    let (status, body) = send(req, "PTPimg")?;
    let v = ok_json(status, &body, "PTPimg")?;
    let first = v.as_array().and_then(|a| a.first()).ok_or_else(|| format!("PTPimg: unexpected response {}", preview(&body)))?;
    let code = first.get("code").map(|c| c.as_str().map(str::to_string).unwrap_or_else(|| c.to_string()));
    let ext = s(first, &["ext"]);
    match (code, ext) {
        (Some(code), Some(ext)) => Ok(Uploaded::same(format!("https://ptpimg.me/{code}.{ext}"))),
        _ => Err(format!("PTPimg: response missing code/ext: {}", preview(&body))),
    }
}

// ================================================================= Chevereto family

/// Chevereto (v1 API) / ImgBB style JSON → URLs. Handles both `image{…}` and `data{…}` shapes.
fn parse_chevereto(v: &Value, host: &str) -> Result<Uploaded, String> {
    let obj = v
        .get("image")
        .filter(|o| o.is_object())
        .or_else(|| v.get("data").filter(|o| o.is_object()))
        .ok_or_else(|| error_message(v).map(|e| format!("{host}: {e}")).unwrap_or_else(|| format!("{host}: response had no image data")))?;
    let raw = s(obj, &["image", "url"]).or_else(|| s(obj, &["url"])).ok_or_else(|| format!("{host}: response had no image URL"))?;
    let viewer = s(obj, &["url_viewer"]).unwrap_or_else(|| raw.clone());
    Ok(Uploaded::new(raw, viewer, s(obj, &["thumb", "url"]), s(obj, &["medium", "url"])))
}

fn chevereto_reply(status: u16, body: &str, host: &str) -> Result<Uploaded, String> {
    let v = ok_json(status, body, host)?;
    if let Some(code) = v.get("status_code").and_then(Value::as_u64) {
        if code != 200 {
            return Err(format!("{host}: {}", error_message(&v).unwrap_or_else(|| format!("status {code}"))));
        }
    }
    if v.get("success").and_then(Value::as_bool) == Some(false) {
        return Err(format!("{host}: {}", error_message(&v).unwrap_or_else(|| "upload rejected".into())));
    }
    parse_chevereto(&v, host)
}

/// ImgBB / Dalexni: urlencoded `key` + base64 `image`.
fn imgbb_style(client: &Client, path: &Path, url: &str, key: &str, host: &str) -> Result<Uploaded, String> {
    let image = b64_file(path)?;
    let (status, body) = send(client.post(url).form(&[("key", key), ("image", image.as_str())]), host)?;
    chevereto_reply(status, &body, host)
}

/// X-API-Key header + multipart `source` file.
fn chevereto_multipart(client: &Client, path: &Path, url: &str, key: &str, json_format: bool, host: &str) -> Result<Uploaded, String> {
    let mut form = multipart::Form::new();
    if json_format {
        form = form.text("format", "json");
    }
    let form = form.part("source", file_part(path)?);
    let (status, body) = send(client.post(url).header("X-API-Key", key).multipart(form), host)?;
    chevereto_reply(status, &body, host)
}

/// X-API-Key header + urlencoded base64 image in `field`.
fn chevereto_b64(client: &Client, path: &Path, url: &str, key: &str, field: &str, host: &str) -> Result<Uploaded, String> {
    let image = b64_file(path)?;
    let (status, body) = send(client.post(url).header("X-API-Key", key).form(&[(field, image.as_str())]), host)?;
    chevereto_reply(status, &body, host)
}

fn thrimg_upload(client: &Client, path: &Path, key: &str) -> Result<Uploaded, String> {
    let form = multipart::Form::new().text("key", key.to_string()).part("source", file_part(path)?);
    let (status, body) = send(client.post("https://slike.torrenthr.org/api/1/upload").multipart(form), "THR img")?;
    chevereto_reply(status, &body, "THR img")
}

// ================================================================= Other APIs

fn seedpool_upload(client: &Client, path: &Path, key: &str) -> Result<Uploaded, String> {
    let form = multipart::Form::new().part("files[]", file_part(path)?);
    let (status, body) = send(client.post("https://i.seedpool.org/upload").bearer_auth(key).multipart(form), "Seedpool CDN")?;
    let v = ok_json(status, &body, "Seedpool CDN")?;
    let f = v.get("files").and_then(Value::as_array).and_then(|a| a.first()).ok_or("Seedpool CDN returned no files")?;
    let raw = s(f, &["url"]).ok_or("Seedpool CDN response had no url")?;
    let small = s(f, &["thumbnail_url"]).or_else(|| s(f, &["variants", "thumb"]));
    Ok(Uploaded::new(raw.clone(), raw, small, s(f, &["variants", "medium"])))
}

fn samaritano_upload(client: &Client, path: &Path, key: &str) -> Result<Uploaded, String> {
    let form = multipart::Form::new().part("file", file_part(path)?);
    let req = client.post("https://img.samaritano.cc/api/v1/sharex/upload").bearer_auth(key).multipart(form);
    let (status, body) = send(req, "Samaritano")?;
    let v = ok_json(status, &body, "Samaritano")?;
    let raw = s(&v, &["url"]).ok_or("Samaritano response had no url")?;
    Ok(Uploaded::new(raw.clone(), raw, s(&v, &["thumbnail_url"]), None))
}

/// Zipline (and Zipline-based MidnightScene / BiOMA): raw Authorization header, multipart `file`.
fn zipline_upload(client: &Client, path: &Path, url: &str, key: &str, host: &str) -> Result<Uploaded, String> {
    let form = multipart::Form::new().part("file", file_part(path)?);
    let (status, body) = send(client.post(url).header("Authorization", key).multipart(form), host)?;
    let v = ok_json(status, &body, host)?;
    let first = v.get("files").and_then(Value::as_array).and_then(|a| a.first()).ok_or_else(|| format!("{host} returned no files"))?;
    let url = first
        .as_str()
        .map(str::to_string)
        .or_else(|| s(first, &["url"]))
        .ok_or_else(|| format!("{host} returned no URL"))?;
    let raw = url.replace("/u/", "/r/");
    Ok(Uploaded { viewer: url, ..Uploaded::same(raw) })
}

fn sharex_upload(client: &Client, path: &Path, url: &str, key: &str) -> Result<Uploaded, String> {
    let form = multipart::Form::new().text("title", "Screenly screenshot").part("file", file_part(path)?);
    let (status, body) = send(client.post(url).header("Authorization", key).multipart(form), "ShareX")?;
    let v = ok_json(status, &body, "ShareX")?;
    let link = s(&v, &["data", "link"]).or_else(|| s(&v, &["link"])).or_else(|| s(&v, &["url"]));
    match link {
        Some(l) => Ok(Uploaded::same(l)),
        None => Err(format!(
            "ShareX: {}",
            s(&v, &["message"]).or_else(|| error_message(&v)).unwrap_or_else(|| "response had no link".into())
        )),
    }
}

fn hdb_upload(client: &Client, path: &Path, user: &str, passkey: &str) -> Result<Uploaded, String> {
    let gallery = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| crate::config::APP_NAME.into());
    let form = multipart::Form::new()
        .text("username", user.to_string())
        .text("passkey", passkey.to_string())
        .text("galleryoption", "1")
        .text("galleryname", gallery)
        .text("thumbsize", "w300")
        .part("images_files[0]", file_part(path)?);
    let (status, body) = send(client.post("https://img.hdbits.org/upload_api.php").multipart(form), "HDBits img")?;
    if status != 200 {
        return Err(format!("HDBits img HTTP {status}: {}", preview(&body)));
    }
    parse_hdb(&body).ok_or_else(|| format!("HDBits img did not return BBCode: {}", preview(&body)))
}

fn parse_hdb(body: &str) -> Option<Uploaded> {
    let caps = Regex::new(r"\[url=([^\]]+)\]\[img\]([^\[]+)\[/img\]\[/url\]").unwrap().captures(body)?;
    let thumb = caps[2].trim().to_string();
    let raw = thumb.replacen("://t.hdbits.org/", "://img.hdbits.org/", 1);
    Some(Uploaded::new(raw, caps[1].trim().to_string(), Some(thumb), None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imgbox_thumb_to_direct() {
        assert_eq!(
            imgbox_direct_url("https://thumbs2.imgbox.com/ab/cd/XyZ_t.png").unwrap(),
            "https://images2.imgbox.com/ab/cd/XyZ_o.png"
        );
    }

    #[test]
    fn pixhost_cc_rewritten() {
        assert_eq!(
            pixhost_cc_to_to("https://img100.pixhost.cc/images/1/a.png").unwrap(),
            "https://img100.pixhost.to/images/1/a.png"
        );
    }

    #[test]
    fn nested_json_lookup() {
        let v: Value = serde_json::from_str(r#"{"files":[{"thumbnail_url":"//t.example/x_t.jpg"}]}"#).unwrap();
        assert_eq!(find_json_str(&v, "thumbnail_url").as_deref(), Some("//t.example/x_t.jpg"));
    }

    #[test]
    fn fallback_value_unescapes() {
        let body = r#"weird {"thumbnail_url": "https:\/\/a.b\/c_t.png"}"#;
        assert_eq!(find_response_value(body, "thumbnail_url").as_deref(), Some("https://a.b/c_t.png"));
    }

    #[test]
    fn chevereto_image_shape() {
        let v: Value = serde_json::from_str(
            r#"{"status_code":200,"image":{"url":"https://h/i.png","url_viewer":"https://h/v","medium":{"url":"https://h/i.md.png"}}}"#,
        )
        .unwrap();
        let mut u = parse_chevereto(&v, "X").unwrap();
        assert_eq!((u.raw.as_str(), u.viewer.as_str()), ("https://h/i.png", "https://h/v"));
        assert_eq!(u.thumb, "https://h/i.md.png");
        u.choose(ThumbMode::Small); // no small thumb in this response → falls back to medium
        assert_eq!(u.thumb, "https://h/i.md.png");
        u.choose(ThumbMode::Full);
        assert_eq!(u.thumb, "https://h/i.png");
    }

    #[test]
    fn imgbb_data_shape() {
        let v: Value = serde_json::from_str(
            r#"{"success":true,"data":{"url_viewer":"https://ibb.co/x","url":"https://i.ibb.co/x/a.png","image":{"url":"https://i.ibb.co/x/a.png"},"thumb":{"url":"https://i.ibb.co/t/a.png"}}}"#,
        )
        .unwrap();
        let mut u = parse_chevereto(&v, "ImgBB").unwrap();
        assert_eq!(u.raw, "https://i.ibb.co/x/a.png");
        u.choose(ThumbMode::Small);
        assert_eq!(u.thumb, "https://i.ibb.co/t/a.png");
        assert_eq!(u.viewer, "https://ibb.co/x");
    }

    #[test]
    fn hdb_bbcode_parsed() {
        let u = parse_hdb("ok [url=https://img.hdbits.org/abc][img]https://t.hdbits.org/abc.jpg[/img][/url]").unwrap();
        assert_eq!(u.raw, "https://img.hdbits.org/abc.jpg");
        assert_eq!(u.viewer, "https://img.hdbits.org/abc");
    }

    #[test]
    fn thumbnail_resized_never_upscaled() {
        let dir = std::env::temp_dir().join("screenly-thumb-test");
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("big.png");
        image::RgbImage::from_pixel(1000, 500, image::Rgb([200, 50, 50])).save(&src).unwrap();
        let t = make_thumbnail(&src, 350).unwrap();
        assert_eq!(image::image_dimensions(&t).unwrap(), (350, 175));
        let t2 = make_thumbnail(&src, 2000).unwrap();
        assert_eq!(image::image_dimensions(&t2).unwrap(), (1000, 500));
    }

    /// Live check against imgbox.com (no account): `cargo test -- --ignored imgbox`.
    #[test]
    #[ignore]
    fn imgbox_live_pages_and_anonymous_token() {
        let c = new_client().unwrap();
        let login = imgbox_page(&c, "https://imgbox.com/login").unwrap();
        assert!(imgbox_csrf(&login).is_some(), "login form token");
        let t = imgbox_anonymous(&c).unwrap();
        assert_ne!(t.token_id, "null");
    }

    #[test]
    fn bbcode_styles() {
        let u = Uploaded { thumb: "T".into(), raw: "R".into(), viewer: "V".into(), small: None, medium: None };
        assert_eq!(build_bbcode(BbStyle::ThumbToFull, Some(HostId::Imgbox), &u), "[URL=R][IMG]T[/IMG][/URL]");
        assert_eq!(build_bbcode(BbStyle::ThumbToFull, Some(HostId::Pixhost), &u), "[url=R][img]T[/img][/url]");
        assert_eq!(build_bbcode(BbStyle::ThumbToViewer, None, &u), "[url=V][img]T[/img][/url]");
        assert_eq!(build_bbcode(BbStyle::FullImage, None, &u), "[img]R[/img]");
        assert_eq!(build_bbcode(BbStyle::ThumbToFull, None, &Uploaded::same("R".into())), "[img]R[/img]");
    }
}
