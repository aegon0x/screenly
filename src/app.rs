//! Main window: sidebar navigation, Upload page (images and video screenshots) and Settings.

use crate::config::{AuthMethod, BbStyle, HostId, Separator, Settings, ThumbMode, UploadTarget};
use crate::hosts::{self, UploadOutput, Uploader};
use crate::screens::{self, CaptureOpts, Shot, VideoInfo};
use crate::theme::{self, ACCENT, BORDER, CARD, CARD_HOVER, DANGER, MUTED, SIDEBAR, SUCCESS, TEXT, WARN};
use eframe::egui::{self, Align, Align2, Color32, FontId, Layout, Margin, RichText, Sense, Stroke, Ui, Vec2};
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Upload,
    Settings,
}

enum FileStatus {
    Pending,
    Uploading,
    Done(UploadOutput),
    Failed(String),
}

struct FileItem {
    path: PathBuf,
    size: u64,
    status: FileStatus,
}

enum TestState {
    Running,
    Done(Result<String, String>),
}

enum ShotSlot {
    Pending(f64),
    Working(f64),
    Done { shot: Shot, texture: Option<egui::TextureHandle> },
    Failed(f64, String),
}

/// Upload messages carry the upload run id, so results of a cancelled run are ignored.
enum Msg {
    Status(u64, String),
    Started(u64, usize),
    Finished(u64, usize, Result<UploadOutput, String>),
    AllDone(u64),
    Fatal(u64, String),
    Test(HostId, Result<String, String>),
    Probed(PathBuf, Result<VideoInfo, String>),
    ShotStarted(u64, usize),
    ShotDone(u64, usize, Result<Shot, String>),
    ShotsFinished(u64),
}

pub struct App {
    page: Page,
    settings: Settings,
    saved: Settings,
    save_error: Option<String>,
    // Upload
    files: Vec<FileItem>,
    uploading: bool,
    started: Option<Instant>,
    elapsed: Option<Duration>,
    status: String,
    upload_run: u64,
    cancel: Option<Arc<AtomicBool>>,
    // Settings
    selected_host: HostId,
    host_filter: String,
    show_secret: bool,
    tests: Vec<Option<TestState>>,
    // Screenshots
    video: Option<PathBuf>,
    video_info: Option<Result<VideoInfo, String>>,
    probing: bool,
    slots: Vec<ShotSlot>,
    capturing: bool,
    shot_gen: u64,
    shots_dir: Option<PathBuf>,
    auto_capture: bool,
    /// Screenshots this session wrote to the temp folder (deleted automatically).
    temp_shots: HashSet<PathBuf>,
    /// Screenshot files of the open video (selected or not).
    frames: HashSet<PathBuf>,
    // Misc
    logo: Option<egui::TextureHandle>,
    toast: Option<(String, Instant)>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);
        let settings = Settings::load();
        // Temp screenshots left by a crash / killed app in an earlier session.
        std::thread::spawn(|| screens::purge_stale_temp(Duration::from_secs(6 * 3600)));
        let (tx, rx) = channel();
        let mut app = Self {
            page: Page::Upload,
            saved: settings.clone(),
            settings,
            save_error: None,
            files: Vec::new(),
            uploading: false,
            started: None,
            elapsed: None,
            status: String::new(),
            upload_run: 0,
            cancel: None,
            selected_host: HostId::Imgbox,
            host_filter: String::new(),
            show_secret: false,
            tests: HostId::ALL.iter().map(|_| None).collect(),
            video: None,
            video_info: None,
            probing: false,
            slots: Vec::new(),
            capturing: false,
            shot_gen: 0,
            shots_dir: None,
            auto_capture: false,
            temp_shots: HashSet::new(),
            frames: HashSet::new(),
            logo: theme::logo_rgba().map(|([w, h], px)| {
                cc.egui_ctx.load_texture(
                    "logo",
                    egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px),
                    egui::TextureOptions::LINEAR,
                )
            }),
            toast: None,
            tx,
            rx,
        };
        app.open_args(std::env::args_os().skip(1).map(PathBuf::from).collect(), &cc.egui_ctx);
        app
    }

    /// Command line / "Open with": images go to the upload list, a video is opened and
    /// screenshots are taken, `--settings` opens Settings. (`--capture` is accepted for
    /// compatibility; a video is always captured now.)
    fn open_args(&mut self, args: Vec<PathBuf>, ctx: &egui::Context) {
        if args.iter().any(|a| a.as_os_str() == "--settings") {
            self.page = Page::Settings;
        }
        self.add_paths(args.into_iter().filter(|a| a.is_file()).collect(), ctx);
    }

    /// Images go to the upload list; anything else is treated as a video (ffprobe decides).
    fn add_paths(&mut self, paths: Vec<PathBuf>, ctx: &egui::Context) {
        let (images, videos): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| hosts::is_supported_image(p));
        if let Some(v) = videos.first() {
            if videos.len() > 1 {
                self.toast("One video at a time — using the first one");
            }
            self.load_video(v.clone(), ctx);
        }
        if !images.is_empty() {
            self.add_files(images);
        }
        self.page = Page::Upload;
    }

    fn push_file(&mut self, path: PathBuf) {
        if self.files.iter().any(|f| f.path == path) {
            return;
        }
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        self.files.push(FileItem { path, size, status: FileStatus::Pending });
    }

    /// Keep the video's frames in time order (they finish out of order when captured in parallel).
    fn sort_frames(&mut self) {
        let idx: Vec<usize> = self.files.iter().enumerate().filter(|(_, f)| self.frames.contains(&f.path)).map(|(i, _)| i).collect();
        let mut taken: Vec<FileItem> = idx.iter().rev().map(|&i| self.files.remove(i)).collect();
        taken.sort_by(|a, b| a.path.file_name().cmp(&b.path.file_name()));
        for (pos, item) in idx.into_iter().zip(taken) {
            self.files.insert(pos, item);
        }
    }

    /// Close the open video: drop its frames from the list and delete the temp files.
    fn remove_video(&mut self) {
        let frames = std::mem::take(&mut self.frames);
        self.files.retain(|f| !frames.contains(&f.path));
        self.video = None;
        self.video_info = None;
        self.slots.clear();
        self.shots_dir = None;
        self.probing = false;
        self.discard_unqueued_shots();
    }

    /// "Clear all": the upload list and the open video.
    fn clear_all(&mut self) {
        self.remove_video();
        self.clear_files();
    }

    fn cancel_upload(&mut self) {
        if let Some(c) = self.cancel.take() {
            c.store(true, Ordering::SeqCst);
        }
        self.upload_run += 1; // ignore late results of the cancelled run
        self.uploading = false;
        self.elapsed = self.started.map(|s| s.elapsed());
        for f in &mut self.files {
            if matches!(f.status, FileStatus::Uploading) {
                f.status = FileStatus::Pending;
            }
        }
        self.status = "Cancelled".into();
    }

    // ------------------------------------------------------------ helpers

    /// Empty the upload list, deleting any of its temp screenshots.
    fn clear_files(&mut self) {
        for f in std::mem::take(&mut self.files) {
            self.delete_temp_shot(&f.path);
        }
        self.status.clear();
        self.elapsed = None;
    }

    /// Delete a screenshot if it lives in Screenly's temp folder (never the user's files).
    fn delete_temp_shot(&mut self, path: &Path) {
        if screens::is_temp_capture(path) {
            screens::remove_temp_capture(path);
            self.temp_shots.remove(path);
        }
    }

    /// Delete this session's temp screenshots that are not waiting in the upload list.
    fn discard_unqueued_shots(&mut self) {
        let queued: HashSet<PathBuf> = self.files.iter().map(|f| f.path.clone()).collect();
        let unused: Vec<PathBuf> = self.temp_shots.iter().filter(|p| !queued.contains(*p)).cloned().collect();
        for p in unused {
            self.delete_temp_shot(&p);
        }
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn copy(&mut self, ctx: &egui::Context, text: String, what: &str) {
        ctx.output_mut(|o| o.copied_text = text);
        self.toast(format!("{what} copied to clipboard"));
    }

    fn host_index(id: HostId) -> usize {
        HostId::ALL.iter().position(|h| *h == id).unwrap_or(0)
    }

    fn add_files(&mut self, paths: Vec<PathBuf>) {
        let mut skipped = 0;
        let mut added = 0;
        for path in paths {
            if !path.is_file() || !hosts::is_supported_image(&path) {
                skipped += 1;
                continue;
            }
            if self.files.iter().any(|f| f.path == path) {
                continue;
            }
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            self.files.push(FileItem { path, size, status: FileStatus::Pending });
            added += 1;
        }
        if skipped > 0 {
            self.toast(format!("Skipped {skipped} file(s) — only images can be uploaded"));
        } else if added > 0 {
            self.toast(format!("Added {added} image(s)"));
        }
    }

    fn pick_files(&mut self, ctx: &egui::Context) {
        let both: Vec<&str> = hosts::IMAGE_EXTS.iter().chain(screens::VIDEO_EXTS).copied().collect();
        if let Some(paths) = rfd::FileDialog::new()
            .set_title("Select images or a video")
            .add_filter("Images and videos", &both)
            .add_filter("Images", hosts::IMAGE_EXTS)
            .add_filter("Videos", screens::VIDEO_EXTS)
            .add_filter("All files", &["*"])
            .pick_files()
        {
            self.add_paths(paths, ctx);
        }
    }

    fn outputs(&self) -> (String, String) {
        let done: Vec<&UploadOutput> = self
            .files
            .iter()
            .filter_map(|f| match &f.status {
                FileStatus::Done(o) => Some(o),
                _ => None,
            })
            .collect();
        let direct = done.iter().map(|o| o.direct_url.as_str()).collect::<Vec<_>>().join("\n");
        let bbcode = done.iter().map(|o| o.bbcode.as_str()).collect::<Vec<_>>().join(self.bbcode_separator());
        (direct, bbcode)
    }

    /// New line automatically when the thumbnails are wider than 350 px (they won't
    /// fit side by side on most forums); otherwise the user's chosen separator.
    fn bbcode_separator(&self) -> &'static str {
        if self.thumbs_are_wide() {
            "\n"
        } else {
            self.settings.bbcode_separator.as_str()
        }
    }

    fn thumbs_are_wide(&self) -> bool {
        const MAX_SIDE_BY_SIDE: u32 = 350;
        if self.settings.bbcode_style == BbStyle::FullImage {
            return true;
        }
        let host = match self.settings.target() {
            UploadTarget::Host(h) => h,
            UploadTarget::PixhostLostimg => HostId::Pixhost,
        };
        match self.settings.thumb_mode(host) {
            ThumbMode::Native | ThumbMode::Custom => self.settings.host(host).thumbnail_size > MAX_SIDE_BY_SIDE,
            ThumbMode::Medium | ThumbMode::Full => true, // host medium previews are ~500 px; full images are wider
            ThumbMode::Small => false,
        }
    }

    // ------------------------------------------------------------ upload worker

    fn start_upload(&mut self, ctx: &egui::Context) {
        let jobs: VecDeque<(usize, PathBuf)> = self
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| !matches!(f.status, FileStatus::Done(_)))
            .map(|(i, f)| (i, f.path.clone()))
            .collect();
        if jobs.is_empty() {
            return;
        }
        for (i, _) in &jobs {
            self.files[*i].status = FileStatus::Pending;
        }
        self.uploading = true;
        self.started = Some(Instant::now());
        self.elapsed = None;
        self.status = "Preparing…".into();
        self.upload_run += 1;
        let run = self.upload_run;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());

        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let settings = self.settings.clone();
        let target = settings.target();
        let workers = (settings.parallel_uploads.max(1) as usize).min(jobs.len());
        std::thread::spawn(move || {
            let send = |m: Msg| {
                let _ = tx.send(m);
                ctx.request_repaint();
            };
            let uploader = match Uploader::prepare(target, &settings, &|s| send(Msg::Status(run, s))) {
                Ok(u) => Arc::new(u),
                Err(e) => return send(Msg::Fatal(run, e)),
            };
            let queue = Arc::new(Mutex::new(jobs));
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    let (queue, uploader, tx, ctx, cancel) = (queue.clone(), uploader.clone(), tx.clone(), ctx.clone(), cancel.clone());
                    std::thread::spawn(move || loop {
                        if cancel.load(Ordering::SeqCst) {
                            break;
                        }
                        let job = queue.lock().unwrap().pop_front();
                        let Some((i, path)) = job else { break };
                        let _ = tx.send(Msg::Started(run, i));
                        ctx.request_repaint();
                        let result = uploader.upload(&path);
                        let _ = tx.send(Msg::Finished(run, i, result));
                        ctx.request_repaint();
                    })
                })
                .collect();
            for h in handles {
                let _ = h.join();
            }
            send(Msg::AllDone(run));
        });
    }

    fn run_test(&mut self, id: HostId, ctx: &egui::Context) {
        self.tests[Self::host_index(id)] = Some(TestState::Running);
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let settings = self.settings.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Test(id, hosts::test_host(id, &settings)));
            ctx.request_repaint();
        });
    }

    // ------------------------------------------------------------ screenshot worker

    /// Open a video; screenshots are taken automatically once it has been read.
    fn load_video(&mut self, path: PathBuf, ctx: &egui::Context) {
        if self.capturing || self.uploading {
            return;
        }
        // A different video starts a fresh job: clear the previous upload list.
        if self.video.as_ref() != Some(&path) {
            if !self.files.is_empty() {
                self.toast("New video — upload list cleared");
            }
            self.clear_all();
        }
        self.video = Some(path.clone());
        self.video_info = None;
        self.slots.clear();
        self.shots_dir = None;
        self.auto_capture = true;
        let tools = match screens::find_tools(&self.settings.screens) {
            Ok(t) => t,
            Err(e) => {
                self.video_info = Some(Err(e));
                return;
            }
        };
        self.probing = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = screens::probe(&tools.ffprobe, &path);
            let _ = tx.send(Msg::Probed(path, r));
            ctx.request_repaint();
        });
    }

    fn start_capture(&mut self, ctx: &egui::Context) {
        let (Some(video), Some(Ok(info))) = (self.video.clone(), self.video_info.clone()) else { return };
        let tools = match screens::find_tools(&self.settings.screens) {
            Ok(t) => t,
            Err(e) => return self.toast(e),
        };
        // Retake replaces the previous frames of this video. Do this *before* creating the
        // output folder: deleting the last old frame also removes the (then empty) folder.
        let old = std::mem::take(&mut self.frames);
        self.files.retain(|f| !old.contains(&f.path));
        self.discard_unqueued_shots();

        let s = &self.settings.screens;
        let dir = screens::output_dir(s, &video);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            return self.toast(format!("Cannot create {}: {e}", dir.display()));
        }
        let times = screens::timestamps(s.count, info.duration, info.fps);
        let opts = Arc::new(CaptureOpts {
            ffmpeg: tools.ffmpeg,
            compression: s.compression.min(9),
            tonemap: s.tonemap,
            algorithm: s.algorithm.clone(),
            desat: s.desat,
            overlay: s.overlay,
            max_bytes: self.settings.target().max_bytes(),
            taken: Default::default(),
        });
        let workers = (s.concurrency.max(1) as usize).min(times.len());

        self.shot_gen += 1;
        let gen = self.shot_gen;
        self.slots = times.iter().map(|t| ShotSlot::Pending(*t)).collect();
        self.capturing = true;
        self.shots_dir = Some(dir.clone());

        let queue = Arc::new(Mutex::new(times.into_iter().enumerate().collect::<VecDeque<_>>()));
        let remaining = Arc::new(AtomicUsize::new(workers));
        let (video, info) = (Arc::new(video), Arc::new(info));
        for _ in 0..workers {
            let (queue, remaining, opts, video, info, dir) =
                (queue.clone(), remaining.clone(), opts.clone(), video.clone(), info.clone(), dir.clone());
            let (tx, ctx) = (self.tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                loop {
                    let job = queue.lock().unwrap().pop_front();
                    let Some((i, t)) = job else { break };
                    let _ = tx.send(Msg::ShotStarted(gen, i));
                    ctx.request_repaint();
                    let r = screens::shoot(&opts, &info, &video, t, &dir, i);
                    let _ = tx.send(Msg::ShotDone(gen, i, r));
                    ctx.request_repaint();
                }
                if remaining.fetch_sub(1, Ordering::SeqCst) == 1 {
                    let _ = tx.send(Msg::ShotsFinished(gen));
                    ctx.request_repaint();
                }
            });
        }
    }

    // ------------------------------------------------------------ messages

    fn drain_messages(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Status(run, s) if run == self.upload_run => self.status = s,
                Msg::Started(run, i) if run == self.upload_run => {
                    if let Some(f) = self.files.get_mut(i) {
                        f.status = FileStatus::Uploading;
                    }
                }
                Msg::Finished(run, i, r) if run == self.upload_run => {
                    if let Some(f) = self.files.get_mut(i) {
                        f.status = match r {
                            Ok(o) => FileStatus::Done(o),
                            Err(e) => FileStatus::Failed(e),
                        };
                    }
                }
                Msg::AllDone(run) if run == self.upload_run => {
                    self.uploading = false;
                    self.cancel = None;
                    self.elapsed = self.started.map(|s| s.elapsed());
                    let ok = self.files.iter().filter(|f| matches!(f.status, FileStatus::Done(_))).count();
                    let failed = self.files.iter().filter(|f| matches!(f.status, FileStatus::Failed(_))).count();
                    self.status = format!("{ok} uploaded, {failed} failed");
                    // Files stay in the list (so they can be uploaded to another host);
                    // temp screenshots are deleted on Clear all, a new video or exit.
                    let (_, bbcode) = self.outputs();
                    if self.settings.auto_copy && !bbcode.is_empty() {
                        self.copy(ctx, bbcode, "BBCode");
                    }
                }
                Msg::Fatal(run, e) if run == self.upload_run => {
                    self.uploading = false;
                    self.cancel = None;
                    self.elapsed = None;
                    self.status = e.clone();
                    self.toast(e);
                }
                Msg::Status(..) | Msg::Started(..) | Msg::Finished(..) | Msg::AllDone(_) | Msg::Fatal(..) => {}
                Msg::Test(id, r) => self.tests[Self::host_index(id)] = Some(TestState::Done(r)),
                Msg::Probed(path, r) => {
                    if self.video.as_ref() == Some(&path) {
                        self.probing = false;
                        let ok = r.is_ok();
                        self.video_info = Some(r);
                        if ok && std::mem::take(&mut self.auto_capture) {
                            self.start_capture(ctx);
                        }
                    }
                }
                Msg::ShotStarted(gen, i) if gen == self.shot_gen => {
                    if let Some(ShotSlot::Pending(t)) = self.slots.get(i) {
                        self.slots[i] = ShotSlot::Working(*t);
                    }
                }
                Msg::ShotDone(gen, i, r) if gen == self.shot_gen => {
                    let t = match self.slots.get(i) {
                        Some(ShotSlot::Working(t) | ShotSlot::Pending(t)) => *t,
                        _ => 0.0,
                    };
                    self.slots[i] = match r {
                        Ok(mut shot) => {
                            let texture = shot.thumb.take().map(|(size, px)| {
                                ctx.load_texture(
                                    format!("shot-{gen}-{i}"),
                                    egui::ColorImage::from_rgba_unmultiplied(size, &px),
                                    egui::TextureOptions::LINEAR,
                                )
                            });
                            if screens::is_temp_capture(&shot.path) {
                                self.temp_shots.insert(shot.path.clone());
                            }
                            // Every new frame goes straight into the upload list.
                            self.frames.insert(shot.path.clone());
                            self.push_file(shot.path.clone());
                            self.sort_frames();
                            ShotSlot::Done { shot, texture }
                        }
                        Err(e) => ShotSlot::Failed(t, e),
                    };
                }
                Msg::ShotsFinished(gen) if gen == self.shot_gen => {
                    self.capturing = false;
                    let ok = self.slots.iter().filter(|s| matches!(s, ShotSlot::Done { .. })).count();
                    self.toast(format!("{ok} of {} screenshots ready", self.slots.len()));
                }
                Msg::ShotStarted(..) | Msg::ShotDone(..) | Msg::ShotsFinished(_) => {}
            }
        }
    }

    // ------------------------------------------------------------ sidebar

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            match &self.logo {
                Some(tex) => {
                    ui.add(egui::Image::from_texture(egui::load::SizedTexture::from_handle(tex)).fit_to_exact_size(Vec2::splat(38.0)));
                }
                None => {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
                    ui.painter().rect_filled(rect, 9.0, ACCENT);
                }
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(RichText::new(crate::config::APP_NAME).size(18.0).strong().color(Color32::WHITE));
                ui.label(RichText::new("Screens & image upload").size(11.5).color(MUTED));
            });
        });
        ui.add_space(26.0);
        nav_item(ui, &mut self.page, Page::Upload, "⬆", "Upload");
        nav_item(ui, &mut self.page, Page::Settings, "⚙", "Settings");

        ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
            ui.label(RichText::new(format!("v{}", env!("CARGO_PKG_VERSION"))).size(11.0).color(MUTED));
            ui.add_space(6.0);
            let ready: Vec<HostId> = HostId::ALL.iter().copied().filter(|h| self.settings.host_ready(*h).is_ok()).collect();
            if self.settings.sidebar_hosts_open {
                for id in ready.iter().rev() {
                    let r = ui.horizontal(|ui| {
                        ui.add_space(4.0);
                        let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                        ui.painter().circle_filled(dot.center(), 4.0, SUCCESS);
                        ui.label(RichText::new(id.name()).color(TEXT));
                    });
                    if r.response.interact(Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.page = Page::Settings;
                        self.selected_host = *id;
                    }
                }
            }
            // Clickable header with a chevron that toggles the list.
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(rect, 7.0, CARD_HOVER);
            }
            let open = self.settings.sidebar_hosts_open;
            let c = rect.left_center() + Vec2::new(12.0, 0.0);
            let pts = if open {
                vec![c + Vec2::new(-4.0, -2.0), c + Vec2::new(4.0, -2.0), c + Vec2::new(0.0, 3.0)]
            } else {
                vec![c + Vec2::new(-2.0, -4.0), c + Vec2::new(-2.0, 4.0), c + Vec2::new(3.0, 0.0)]
            };
            ui.painter().add(egui::Shape::convex_polygon(pts, MUTED, Stroke::NONE));
            ui.painter().text(
                rect.left_center() + Vec2::new(24.0, 0.0),
                Align2::LEFT_CENTER,
                format!("READY HOSTS  {}/{}", ready.len(), HostId::ALL.len()),
                FontId::proportional(11.5),
                MUTED,
            );
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Show / hide ready hosts").clicked() {
                self.settings.sidebar_hosts_open = !open;
            }
        });
    }

    // ------------------------------------------------------------ upload page

    fn target_combo(&mut self, ui: &mut Ui, id: &str, enabled: bool) {
        let current = self.settings.target();
        ui.add_enabled_ui(enabled, |ui| {
            egui::ComboBox::from_id_salt(id)
                .width(230.0)
                .height(420.0)
                .selected_text(current.label())
                .show_ui(ui, |ui| {
                    for t in UploadTarget::all() {
                        let ready = self.settings.target_ready(t).is_ok();
                        let text = if ready {
                            RichText::new(t.label())
                        } else {
                            RichText::new(format!("{}  · setup needed", t.label())).color(MUTED)
                        };
                        if ui.selectable_label(current == t, text).clicked() {
                            self.settings.target = t.key();
                        }
                    }
                });
        });
    }

    fn upload_page(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        theme::page_header(ui, "Upload", "Add images, or a video to turn into screenshots, then upload and copy the BBCode.");

        let target = self.settings.target();
        let ready = self.settings.target_ready(target);
        theme::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Upload to").color(MUTED));
                self.target_combo(ui, "target", !self.uploading);
                match &ready {
                    Ok(()) => theme::pill(ui, "Ready", SUCCESS),
                    Err(e) => {
                        theme::pill(ui, e, WARN);
                        if ui.button("Open settings").clicked() {
                            self.page = Page::Settings;
                            if let Some(h) = target.hosts().into_iter().find(|h| self.settings.host_ready(*h).is_err()) {
                                self.selected_host = h;
                            }
                        }
                    }
                }
            });
            ui.label(RichText::new(target.description()).size(12.5).color(MUTED));
        });
        ui.add_space(12.0);

        // Files: images from the PC and/or a video that becomes screenshots.
        theme::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Files  ({})", self.files.len())).size(16.0).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let busy = self.uploading || self.capturing;
                    let has_any = !self.files.is_empty() || self.video.is_some();
                    if ui.add_enabled(!busy && has_any, egui::Button::new("Clear all")).clicked() {
                        self.clear_all();
                    }
                    if ui.add_enabled(!busy, egui::Button::new("+ Add images or video…")).clicked() {
                        self.pick_files(ctx);
                    }
                });
            });
            ui.add_space(4.0);

            if self.video.is_some() {
                self.video_section(ui, ctx);
                ui.add_space(8.0);
            } else {
                // Set the screenshot options before choosing a video.
                let row = Vec2::new(ui.available_width(), 36.0);
                ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
                    shot_options(ui, &mut self.settings.screens, None);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new("used when you add a video").size(12.0).color(MUTED));
                    });
                });
                ui.add_space(4.0);
            }
            if self.files.is_empty() {
                if self.video.is_none() && drop_zone(ui, "⬆", "Drop images or a video here, or click to browse") {
                    self.pick_files(ctx);
                }
            } else {
                let mut remove = None;
                let mut copy_link = None;
                egui::ScrollArea::vertical().id_salt("files").max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
                    file_list(ui, &self.files, self.uploading, &mut remove, &mut copy_link);
                });
                if let Some(i) = remove {
                    let f = self.files.remove(i);
                    // Frames of the open video stay on disk (they can be re-selected above).
                    if !self.frames.contains(&f.path) {
                        self.delete_temp_shot(&f.path);
                    }
                }
                if let Some(link) = copy_link {
                    self.copy(ctx, link, "Link");
                }
            }
        });
        ui.add_space(12.0);

        let total = self.files.len();
        let processed = self.files.iter().filter(|f| matches!(f.status, FileStatus::Done(_) | FileStatus::Failed(_))).count();
        let pending = self.files.iter().filter(|f| !matches!(f.status, FileStatus::Done(_))).count();
        let all_done = total > 0 && pending == 0;
        theme::card(ui, |ui| {
            ui.horizontal(|ui| {
                if self.uploading {
                    ui.add_enabled(false, theme::primary_button("Uploading…"));
                    let cancel = egui::Button::new(RichText::new("Cancel").size(15.0).color(DANGER))
                        .min_size(Vec2::new(96.0, 40.0))
                        .rounding(8.0);
                    if ui.add(cancel).on_hover_text("Stop uploading the remaining files").clicked() {
                        self.cancel_upload();
                    }
                } else {
                    let (label, again) = if all_done {
                        (format!("Upload again to {}", target.label()), true)
                    } else if processed > 0 && pending > 0 {
                        (format!("Retry {pending} failed"), false)
                    } else {
                        ("Start upload".to_string(), false)
                    };
                    let can = total > 0 && !self.capturing && ready.is_ok();
                    let resp = ui.add_enabled(can, theme::primary_button(&label));
                    let resp = if again { resp.on_hover_text("Upload the same files again, e.g. after picking another host") } else { resp };
                    if resp.clicked() {
                        if again {
                            for f in &mut self.files {
                                f.status = FileStatus::Pending;
                            }
                        }
                        self.start_upload(ctx);
                    }
                }
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    let frac = if total == 0 { 0.0 } else { processed as f32 / total as f32 };
                    let elapsed = self.started.filter(|_| self.uploading).map(|s| s.elapsed()).or(self.elapsed);
                    ui.add(egui::ProgressBar::new(frac).desired_height(10.0));
                    ui.horizontal(|ui| {
                        if self.uploading {
                            ui.add(egui::Spinner::new().size(13.0).color(ACCENT));
                        }
                        ui.label(RichText::new(format!("{processed}/{total}")).color(TEXT));
                        if let Some(d) = elapsed {
                            ui.label(RichText::new(fmt_duration(d)).color(MUTED));
                        }
                        if !self.status.is_empty() {
                            ui.label(RichText::new(&self.status).color(MUTED));
                        }
                    });
                });
            });
        });

        let (_, bbcode) = self.outputs();
        if !bbcode.is_empty() {
            ui.add_space(12.0);
            theme::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("BBCode").size(16.0).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(theme::primary_button("Copy").min_size(Vec2::new(90.0, 32.0))).clicked() {
                            self.copy(ctx, bbcode.clone(), "BBCode");
                        }
                    });
                });
                let mut shown: &str = &bbcode;
                ui.add(
                    egui::TextEdit::multiline(&mut shown)
                        .font(egui::TextStyle::Monospace)
                        .desired_rows(6)
                        .desired_width(f32::INFINITY),
                );
            });
        }
    }

    /// The open video inside the Files card: info, screenshot options and the frames.
    /// Clicking a frame adds it to / removes it from the upload list.
    fn video_section(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let Some(path) = self.video.clone() else { return };
        let info = self.video_info.as_ref().and_then(|r| r.as_ref().ok()).cloned();
        let queued: HashSet<PathBuf> = self.files.iter().map(|f| f.path.clone()).collect();
        let mut remove_video = false;
        let mut retake = false;
        let mut toggle: Option<PathBuf> = None;
        egui::Frame::none()
            .fill(theme::INPUT)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .rounding(10.0)
            .inner_margin(Margin::same(12.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("🎞").color(ACCENT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let busy = self.capturing || self.uploading;
                        if ui.add_enabled(!busy, egui::Button::new("✖").small()).on_hover_text("Remove this video and its screenshots").clicked() {
                            remove_video = true;
                        }
                        if let Some(dir) = &self.shots_dir {
                            if ui.small_button("Open folder").clicked() {
                                let _ = std::process::Command::new("explorer").arg(dir).spawn();
                            }
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            ui.add(egui::Label::new(RichText::new(name).color(TEXT)).truncate())
                                .on_hover_text(path.display().to_string());
                        });
                    });
                });
                if self.probing {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0).color(ACCENT));
                        ui.label(RichText::new("Reading video info…").color(MUTED));
                    });
                }
                match &self.video_info {
                    Some(Ok(info)) => {
                        ui.horizontal_wrapped(|ui| {
                            theme::pill(ui, &format!("{}×{}", info.width, info.height), TEXT);
                            theme::pill(ui, info.hdr_label(), if info.hdr { WARN } else { MUTED });
                            theme::pill(ui, &info.codec.to_uppercase(), MUTED);
                            theme::pill(ui, &format!("{:.3} fps", info.fps), MUTED);
                            theme::pill(ui, &screens::fmt_time(info.duration), MUTED);
                            if info.raw {
                                theme::pill(ui, "Raw stream", MUTED);
                            }
                            if info.sar.0 != info.sar.1 {
                                theme::pill(ui, &format!("SAR {}:{}", info.sar.0, info.sar.1), MUTED);
                            }
                        });
                    }
                    Some(Err(e)) => {
                        ui.label(RichText::new(format!("✖ {e}")).color(DANGER));
                    }
                    None => {}
                }

                ui.add_space(4.0);
                let row = Vec2::new(ui.available_width(), 36.0);
                ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
                    shot_options(ui, &mut self.settings.screens, info.as_ref().map(|i| i.hdr));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let can = info.is_some() && !self.capturing && !self.probing && !self.uploading;
                        let label = if self.capturing {
                            "Capturing…"
                        } else if self.slots.is_empty() {
                            "Take screenshots"
                        } else {
                            "Retake"
                        };
                        if ui.add_enabled(can, theme::primary_button(label).min_size(Vec2::new(140.0, 32.0))).clicked() {
                            retake = true;
                        }
                    });
                });

                if !self.slots.is_empty() {
                    let done = self.slots.iter().filter(|s| matches!(s, ShotSlot::Done { .. } | ShotSlot::Failed(..))).count();
                    if self.capturing {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("{done}/{}", self.slots.len())).size(12.0).color(MUTED));
                            ui.add(egui::ProgressBar::new(done as f32 / self.slots.len() as f32).desired_height(6.0));
                        });
                    } else {
                        ui.label(RichText::new("Click a frame to include or exclude it from the upload.").size(12.0).color(MUTED));
                    }
                    ui.add_space(4.0);
                    let gap = 10.0;
                    let cols = ((ui.available_width() + gap) / (200.0 + gap)).floor().max(1.0) as usize;
                    let tile_w = (ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32;
                    for row in self.slots.chunks(cols) {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                            for slot in row {
                                let selected = matches!(slot, ShotSlot::Done { shot, .. } if queued.contains(&shot.path));
                                if shot_tile(ui, slot, tile_w, selected, !self.uploading) {
                                    if let ShotSlot::Done { shot, .. } = slot {
                                        toggle = Some(shot.path.clone());
                                    }
                                }
                            }
                        });
                        ui.add_space(gap - 8.0);
                    }
                }
            });

        if remove_video {
            self.remove_video();
        } else if retake {
            self.start_capture(ctx);
        } else if let Some(p) = toggle {
            if let Some(i) = self.files.iter().position(|f| f.path == p) {
                self.files.remove(i);
            } else {
                self.push_file(p);
                self.sort_frames();
            }
        }
    }

    // ------------------------------------------------------------ settings page

    fn settings_page(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        theme::page_header(ui, "Settings", "Image hosts, login and API methods, screenshots and BBCode output.");
        theme::section_label(ui, &format!("IMAGE HOSTS  ·  {}", HostId::ALL.len()));

        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(250.0);
                ui.add(egui::TextEdit::singleline(&mut self.host_filter).hint_text("🔍 Search hosts").desired_width(250.0));
                ui.add_space(4.0);
                let filter = self.host_filter.to_lowercase();
                egui::ScrollArea::vertical().id_salt("hostlist").max_height(560.0).show(ui, |ui| {
                    for id in HostId::ALL.iter().copied().filter(|h| filter.is_empty() || h.name().to_lowercase().contains(&filter)) {
                        host_list_item(ui, &self.settings, id, &mut self.selected_host);
                    }
                });
            });
            ui.add_space(6.0);
            ui.vertical(|ui| self.host_detail(ui, ctx));
        });

        ui.add_space(10.0);
        theme::section_label(ui, "SCREENSHOTS");
        theme::card(ui, |ui| self.screen_settings(ui));

        ui.add_space(10.0);
        theme::section_label(ui, "UPLOADS & BBCODE");
        theme::card(ui, |ui| {
            egui::Grid::new("general").num_columns(2).spacing([18.0, 12.0]).show(ui, |ui| {
                ui.label("Upload host");
                self.target_combo(ui, "default_target", true);
                ui.end_row();

                ui.label("BBCode style");
                egui::ComboBox::from_id_salt("bbstyle")
                    .width(230.0)
                    .selected_text(self.settings.bbcode_style.label())
                    .show_ui(ui, |ui| {
                        for s in BbStyle::ALL {
                            ui.selectable_value(&mut self.settings.bbcode_style, s, s.label());
                        }
                    });
                ui.end_row();

                ui.label("BBCode separator");
                let wide = self.thumbs_are_wide();
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(!wide, |ui| {
                        ui.radio_value(&mut self.settings.bbcode_separator, Separator::Space, "Space");
                        ui.radio_value(&mut self.settings.bbcode_separator, Separator::Newline, "New line");
                    });
                    let note = if wide { "Auto: new line (thumbnails wider than 350 px)" } else { "New line is used automatically above 350 px" };
                    ui.label(RichText::new(note).size(12.0).color(if wide { ACCENT } else { MUTED }));
                });
                ui.end_row();

                ui.label("Parallel uploads");
                ui.add(egui::Slider::new(&mut self.settings.parallel_uploads, 1..=8));
                ui.end_row();

                ui.label("After upload");
                ui.checkbox(&mut self.settings.auto_copy, "Copy BBCode to clipboard automatically");
                ui.end_row();

                ui.label("Settings file");
                ui.horizontal(|ui| {
                    ui.label(RichText::new(Settings::path().display().to_string()).size(12.0).color(MUTED));
                    match &self.save_error {
                        Some(e) => theme::pill(ui, e, DANGER),
                        None => theme::pill(ui, "Saved", SUCCESS),
                    }
                });
                ui.end_row();
            });
        });
    }

    fn screen_settings(&mut self, ui: &mut Ui) {
        let detected = screens::find_tools(&ScreenDefaults::paths_cleared(&self.settings.screens));
        let s = &mut self.settings.screens;
        egui::Grid::new("screens").num_columns(2).spacing([18.0, 12.0]).show(ui, |ui| {
            ui.label("Default count");
            stepper(ui, &mut s.count, 1, 30);
            ui.end_row();

            ui.label("ffmpeg");
            path_field(ui, &mut s.ffmpeg_path, detected.as_ref().ok().map(|t| t.ffmpeg.as_path()), false);
            ui.end_row();

            ui.label("ffprobe");
            path_field(ui, &mut s.ffprobe_path, detected.as_ref().ok().map(|t| t.ffprobe.as_path()), false);
            ui.end_row();

            ui.label("Output folder");
            let default_dir = std::env::temp_dir().join(crate::config::APP_NAME);
            path_field(ui, &mut s.output_dir, Some(default_dir.as_path()), true);
            ui.end_row();

            ui.label("PNG compression");
            ui.add(egui::Slider::new(&mut s.compression, 0..=9));
            ui.end_row();

            ui.label("Tone-map algorithm");
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("tmalgo").selected_text(s.algorithm.clone()).show_ui(ui, |ui| {
                    for a in screens::TONEMAP_ALGORITHMS {
                        ui.selectable_value(&mut s.algorithm, a.to_string(), *a);
                    }
                });
                ui.label("desat");
                ui.add(egui::DragValue::new(&mut s.desat).range(0.0..=20.0).speed(0.1));
            });
            ui.end_row();

            ui.label("Parallel captures");
            ui.add(egui::Slider::new(&mut s.concurrency, 1..=8));
            ui.end_row();
        });
        if let Err(e) = detected {
            if self.settings.screens.ffmpeg_path.is_empty() {
                ui.label(RichText::new(format!("✖ {e}")).color(DANGER));
            }
        }
    }

    fn host_detail(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let id = self.selected_host;
        let info = id.info();
        let mut test_clicked = false;
        theme::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(info.name).size(21.0).strong().color(Color32::WHITE));
                ui.hyperlink_to(RichText::new(info.website.trim_start_matches("https://")).size(12.5), info.website);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.checkbox(&mut self.settings.host_mut(id).enabled, "Enabled");
                });
            });
            ui.label(RichText::new(info.description).size(12.5).color(MUTED));
            ui.horizontal(|ui| {
                if let Some(max) = info.max_bytes {
                    theme::pill(ui, &format!("Max {} MB", max / 1_000_000), MUTED);
                }
                if info.classic_formats_only {
                    theme::pill(ui, "PNG · JPG · GIF", MUTED);
                }
            });
            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);

            ui.label(RichText::new("Authentication method").strong());
            ui.horizontal(|ui| {
                for m in AuthMethod::ALL {
                    let supported = info.auth.contains(&m);
                    let selected = self.settings.auth(id) == m;
                    let label = if m == AuthMethod::ApiKey { info.key_label } else { m.label() };
                    let r = ui.add_enabled(supported, egui::SelectableLabel::new(selected, format!("  {label}  ")));
                    if r.clicked() {
                        self.settings.host_mut(id).auth = m;
                    }
                    r.on_disabled_hover_text(format!("{} doesn't support this method", info.name));
                }
            });
            ui.add_space(8.0);

            let auth = self.settings.auth(id);
            let tmode = self.settings.thumb_mode(id);
            let show = &mut self.show_secret;
            let hs = self.settings.host_mut(id);
            egui::Grid::new("cred").num_columns(2).spacing([14.0, 10.0]).show(ui, |ui| {
                if info.needs_url {
                    ui.label("Upload URL");
                    ui.add(egui::TextEdit::singleline(&mut hs.url).hint_text("https://…/api/upload").desired_width(340.0));
                    ui.end_row();
                }
                match auth {
                    AuthMethod::Anonymous => {}
                    AuthMethod::Login => {
                        ui.label("Username");
                        ui.add(egui::TextEdit::singleline(&mut hs.username).hint_text("username").desired_width(300.0));
                        ui.end_row();
                        ui.label(info.secret_label);
                        secret_field(ui, &mut hs.password, show, &info.secret_label.to_lowercase());
                        ui.end_row();
                    }
                    AuthMethod::ApiKey => {
                        ui.label(info.key_label);
                        secret_field(ui, &mut hs.api_key, show, &format!("paste your {}", info.key_label.to_lowercase()));
                        ui.end_row();
                    }
                }
                ui.label("Thumbnail");
                ui.horizontal(|ui| {
                    // Every source this host supports, then "Custom size".
                    for m in info.thumbs {
                        if ui.add(egui::SelectableLabel::new(tmode == *m, format!(" {} ", m.label()))).clicked() {
                            hs.thumb_mode = Some(*m);
                            hs.custom_thumb = false;
                        }
                    }
                });
                ui.end_row();
                if tmode.uses_width() {
                    ui.label("");
                    ui.add(egui::Slider::new(&mut hs.thumbnail_size, 100..=800).suffix(" px wide"));
                    ui.end_row();
                }
            });
            let thumb_note = match tmode {
                ThumbMode::Native => format!("{} makes the thumbnail at this width. One upload per image.", info.name),
                ThumbMode::Small => format!("{}'s own small thumbnail (size set by the host). One upload per image.", info.name),
                ThumbMode::Medium => format!("{}'s own medium preview (size set by the host). One upload per image.", info.name),
                ThumbMode::Full => "No thumbnail: the full image is embedded in the post.".to_string(),
                ThumbMode::Custom => "The app resizes a JPG copy and uploads it too (2 uploads per image).".to_string(),
            };
            ui.label(RichText::new(thumb_note).size(12.0).color(MUTED));
            if auth == AuthMethod::Anonymous {
                ui.label(RichText::new("No account or key needed — uploads are anonymous.").color(MUTED));
            }
            if id == HostId::Lostimg && auth == AuthMethod::ApiKey {
                ui.label(RichText::new("If left empty, the LOSTIMG_API_KEY environment variable is used.").size(12.0).color(MUTED));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("Auto-delete images");
                    let exp = &mut self.settings.host_mut(id).expiration;
                    let current = crate::config::LOSTIMG_EXPIRATIONS
                        .iter()
                        .find(|(v, _)| *v == exp.as_str())
                        .map(|(_, l)| *l)
                        .unwrap_or("Never");
                    egui::ComboBox::from_id_salt("lostimg_exp").selected_text(current).show_ui(ui, |ui| {
                        for (value, label) in crate::config::LOSTIMG_EXPIRATIONS {
                            ui.selectable_value(exp, value.to_string(), *label);
                        }
                    });
                });
            }

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let state = &self.tests[Self::host_index(id)];
                let running = matches!(state, Some(TestState::Running));
                if ui.add_enabled(!running, egui::Button::new("Test connection")).clicked() {
                    test_clicked = true;
                }
                match state {
                    None => {}
                    Some(TestState::Running) => {
                        ui.add(egui::Spinner::new().size(14.0).color(ACCENT));
                        ui.label(RichText::new("Testing…").color(MUTED));
                    }
                    Some(TestState::Done(Ok(m))) => {
                        ui.label(RichText::new(format!("✔ {m}")).color(SUCCESS));
                    }
                    Some(TestState::Done(Err(e))) => {
                        ui.label(RichText::new(format!("✖ {e}")).color(DANGER));
                    }
                }
            });
        });
        if test_clicked {
            self.run_test(id, ctx);
        }
    }
}

/// Helper: tool detection that ignores the user's overrides (to show auto-detected paths).
struct ScreenDefaults;
impl ScreenDefaults {
    fn paths_cleared(s: &crate::config::ScreenSettings) -> crate::config::ScreenSettings {
        let mut c = s.clone();
        c.ffmpeg_path.clear();
        c.ffprobe_path.clear();
        c
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_messages(ctx);

        // Drag & drop: images go to the list, a video is turned into screenshots.
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if !dropped.is_empty() {
            if self.uploading || self.capturing {
                self.toast("Wait for the current upload / capture to finish");
            } else {
                self.add_paths(dropped, ctx);
            }
        }

        egui::SidePanel::left("nav")
            .exact_width(220.0)
            .resizable(false)
            .frame(egui::Frame::none().fill(SIDEBAR).inner_margin(Margin::same(18.0)).stroke(Stroke::new(1.0_f32, BORDER)))
            .show(ctx, |ui| self.sidebar(ui));

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(theme::BG).inner_margin(Margin::symmetric(30.0, 24.0)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().id_salt("page").auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(1000.0));
                    match self.page {
                        Page::Upload => self.upload_page(ui, ctx),
                        Page::Settings => self.settings_page(ui, ctx),
                    }
                });
            });

        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop")));
            let rect = ctx.screen_rect();
            painter.rect_filled(rect, 0.0, Color32::from_black_alpha(190));
            painter.rect_stroke(rect.shrink(16.0), 14.0, Stroke::new(2.0_f32, ACCENT));
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "Drop images to upload, or a video to take screenshots",
                FontId::proportional(22.0),
                Color32::WHITE,
            );
        }

        if let Some((msg, at)) = &self.toast {
            if at.elapsed() < Duration::from_millis(2800) {
                egui::Area::new(egui::Id::new("toast"))
                    .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-24.0, -24.0))
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        egui::Frame::none()
                            .fill(CARD)
                            .stroke(Stroke::new(1.0_f32, ACCENT))
                            .rounding(10.0)
                            .inner_margin(Margin::symmetric(16.0, 10.0))
                            .show(ui, |ui| {
                                ui.label(RichText::new(msg).color(TEXT));
                            });
                    });
                ctx.request_repaint_after(Duration::from_millis(200));
            } else {
                self.toast = None;
            }
        }

        if self.uploading || self.capturing {
            ctx.request_repaint_after(Duration::from_millis(250));
        }

        if self.settings != self.saved {
            self.save_error = self.settings.save().err();
            self.saved = self.settings.clone();
        }
    }
}

// ---------------------------------------------------------------- widgets

fn nav_item(ui: &mut Ui, current: &mut Page, page: Page, icon: &str, label: &str) {
    let selected = *current == page;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::click());
    let fill = if selected {
        ACCENT.gamma_multiply(0.18)
    } else if resp.hovered() {
        CARD_HOVER
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 9.0, fill);
    if selected {
        let bar = egui::Rect::from_min_size(rect.min + Vec2::new(0.0, 9.0), Vec2::new(3.0, rect.height() - 18.0));
        ui.painter().rect_filled(bar, 2.0, ACCENT);
    }
    let color = if selected { Color32::WHITE } else { TEXT };
    ui.painter().text(rect.left_center() + Vec2::new(16.0, 0.0), Align2::LEFT_CENTER, icon, FontId::proportional(16.0), if selected { ACCENT } else { MUTED });
    ui.painter().text(rect.left_center() + Vec2::new(42.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(15.0), color);
    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        *current = page;
    }
    ui.add_space(4.0);
}

/// Screenshot count, HDR tone-mapping and frame-number options.
/// `hdr`: Some(..) once a video has been read, None before choosing one.
fn shot_options(ui: &mut Ui, s: &mut crate::config::ScreenSettings, hdr: Option<bool>) {
    ui.label("Screenshots");
    stepper(ui, &mut s.count, 1, 30);
    ui.add_space(12.0);
    ui.add_enabled(hdr != Some(false), egui::Checkbox::new(&mut s.tonemap, "Tone-map HDR"))
        .on_hover_text("Convert HDR10 / HLG videos to normal (SDR) colours")
        .on_disabled_hover_text("This video is SDR — nothing to tone-map");
    ui.checkbox(&mut s.overlay, "Frame number")
        .on_hover_text("Print the frame number on each screenshot (used for encode comparisons)");
}

/// Compact "−  4  +" number stepper (also responds to the mouse wheel).
fn stepper(ui: &mut Ui, value: &mut u32, min: u32, max: u32) {
    let button = |ui: &mut Ui, plus: bool, enabled: bool| -> bool {
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(30.0), if enabled { Sense::click() } else { Sense::hover() });
        if enabled && resp.hovered() {
            ui.painter().rect_filled(rect, 6.0, CARD_HOVER);
        }
        let color = if enabled { TEXT } else { BORDER };
        let c = rect.center();
        let stroke = Stroke::new(2.0_f32, color);
        ui.painter().line_segment([c - Vec2::new(6.0, 0.0), c + Vec2::new(6.0, 0.0)], stroke);
        if plus {
            ui.painter().line_segment([c - Vec2::new(0.0, 6.0), c + Vec2::new(0.0, 6.0)], stroke);
        }
        enabled && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    };
    egui::Frame::none()
        .fill(theme::INPUT)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .rounding(8.0)
        .inner_margin(Margin::same(2.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                if button(ui, false, *value > min) {
                    *value -= 1;
                }
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(40.0, 30.0), Sense::hover());
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, value.to_string(), FontId::proportional(16.0), Color32::WHITE);
                if resp.hovered() {
                    let scroll = ui.input(|i| i.raw_scroll_delta.y);
                    if scroll > 0.0 && *value < max {
                        *value += 1;
                    } else if scroll < 0.0 && *value > min {
                        *value -= 1;
                    }
                }
                if button(ui, true, *value < max) {
                    *value += 1;
                }
            });
        });
}

fn drop_zone(ui: &mut Ui, icon: &str, text: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 140.0), Sense::click());
    let hovered = resp.hovered();
    ui.painter().rect(
        rect,
        10.0,
        if hovered { CARD_HOVER } else { theme::INPUT },
        Stroke::new(1.5_f32, if hovered { ACCENT } else { BORDER }),
    );
    ui.painter().text(rect.center() - Vec2::new(0.0, 14.0), Align2::CENTER_CENTER, icon, FontId::proportional(28.0), ACCENT);
    ui.painter().text(rect.center() + Vec2::new(0.0, 20.0), Align2::CENTER_CENTER, text, FontId::proportional(14.0), MUTED);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn host_state(settings: &Settings, id: HostId) -> (Color32, &'static str) {
    if !settings.host(id).enabled {
        (MUTED, "Disabled")
    } else if settings.host_ready(id).is_ok() {
        (SUCCESS, "Ready")
    } else {
        (WARN, "Setup")
    }
}

fn host_list_item(ui: &mut Ui, settings: &Settings, id: HostId, selected_host: &mut HostId) {
    let selected = *selected_host == id;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 50.0), Sense::click());
    let fill = if selected {
        ACCENT.gamma_multiply(0.14)
    } else if resp.hovered() {
        CARD_HOVER
    } else {
        CARD
    };
    ui.painter().rect(rect, 10.0, fill, Stroke::new(1.0_f32, if selected { ACCENT } else { BORDER }));
    let (color, state) = host_state(settings, id);
    let auth = settings.auth(id);
    let auth_label = if auth == AuthMethod::ApiKey { id.info().key_label } else { auth.label() };
    let p = ui.painter();
    p.text(rect.left_top() + Vec2::new(14.0, 9.0), Align2::LEFT_TOP, id.name(), FontId::proportional(14.5), Color32::WHITE);
    p.text(rect.left_top() + Vec2::new(14.0, 29.0), Align2::LEFT_TOP, auth_label, FontId::proportional(11.5), MUTED);
    p.circle_filled(rect.right_center() + Vec2::new(-16.0, 0.0), 4.0, color);
    p.text(rect.right_center() + Vec2::new(-26.0, 0.0), Align2::RIGHT_CENTER, state, FontId::proportional(11.5), color);
    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        *selected_host = id;
    }
    ui.add_space(3.0);
}

fn secret_field(ui: &mut Ui, value: &mut String, show: &mut bool, hint: &str) {
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(value).password(!*show).hint_text(hint).desired_width(300.0));
        if ui.small_button(if *show { "Hide" } else { "Show" }).clicked() {
            *show = !*show;
        }
    });
}

/// Text field + Browse button; shows the auto-detected/default value as hint.
fn path_field(ui: &mut Ui, value: &mut String, detected: Option<&Path>, folder: bool) {
    ui.horizontal(|ui| {
        let hint = detected.map(|p| format!("auto: {}", p.display())).unwrap_or_else(|| "not found".into());
        ui.add(egui::TextEdit::singleline(value).hint_text(hint).desired_width(380.0));
        if ui.small_button("Browse…").clicked() {
            let dialog = rfd::FileDialog::new();
            let picked = if folder { dialog.pick_folder() } else { dialog.add_filter("Program", &["exe"]).pick_file() };
            if let Some(p) = picked {
                *value = p.display().to_string();
            }
        }
        if !value.is_empty() && ui.small_button("Auto").on_hover_text("Clear and auto-detect").clicked() {
            value.clear();
        }
    });
}

/// One captured frame. `selected` = it is in the upload list. Returns true when clicked.
fn shot_tile(ui: &mut Ui, slot: &ShotSlot, w: f32, selected: bool, clickable: bool) -> bool {
    let mut clicked = false;
    egui::Frame::none()
        .fill(if selected { CARD } else { theme::BG })
        .stroke(Stroke::new(if selected { 1.5_f32 } else { 1.0_f32 }, if selected { ACCENT } else { BORDER }))
        .rounding(10.0)
        .inner_margin(Margin::same(8.0))
        .show(ui, |ui| ui.vertical(|ui| {
            ui.set_width(w - 16.0);
            let img_w = w - 16.0;
            let img_h = img_w * 9.0 / 16.0;
            match slot {
                ShotSlot::Pending(t) | ShotSlot::Working(t) => {
                    let t = *t;
                    let working = matches!(slot, ShotSlot::Working(_));
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(img_w, img_h), Sense::hover());
                    ui.painter().rect_filled(rect, 6.0, CARD);
                    if working {
                        egui::Spinner::new().size(22.0).color(ACCENT).paint_at(ui, egui::Rect::from_center_size(rect.center(), Vec2::splat(22.0)));
                    }
                    ui.label(RichText::new(format!("{}  ·  {}", screens::fmt_time(t), if working { "capturing…" } else { "queued" })).size(12.0).color(MUTED));
                }
                ShotSlot::Failed(t, e) => {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(img_w, img_h), Sense::hover());
                    ui.painter().rect_filled(rect, 6.0, CARD);
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "✖", FontId::proportional(26.0), DANGER);
                    ui.label(RichText::new(screens::fmt_time(*t)).size(12.0).color(MUTED));
                    ui.label(RichText::new(e.chars().take(80).collect::<String>()).size(11.5).color(DANGER)).on_hover_text(e.as_str());
                }
                ShotSlot::Done { shot, texture } => {
                    let sense = if clickable { Sense::click() } else { Sense::hover() };
                    let resp = match texture {
                        Some(tex) => {
                            let size = tex.size_vec2();
                            let h = img_w * size.y / size.x.max(1.0);
                            ui.add(
                                egui::Image::from_texture(egui::load::SizedTexture::from_handle(tex))
                                    .fit_to_exact_size(Vec2::new(img_w, h))
                                    .rounding(6.0)
                                    .tint(if selected { Color32::WHITE } else { Color32::from_gray(110) })
                                    .sense(sense),
                            )
                        }
                        None => ui.allocate_exact_size(Vec2::new(img_w, img_h), sense).1,
                    };
                    let hint = if selected { "In the upload list — click to leave it out" } else { "Left out — click to add it to the upload" };
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(hint).clicked() {
                        clicked = true;
                    }
                    ui.horizontal(|ui| {
                        let mut checked = selected;
                        if ui.add_enabled(clickable, egui::Checkbox::new(&mut checked, RichText::new(screens::fmt_time(shot.time)).color(TEXT))).changed() {
                            clicked = true;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(fmt_size(shot.size)).size(11.5).color(MUTED));
                        });
                    });
                    ui.horizontal_wrapped(|ui| {
                        if shot.tonemapped {
                            theme::pill(ui, "Tone-mapped", ACCENT);
                        }
                        if shot.retaken {
                            theme::pill(ui, "Retaken", MUTED);
                        }
                        if shot.warning.is_some() {
                            theme::pill(ui, "⚠ check", WARN);
                        }
                    });
                    if let Some(w) = &shot.warning {
                        ui.label(RichText::new(w.as_str()).size(11.0).color(WARN));
                    }
                }
            }
        }));
    clicked
}

/// File list in two columns: full names on the left (horizontal scroll bar when they
/// are too long), and size + actions pinned on the right so they never overlap.
fn file_list(ui: &mut Ui, files: &[FileItem], uploading: bool, remove: &mut Option<usize>, copy_link: &mut Option<String>) {
    const ROW_H: f32 = 34.0;
    // Right column only as wide as what it shows: size + ✖, plus the widest status
    // control present (Copy link / uploading… / failed). Names get the rest.
    let extra = files
        .iter()
        .map(|f| match f.status {
            FileStatus::Done(_) => 84.0,
            FileStatus::Uploading => 78.0,
            FileStatus::Failed(_) => 48.0,
            FileStatus::Pending => 0.0,
        })
        .fold(0.0_f32, f32::max);
    let actions_w: f32 = if uploading { 80.0 } else { 112.0 } + extra;
    let width = ui.available_width();
    let top_left = ui.cursor().min;

    // Zebra stripes behind both columns.
    for i in (0..files.len()).step_by(2) {
        let rect = egui::Rect::from_min_size(top_left + Vec2::new(0.0, i as f32 * ROW_H), Vec2::new(width, ROW_H));
        ui.painter().rect_filled(rect, 7.0, theme::INPUT);
    }

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let names_w = (width - actions_w).max(120.0);
        ui.allocate_ui_with_layout(Vec2::new(names_w, files.len() as f32 * ROW_H), Layout::top_down(Align::Min), |ui| {
            ui.set_width(names_w);
            // A real (non-floating) bar, shown whenever a name doesn't fit.
            ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
            egui::ScrollArea::horizontal()
                .id_salt("file-names")
                .auto_shrink([false, true])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                for f in files {
                    ui.allocate_ui_with_layout(Vec2::new(names_w, ROW_H), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_min_size(Vec2::new(names_w, ROW_H));
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_space(10.0);
                        match &f.status {
                            FileStatus::Pending => {
                                ui.label(RichText::new("•").color(MUTED));
                            }
                            FileStatus::Uploading => {
                                ui.add(egui::Spinner::new().size(13.0).color(ACCENT));
                            }
                            FileStatus::Done(_) => {
                                ui.label(RichText::new("✔").color(SUCCESS));
                            }
                            FileStatus::Failed(_) => {
                                ui.label(RichText::new("✖").color(DANGER));
                            }
                        }
                        let name = f.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        ui.add(egui::Label::new(RichText::new(name).color(TEXT)).extend())
                            .on_hover_text(f.path.display().to_string());
                        ui.add_space(10.0);
                    });
                }
            });
        });
        ui.allocate_ui_with_layout(Vec2::new(actions_w, files.len() as f32 * ROW_H), Layout::top_down(Align::Max), |ui| {
            for (i, f) in files.iter().enumerate() {
                ui.allocate_ui_with_layout(Vec2::new(actions_w, ROW_H), Layout::right_to_left(Align::Center), |ui| {
                    ui.set_min_size(Vec2::new(actions_w, ROW_H));
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.add_space(8.0);
                    if !uploading && ui.small_button("✖").on_hover_text("Remove").clicked() {
                        *remove = Some(i);
                    }
                    match &f.status {
                        FileStatus::Done(o) => {
                            if ui.small_button("Copy link").clicked() {
                                *copy_link = Some(o.direct_url.clone());
                            }
                        }
                        FileStatus::Failed(e) => {
                            ui.label(RichText::new("failed").size(12.0).color(DANGER)).on_hover_text(e);
                        }
                        FileStatus::Uploading => {
                            ui.label(RichText::new("uploading…").size(12.0).color(ACCENT));
                        }
                        FileStatus::Pending => {}
                    }
                    ui.label(RichText::new(fmt_size(f.size)).size(12.0).color(MUTED));
                });
            }
        });
    });
}

fn fmt_size(bytes: u64) -> String {
    match bytes {
        b if b >= 1_000_000 => format!("{:.1} MB", b as f64 / 1e6),
        b if b >= 1_000 => format!("{:.0} KB", b as f64 / 1e3),
        b => format!("{b} B"),
    }
}

fn fmt_duration(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

/// Closing the app removes every temp screenshot from this session, uploaded or not.
impl Drop for App {
    fn drop(&mut self) {
        screens::shutdown();
        for p in std::mem::take(&mut self.temp_shots) {
            screens::remove_temp_capture(&p);
        }
    }
}
