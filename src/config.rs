//! Persistent settings: per-host auth (login / API key / anonymous), screenshot options
//! and upload defaults. Stored as JSON in the user's config dir — never hard-coded.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuthMethod {
    Anonymous,
    Login,
    ApiKey,
}

impl AuthMethod {
    pub const ALL: [AuthMethod; 3] = [AuthMethod::Anonymous, AuthMethod::Login, AuthMethod::ApiKey];

    pub fn label(self) -> &'static str {
        match self {
            AuthMethod::Anonymous => "Anonymous",
            AuthMethod::Login => "Account login",
            AuthMethod::ApiKey => "API key",
        }
    }
}

/// Display name; also the settings / temp folder name.
pub const APP_NAME: &str = "Screenly";

/// Where the BBCode thumbnail comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThumbMode {
    /// Host renders a thumbnail at the width we request (Imgbox, Pixhost).
    Native,
    /// Host's own small thumbnail (fixed size).
    Small,
    /// Host's own medium preview (fixed size).
    Medium,
    /// No thumbnail: embed the full image.
    Full,
    /// We resize locally and upload the thumbnail as a second image.
    Custom,
}

impl ThumbMode {
    pub fn label(self) -> &'static str {
        match self {
            ThumbMode::Native => "Host thumbnail",
            ThumbMode::Small => "Small",
            ThumbMode::Medium => "Medium",
            ThumbMode::Full => "Full image",
            ThumbMode::Custom => "Custom size",
        }
    }

    pub fn uses_width(self) -> bool {
        matches!(self, ThumbMode::Native | ThumbMode::Custom)
    }
}

use ThumbMode::{Custom as T_CUSTOM, Full as T_FULL, Medium as T_MED, Native as T_NATIVE, Small as T_SMALL};
const CHEVERETO_THUMBS: &[ThumbMode] = &[T_MED, T_SMALL, T_FULL, T_CUSTOM];

/// Static description of an image host.
pub struct HostInfo {
    pub key: &'static str,
    pub name: &'static str,
    pub website: &'static str,
    pub description: &'static str,
    /// Supported auth methods; the first is the default.
    pub auth: &'static [AuthMethod],
    /// Label for the API key field (e.g. "Userhash", "Token").
    pub key_label: &'static str,
    /// Label for the password field when using Login (e.g. "Passkey").
    pub secret_label: &'static str,
    /// Host needs a user-supplied upload endpoint URL. Non-empty default = pre-filled.
    pub needs_url: bool,
    pub default_url: &'static str,
    /// Thumbnail sources this host supports; the first is the default.
    pub thumbs: &'static [ThumbMode],
    /// Maximum accepted file size, if the host documents one.
    pub max_bytes: Option<u64>,
    /// Host only accepts PNG / JPG / GIF.
    pub classic_formats_only: bool,
}

macro_rules! hosts {
    ($($id:ident => $info:expr),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum HostId { $($id),* }
        impl HostId {
            pub const ALL: &'static [HostId] = &[$(HostId::$id),*];
            pub fn info(self) -> &'static HostInfo {
                match self { $(HostId::$id => { static I: HostInfo = $info; &I }),* }
            }
        }
    };
}

const MB: u64 = 1_000_000;
use AuthMethod::{Anonymous as ANON, ApiKey as KEY, Login as LOGIN};

const fn host(key: &'static str, name: &'static str, website: &'static str, description: &'static str, auth: &'static [AuthMethod]) -> HostInfo {
    HostInfo {
        key,
        name,
        website,
        description,
        auth,
        key_label: "API key",
        secret_label: "Password",
        needs_url: false,
        default_url: "",
        thumbs: &[T_FULL, T_CUSTOM],
        max_bytes: None,
        classic_formats_only: false,
    }
}

hosts! {
    Imgbox => HostInfo { thumbs: &[T_NATIVE, T_CUSTOM, T_FULL], max_bytes: Some(10 * MB), classic_formats_only: true,
        ..host("imgbox", "Imgbox", "https://imgbox.com",
            "Account login uploads into your gallery; anonymous mode needs no account. Thumbnail links to the full image. PNG/JPG/GIF up to 10 MB.",
            &[LOGIN, ANON]) },
    Pixhost => HostInfo { thumbs: &[T_NATIVE, T_CUSTOM, T_FULL], max_bytes: Some(10 * MB), classic_formats_only: true,
        ..host("pixhost", "Pixhost", "https://pixhost.to",
            "Public API, no account needed. Thumbnail links to the full image. PNG/JPG/GIF up to 10 MB.", &[ANON]) },
    Catbox => HostInfo { key_label: "Userhash", max_bytes: Some(200 * MB),
        ..host("catbox", "Catbox", "https://catbox.moe",
            "Anonymous file host (200 MB). Add your userhash to keep uploads tied to your account.", &[ANON, KEY]) },
    Lostimg => HostInfo { max_bytes: Some(20 * MB),
        ..host("lostimg", "Lostimg", "https://lostimg.cc",
            "Full-size originals with a personal API key (Lostimg → Settings). JPEG, PNG, GIF, WebP up to 20 MB. No host thumbnails — use Custom size for one.", &[KEY]) },
    ImgBB => HostInfo { max_bytes: Some(32 * MB), thumbs: CHEVERETO_THUMBS,
        ..host("imgbb", "ImgBB", "https://imgbb.com", "Free API key from api.imgbb.com. Up to 32 MB per image.", &[KEY]) },
    PtpImg => host("ptpimg", "PTPimg", "https://ptpimg.me", "PTP's image host. API key from your ptpimg account page.", &[KEY]),
    PtScreens => HostInfo { thumbs: CHEVERETO_THUMBS,
        ..host("ptscreens", "PTScreens", "https://ptscreens.com", "Chevereto host for screenshots. API key from your account settings.", &[KEY]) },
    OnlyImage => HostInfo { thumbs: CHEVERETO_THUMBS,
        ..host("onlyimage", "OnlyImage", "https://onlyimage.org", "Chevereto host. API key from your account settings.", &[KEY]) },
    Lensdump => HostInfo { thumbs: CHEVERETO_THUMBS,
        ..host("lensdump", "Lensdump", "https://lensdump.com", "Chevereto host. API key from your account settings.", &[KEY]) },
    Dalexni => HostInfo { thumbs: CHEVERETO_THUMBS,
        ..host("dalexni", "Dalexni", "https://dalexni.com", "ImgBB-compatible host. API key required.", &[KEY]) },
    Utppm => HostInfo { thumbs: CHEVERETO_THUMBS,
        ..host("utppm", "UTPPM", "https://utp.pm", "UTP's Chevereto image host. API key required.", &[KEY]) },
    PassTheImage => HostInfo { thumbs: CHEVERETO_THUMBS,
        ..host("passtheimage", "PassTheImage", "https://passtheima.ge", "Chevereto host. API key required.", &[KEY]) },
    Reelflix => HostInfo { thumbs: CHEVERETO_THUMBS,
        ..host("reelflix", "Reelflix", "https://img.reelflix.cc", "Reelflix's Chevereto image host. API key required.", &[KEY]) },
    ThrImg => HostInfo { thumbs: CHEVERETO_THUMBS,
        ..host("thrimg", "THR img", "https://slike.torrenthr.org", "TorrentHR's Chevereto image host. API key required.", &[KEY]) },
    LuminaPix => HostInfo { thumbs: CHEVERETO_THUMBS,
        ..host("luminapix", "LuminaPix", "https://luminapix.eu", "Chevereto 4 host (used by Kufirc). API key required.", &[KEY]) },
    SeedpoolCdn => HostInfo { thumbs: &[T_SMALL, T_MED, T_FULL, T_CUSTOM],
        ..host("seedpool_cdn", "Seedpool CDN", "https://i.seedpool.org", "Seedpool's image CDN. API key required.", &[KEY]) },
    Samaritano => HostInfo { thumbs: &[T_SMALL, T_FULL, T_CUSTOM],
        ..host("samaritano", "Samaritano", "https://img.samaritano.cc", "Samaritano's image host. API key required.", &[KEY]) },
    MidnightScene => host("midnightscene", "MidnightScene", "https://img.midnightscene.cc", "Zipline-based host. API key required.", &[KEY]),
    Bioma => host("bioma", "BiOMA", "https://img.thebioma.space", "Zipline-based host (CapybaraBR). API key required.", &[KEY]),
    Zipline => HostInfo { needs_url: true,
        ..host("zipline", "Zipline", "https://zipline.diced.sh", "Your own self-hosted Zipline server. Upload URL is usually https://your.host/api/upload.", &[KEY]) },
    ShareX => HostInfo { needs_url: true, default_url: "https://img.digitalcore.club/api/upload", key_label: "Token",
        ..host("sharex", "ShareX endpoint", "https://getsharex.com", "Any ShareX-style uploader (defaults to DigitalCore). Needs the endpoint URL and token.", &[KEY]) },
    HdbImg => HostInfo { secret_label: "Passkey", thumbs: &[T_SMALL, T_FULL, T_CUSTOM],
        ..host("hdbimg", "HDBits img", "https://img.hdbits.org", "HDBits image host. Log in with your HDB username and passkey.", &[LOGIN]) },
}

impl HostId {
    pub fn key(self) -> &'static str {
        self.info().key
    }
    pub fn name(self) -> &'static str {
        self.info().name
    }
    pub fn from_key(key: &str) -> Option<HostId> {
        HostId::ALL.iter().copied().find(|h| h.key() == key)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HostSettings {
    pub enabled: bool,
    pub auth: AuthMethod,
    pub username: String,
    pub password: String,
    pub api_key: String,
    pub url: String,
    pub thumbnail_size: u32,
    /// Legacy (v0.3): "upload our own resized copy". Superseded by `thumb_mode`.
    pub custom_thumb: bool,
    /// Chosen thumbnail source; `None` = host default (or Custom if `custom_thumb`).
    pub thumb_mode: Option<ThumbMode>,
    /// Lostimg auto-delete: never, 1h, 1d, 7d, 30d, 90d, 6m, 1y.
    pub expiration: String,
}

/// Lostimg `expiration` values and their labels.
pub const LOSTIMG_EXPIRATIONS: &[(&str, &str)] = &[
    ("never", "Never"),
    ("1h", "1 hour"),
    ("1d", "1 day"),
    ("7d", "7 days"),
    ("30d", "30 days"),
    ("90d", "90 days"),
    ("6m", "6 months"),
    ("1y", "1 year"),
];

impl Default for HostSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            auth: AuthMethod::Anonymous,
            username: String::new(),
            password: String::new(),
            api_key: String::new(),
            url: String::new(),
            thumbnail_size: 350,
            custom_thumb: false,
            thumb_mode: None,
            expiration: "never".into(),
        }
    }
}

impl HostSettings {
    pub fn for_host(id: HostId) -> Self {
        let info = id.info();
        Self { auth: info.auth[0], url: info.default_url.to_string(), ..Default::default() }
    }
}

/// What the Upload page sends files to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UploadTarget {
    Host(HostId),
    /// Thumbnail on Pixhost, full-size original on Lostimg.
    PixhostLostimg,
}

impl UploadTarget {
    pub fn all() -> Vec<UploadTarget> {
        let mut v: Vec<UploadTarget> = HostId::ALL.iter().map(|h| UploadTarget::Host(*h)).collect();
        v.insert(4, UploadTarget::PixhostLostimg);
        v
    }

    pub fn key(self) -> String {
        match self {
            UploadTarget::Host(h) => h.key().to_string(),
            UploadTarget::PixhostLostimg => "pixhost+lostimg".into(),
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "pixhost+lostimg" => Some(UploadTarget::PixhostLostimg),
            k => HostId::from_key(k).map(UploadTarget::Host),
        }
    }

    pub fn label(self) -> String {
        match self {
            UploadTarget::Host(h) => h.name().to_string(),
            UploadTarget::PixhostLostimg => "Pixhost + Lostimg".into(),
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            UploadTarget::Host(h) => h.info().description,
            UploadTarget::PixhostLostimg => "Thumbnail on Pixhost, full-size original on Lostimg. BBCode: thumbnail linking to the original.",
        }
    }

    pub fn hosts(self) -> Vec<HostId> {
        match self {
            UploadTarget::Host(h) => vec![h],
            UploadTarget::PixhostLostimg => vec![HostId::Pixhost, HostId::Lostimg],
        }
    }

    /// Smallest documented size limit across the hosts involved.
    pub fn max_bytes(self) -> Option<u64> {
        self.hosts().iter().filter_map(|h| h.info().max_bytes).min()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Separator {
    Space,
    Newline,
}

impl Separator {
    pub fn as_str(self) -> &'static str {
        match self {
            Separator::Space => " ",
            Separator::Newline => "\n",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BbStyle {
    /// [url=full][img]thumb[/img][/url] (full image only when the host has no thumbnail)
    ThumbToFull,
    /// [url=viewer page][img]thumb[/img][/url]
    ThumbToViewer,
    /// [img]full[/img]
    FullImage,
}

impl BbStyle {
    pub const ALL: [BbStyle; 3] = [BbStyle::ThumbToFull, BbStyle::ThumbToViewer, BbStyle::FullImage];
    pub fn label(self) -> &'static str {
        match self {
            BbStyle::ThumbToFull => "Thumbnail → full image",
            BbStyle::ThumbToViewer => "Thumbnail → viewer page",
            BbStyle::FullImage => "Full image only",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenSettings {
    pub count: u32,
    pub tonemap: bool,
    pub overlay: bool,
    pub compression: u32,
    pub algorithm: String,
    pub desat: f32,
    pub concurrency: u32,
    pub output_dir: String,
    pub ffmpeg_path: String,
    pub ffprobe_path: String,
}

impl Default for ScreenSettings {
    fn default() -> Self {
        Self {
            count: 4,
            tonemap: true,
            overlay: false,
            compression: 6,
            algorithm: "mobius".into(),
            desat: 10.0,
            concurrency: 2,
            output_dir: String::new(),
            ffmpeg_path: String::new(),
            ffprobe_path: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub hosts: BTreeMap<String, HostSettings>,
    pub target: String,
    pub auto_copy: bool,
    pub bbcode_separator: Separator,
    pub bbcode_style: BbStyle,
    pub parallel_uploads: u32,
    pub screens: ScreenSettings,
    /// Sidebar "Ready hosts" list expanded.
    pub sidebar_hosts_open: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let mut s = Self {
            hosts: BTreeMap::new(),
            target: HostId::Imgbox.key().into(),
            auto_copy: true,
            bbcode_separator: Separator::Space,
            bbcode_style: BbStyle::ThumbToFull,
            parallel_uploads: 3,
            screens: ScreenSettings::default(),
            sidebar_hosts_open: false,
        };
        s.fill_missing_hosts();
        s
    }
}

static FALLBACK_HOST: LazyLock<HostSettings> = LazyLock::new(HostSettings::default);

impl Settings {
    /// `%APPDATA%\Screenly\config\settings.json`, or the file named by the
    /// `SCREENLY_SETTINGS` environment variable (portable / separate profiles).
    pub fn path() -> PathBuf {
        if let Some(p) = std::env::var_os("SCREENLY_SETTINGS").filter(|p| !p.is_empty()) {
            return PathBuf::from(p);
        }
        directories::ProjectDirs::from("", "", APP_NAME)
            .map(|d| d.config_dir().join("settings.json"))
            .unwrap_or_else(|| PathBuf::from("screenly-settings.json"))
    }

    /// Settings saved by the app under its previous name (ImgHostX).
    fn legacy_path() -> Option<PathBuf> {
        directories::ProjectDirs::from("", "", "ImgHostX").map(|d| d.config_dir().join("settings.json"))
    }

    pub fn load() -> Self {
        let path = Self::path();
        if !path.exists() && std::env::var_os("SCREENLY_SETTINGS").is_none() {
            if let Some(old) = Self::legacy_path().filter(|p| p.is_file()) {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::copy(old, &path);
            }
        }
        let Some(mut v) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        else {
            return Self::default();
        };
        migrate_v1(&mut v);
        let mut s: Settings = serde_json::from_value(v).unwrap_or_default();
        s.fill_missing_hosts();
        s
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Could not create config folder: {e}"))?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&path, json).map_err(|e| format!("Could not save settings: {e}"))
    }

    fn fill_missing_hosts(&mut self) {
        for id in HostId::ALL {
            self.hosts.entry(id.key().to_string()).or_insert_with(|| HostSettings::for_host(*id));
        }
    }

    pub fn host(&self, id: HostId) -> &HostSettings {
        self.hosts.get(id.key()).unwrap_or(&FALLBACK_HOST)
    }

    pub fn host_mut(&mut self, id: HostId) -> &mut HostSettings {
        self.hosts.entry(id.key().to_string()).or_insert_with(|| HostSettings::for_host(id))
    }

    pub fn target(&self) -> UploadTarget {
        UploadTarget::from_key(&self.target).unwrap_or(UploadTarget::Host(HostId::Imgbox))
    }

    /// The selected auth method, falling back to the host's default if unsupported.
    pub fn auth(&self, id: HostId) -> AuthMethod {
        let chosen = self.host(id).auth;
        let supported = id.info().auth;
        if supported.contains(&chosen) {
            chosen
        } else {
            supported[0]
        }
    }

    /// Effective thumbnail source for a host (always one the host supports).
    pub fn thumb_mode(&self, id: HostId) -> ThumbMode {
        let h = self.host(id);
        let supported = id.info().thumbs;
        let wanted = h.thumb_mode.or(if h.custom_thumb { Some(ThumbMode::Custom) } else { None });
        wanted.filter(|m| supported.contains(m)).unwrap_or(supported[0])
    }

    /// API key for a host; Lostimg also reads the LOSTIMG_API_KEY env var.
    pub fn api_key(&self, id: HostId) -> String {
        let key = self.host(id).api_key.trim().to_string();
        if key.is_empty() && id == HostId::Lostimg {
            return std::env::var("LOSTIMG_API_KEY").unwrap_or_default().trim().to_string();
        }
        key
    }

    pub fn endpoint(&self, id: HostId) -> String {
        let url = self.host(id).url.trim();
        if url.is_empty() {
            id.info().default_url.to_string()
        } else {
            url.to_string()
        }
    }

    pub fn host_ready(&self, id: HostId) -> Result<(), String> {
        let h = self.host(id);
        let info = id.info();
        if !h.enabled {
            return Err(format!("{} is disabled", info.name));
        }
        if info.needs_url && self.endpoint(id).is_empty() {
            return Err(format!("{} upload URL not set", info.name));
        }
        match self.auth(id) {
            AuthMethod::Anonymous => Ok(()),
            AuthMethod::Login if h.username.trim().is_empty() || h.password.trim().is_empty() => {
                Err(format!("{} login not set", info.name))
            }
            AuthMethod::Login => Ok(()),
            AuthMethod::ApiKey if self.api_key(id).is_empty() => {
                Err(format!("{} {} not set", info.name, info.key_label.to_lowercase()))
            }
            AuthMethod::ApiKey => Ok(()),
        }
    }

    pub fn target_ready(&self, target: UploadTarget) -> Result<(), String> {
        target.hosts().iter().try_for_each(|h| self.host_ready(*h))
    }
}

/// v0.1 stored `imgbox` / `pixhost` / `lostimg` at the top level and `default_target` as an enum.
fn migrate_v1(v: &mut Value) {
    let Some(obj) = v.as_object_mut() else { return };
    if obj.contains_key("hosts") {
        return;
    }
    let mut hosts = serde_json::Map::new();
    for key in ["imgbox", "pixhost", "lostimg"] {
        if let Some(h) = obj.remove(key) {
            hosts.insert(key.to_string(), h);
        }
    }
    obj.insert("hosts".into(), Value::Object(hosts));
    if let Some(Value::String(t)) = obj.remove("default_target") {
        let target = match t.as_str() {
            "Pixhost" => "pixhost",
            "Lostimg" => "lostimg",
            "PixhostLostimg" => "pixhost+lostimg",
            _ => "imgbox",
        };
        obj.insert("target".into(), Value::String(target.into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_keys_unique_and_roundtrip() {
        for h in HostId::ALL {
            assert_eq!(HostId::from_key(h.key()), Some(*h));
        }
        let t = UploadTarget::PixhostLostimg;
        assert_eq!(UploadTarget::from_key(&t.key()), Some(t));
    }

    #[test]
    fn migrates_v1_settings() {
        let mut v: Value = serde_json::from_str(
            r#"{"imgbox":{"enabled":true,"auth":"Login","username":"u","password":"p","api_key":"","thumbnail_size":300},
                "pixhost":{},"lostimg":{"api_key":"k"},"default_target":"PixhostLostimg","auto_copy":false,"bbcode_separator":"Newline"}"#,
        )
        .unwrap();
        migrate_v1(&mut v);
        let mut s: Settings = serde_json::from_value(v).unwrap();
        s.fill_missing_hosts();
        assert_eq!(s.target(), UploadTarget::PixhostLostimg);
        assert_eq!(s.host(HostId::Imgbox).username, "u");
        assert_eq!(s.host(HostId::Imgbox).thumbnail_size, 300);
        assert_eq!(s.api_key(HostId::Lostimg), "k");
        assert!(!s.auto_copy);
        assert_eq!(s.hosts.len(), HostId::ALL.len());
    }
}
