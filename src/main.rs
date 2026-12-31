#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod mpv;
mod theme;
use eframe::egui::{self, vec2, Color32, Key, Sense};
use egui_phosphor::regular as icon;
use egui::{containers::menu::{MenuButton, MenuConfig}, PopupCloseBehavior};
use eframe::glow::{self, HasContext};
use std::{collections::HashMap, fs, path::{Path, PathBuf}, process::Command, sync::{mpsc, Arc, Mutex}, time::{Duration, Instant, SystemTime}};

const EXT: &[&str] = &["mp4","mkv","avi","mov","wmv","flv","webm","m4v","mpg","mpeg","ts","m2ts","3gp","ogv","vob"];
const SORTS: [&str; 7] = ["Name", "Last modified", "Oldest first", "Largest", "Longest", "Shortest", "Resolution"];
const FONTS: [&str; 5] = ["Arial", "Segoe UI", "Verdana", "Times New Roman", "Consolas"];

struct Clip { path: PathBuf, size: u64, time: SystemTime }
struct Thumb { tex: Option<egui::TextureHandle>, length: String, info: String, secs: u32, pixels: u64 }
type Made = (PathBuf, Option<Vec<u8>>, String, String);
#[derive(PartialEq, Clone)]
enum View { Folder(PathBuf), List(usize), Recent }
#[derive(Clone)]
struct Cfg { theme: usize, upnext: bool, list: bool, card: f32, sub_size: f32, sub_pos: f32, font: usize }
#[derive(Clone, Copy)]
enum Act { Play, Add(usize), Fav, Rename, Unlist, Reveal, CopyFile, CopyPath, Info, Delete }

fn is_video(p: &Path) -> bool { p.extension().and_then(|e| e.to_str()).is_some_and(|e| EXT.contains(&e.to_lowercase().as_str())) }
fn name(p: &Path) -> String { p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned() }
fn hidden(p: &Path) -> bool { name(p).starts_with(['.', '$']) }
fn clock(s: f64) -> String { let s = s.max(0.0) as u64; if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) } }
fn mb(b: u64) -> String { if b >= 1 << 30 { format!("{:.2} GB", b as f64 / (1u64 << 30) as f64) } else { format!("{:.1} MB", b as f64 / (1u64 << 20) as f64) } }
fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut d: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| !hidden(p) && p.is_dir()).collect();
    d.sort_by_cached_key(|p| name(p).to_lowercase());
    d
}
/// Walks a folder and everything under it, sending one batch per folder. Stops when the receiver is dropped.
fn scan(root: PathBuf, tx: mpsc::Sender<Vec<Clip>>, ctx: egui::Context) {
    std::thread::spawn(move || {
        let mut todo = vec![root];
        while let Some(dir) = todo.pop() {
            let mut found = vec![];
            for e in fs::read_dir(dir).into_iter().flatten().flatten() {
                let (p, Ok(kind)) = (e.path(), e.file_type()) else { continue };
                if hidden(&p) || kind.is_symlink() { continue }
                if kind.is_dir() { todo.push(p) } else if is_video(&p) {
                    let m = e.metadata().ok();
                    found.push(Clip { size: m.as_ref().map_or(0, |m| m.len()), time: m.and_then(|m| m.modified().ok()).unwrap_or(SystemTime::UNIX_EPOCH), path: p });
                }
            }
            if tx.send(found).is_err() { return }
            ctx.request_repaint();
        }
        drop(tx);
        ctx.request_repaint();
    });
}
fn hide(c: &mut Command) -> &mut Command {
    #[cfg(windows)] { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
    c
}
/// Thumbnails are kept on disk as small JPEGs, so a folder opens instantly the second time.
fn thumbnail(p: &Path, cache: &Path) -> Made {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let m = fs::metadata(p).ok();
    (p, m.as_ref().map(|m| m.len()), m.and_then(|m| m.modified().ok())).hash(&mut h);
    let base = cache.join(format!("{:016x}", h.finish()));
    let (jpg, txt) = (base.with_extension("jpg"), base.with_extension("txt"));
    if let (Ok(img), Ok(t)) = (image::open(&jpg), fs::read_to_string(&txt)) {
        let (length, info) = t.split_once('\n').unwrap_or((&t, ""));
        return (p.into(), Some(img.to_rgba8().into_raw()), length.into(), info.into())
    }
    let (mut length, mut info) = (String::new(), String::new());
    for at in ["5", "0"] {
        let mut c = Command::new("ffmpeg");
        c.args(["-nostdin", "-hide_banner", "-threads", "1", "-ss", at, "-i"]).arg(p).args(["-frames:v", "1", "-vf",
            "scale=320:180:force_original_aspect_ratio=decrease,pad=320:180:(ow-iw)/2:(oh-ih)/2", "-f", "rawvideo", "-pix_fmt", "rgba", "-"]);
        // No console window, and below-normal priority so playback comes first.
        #[cfg(windows)] { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_4000); }
        let Ok(out) = c.output() else { break };
        let log = String::from_utf8_lossy(&out.stderr);
        info = log.lines().take_while(|l| !l.starts_with("Output #")).map(str::trim).filter(|l| (l.starts_with("Stream #") && !l.contains(" -> ")) || l.starts_with("Duration")).collect::<Vec<_>>().join("\n");
        if let Some(d) = log.split("Duration: ").nth(1) { length = d.chars().take_while(|c| *c != '.' && *c != ',').collect(); }
        if out.stdout.len() == 320 * 180 * 4 {
            if let Some(img) = image::RgbaImage::from_raw(320, 180, out.stdout.clone()) {
                let _ = image::DynamicImage::ImageRgba8(img).to_rgb8().save(&jpg);
                let _ = fs::write(&txt, format!("{length}\n{info}"));
            }
            return (p.into(), Some(out.stdout), length, info)
        }
    }
    (p.into(), None, length, info)
}
fn resolution(info: &str) -> Option<(u32, u32)> {
    info.split([' ', ',']).filter_map(|t| t.split_once('x')).filter_map(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))).find(|(w, h)| *w >= 16 && *h >= 16)
}
fn fonts(ctx: &egui::Context) {
    let mut f = egui::FontDefinitions::default();
    if let Ok(bytes) = fs::read("C:\\Windows\\Fonts\\segoeui.ttf") {
        f.font_data.insert("segoe".into(), Arc::new(egui::FontData::from_owned(bytes)));
        f.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "segoe".into());
    }
    egui_phosphor::add_to_fonts(&mut f, egui_phosphor::Variant::Regular);
    ctx.set_fonts(f);
}
fn popup(ui: &mut egui::Ui, label: impl Into<egui::WidgetText>, add: impl FnOnce(&mut egui::Ui)) {
    MenuButton::new(label.into()).config(MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside)).ui(ui, add);
}
fn request<'a>(thumbs: &'a mut HashMap<PathBuf, Thumb>, ask: &mpsc::Sender<PathBuf>, p: &Path, cloud: &[PathBuf]) -> &'a Thumb {
    thumbs.entry(p.into()).or_insert_with(|| { if !cloud.iter().any(|c| p.starts_with(c)) { let _ = ask.send(p.into()); } Thumb { tex: None, length: String::new(), info: String::new(), secs: 0, pixels: 0 } })
}
/// Lists drive letters without touching the drives, so a slow one cannot stall start-up.
fn drives() -> Vec<PathBuf> {
    #[cfg(windows)] {
        #[link(name = "kernel32")] unsafe extern "system" { fn GetLogicalDrives() -> u32; }
        let mask = unsafe { GetLogicalDrives() };
        return (0..26).filter(|i| mask & (1 << i) != 0).map(|i| PathBuf::from(format!("{}:\\", (b'A' + i) as char))).collect();
    }
    #[allow(unreachable_code)] Vec::new()
}
fn section(ui: &mut egui::Ui, text: &str) {
    let color = ui.visuals().hyperlink_color;
    ui.label(egui::RichText::new(text).small().strong().color(color));
}
fn ease(t: f32) -> f32 { 1.0 - (1.0 - t).powi(3) }
fn bar(ui: &egui::Ui, pic: egui::Rect, done: f32) {
    let line = egui::Rect::from_min_max(pic.left_bottom() - vec2(-6.0, 7.0), pic.right_bottom() - vec2(6.0, 3.0));
    ui.painter().rect_filled(line, 2.0, Color32::from_black_alpha(170));
    ui.painter().rect_filled(line.with_max_x(line.left() + line.width() * done.clamp(0.0, 1.0)), 2.0, ui.visuals().hyperlink_color);
}
/// Moves or copies files without ever overwriting one that already exists.
fn transfer(from: &Path, to: &Path, moving: bool) -> Result<(), String> {
    if to.exists() { return Err(format!("{} already exists", name(to))) }
    if moving && fs::rename(from, to).is_ok() { return Ok(()) }
    if let Err(e) = fs::copy(from, to) { let _ = fs::remove_file(to); return Err(e.to_string()) }
    if moving { fs::remove_file(from).map_err(|e| format!("copied, but the original stayed: {e}"))? }
    Ok(())
}
impl Drop for App { fn drop(&mut self) { self.save_progress() } }
type SharedFbo = Arc<Mutex<Option<(glow::Framebuffer, glow::Texture, i32, i32)>>>;
/// Lets mpv draw on the GPU into an off-screen buffer, then copies it into the video area.
fn gl_video(rect: egui::Rect, video: mpv::GlRender, buffer: SharedFbo) -> egui::PaintCallback {
    let draw = eframe::egui_glow::CallbackFn::new(move |info, painter| {
        let (gl, vp) = (painter.gl(), info.viewport_in_pixels());
        let (w, h) = (vp.width_px.max(1), vp.height_px.max(1));
        let mut slot = buffer.lock().unwrap();
        // SAFETY: called by the painter with its GL context current.
        unsafe {
            if slot.is_none_or(|s| (s.2, s.3) != (w, h)) {
                if let Some((f, t, ..)) = slot.take() { gl.delete_framebuffer(f); gl.delete_texture(t); }
                let (Ok(f), Ok(t)) = (gl.create_framebuffer(), gl.create_texture()) else { return };
                gl.bind_texture(glow::TEXTURE_2D, Some(t));
                gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, w, h, 0, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(None));
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
                gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(t), 0);
                *slot = Some((f, t, w, h));
            }
            let Some((f, ..)) = *slot else { return };
            video.draw(f.0.get(), w, h);
            gl.disable(glow::SCISSOR_TEST);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(f));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, painter.intermediate_fbo());
            gl.blit_framebuffer(0, 0, w, h, vp.left_px, vp.from_bottom_px, vp.left_px + w, vp.from_bottom_px + h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
            gl.enable(glow::SCISSOR_TEST);
            gl.bind_framebuffer(glow::FRAMEBUFFER, painter.intermediate_fbo());
        }
    });
    egui::PaintCallback { rect, callback: Arc::new(draw) }
}
struct App {
    mpv: mpv::Mpv, data: PathBuf, roots: Vec<PathBuf>, tree: HashMap<PathBuf, Vec<PathBuf>>,
    pins: Vec<PathBuf>, lists: Vec<(String, Vec<PathBuf>)>, new_list: String,
    view: View, clips: Vec<Clip>, scanning: Option<mpsc::Receiver<Vec<Clip>>>, shown: Vec<PathBuf>, dirty: bool, sort: usize, reverse: bool, search: String,
    queue: Vec<PathBuf>, at: usize, playing: bool, ended: bool, frame: Option<egui::TextureHandle>, buf: Vec<u8>, size: [usize; 2],
    thumbs: HashMap<PathBuf, Thumb>, ask: mpsc::Sender<PathBuf>, got: mpsc::Receiver<Made>,
    sel: Option<PathBuf>, confirm: Option<Vec<PathBuf>>, deleting: Option<(Vec<PathBuf>, Instant)>, osd: (String, Instant), full: bool, moved: Instant, panel: bool,
    cfg: Cfg, recent: Vec<PathBuf>, meta: Option<(PathBuf, u64, Option<SystemTime>)>, shuffle: bool, mini: bool, looping: bool, bass: bool,
    cloud: Vec<PathBuf>, tree_tx: mpsc::Sender<(PathBuf, Vec<PathBuf>)>, tree_rx: mpsc::Receiver<(PathBuf, Vec<PathBuf>)>, fade: (usize, Instant), focus_search: bool, fbo: SharedFbo, hover: Option<(PathBuf, Instant)>, preview: Vec<egui::TextureHandle>, incoming: Option<mpsc::Receiver<Vec<u8>>>, logo: egui::TextureHandle, tab: usize, pic: [i32; 4], progress: HashMap<PathBuf, f32>, saved: Instant,
    marked: std::collections::HashSet<PathBuf>, rename: Option<(PathBuf, String)>, job: Option<mpsc::Receiver<Vec<(PathBuf, PathBuf, Result<(), String>)>>>, moving: bool, bar_h: f32, chapters: (f64, Vec<f64>), loading: std::collections::HashSet<PathBuf>,
}
impl App {
    fn new(cc: &eframe::CreationContext) -> Result<Self, String> {
        let home = PathBuf::from(std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).unwrap_or_else(|| ".".into()));
        let data = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home.join(".config")).join("rustplayer");
        fs::create_dir_all(data.join("resume")).map_err(|e| e.to_string())?;
        let gl = if data.join("cpu-video").exists() { None } else { cc.get_proc_address };
        let mpv = mpv::Mpv::new(&data.join("resume").to_string_lossy(), gl)?;
        let cache = data.join("thumbs");
        fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
        eprintln!("video drawing: {}", if mpv.gpu { "GPU" } else { "CPU" });
        let (ask, rx) = mpsc::channel::<PathBuf>();
        let (tx, got) = mpsc::channel();
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..2 {
            let (rx, tx, ctx, cache) = (rx.clone(), tx.clone(), cc.egui_ctx.clone(), cache.clone());
            std::thread::spawn(move || loop {
                let next = rx.lock().unwrap().recv();
                let Ok(p) = next else { break };
                if tx.send(thumbnail(&p, &cache)).is_err() { break }
                ctx.request_repaint();
            });
        }
        let mut roots = vec![home.clone()];
        if cfg!(windows) { roots.extend(drives()) } else { roots.push("/".into()) }
        let read = |f: &str| fs::read_to_string(data.join(f)).unwrap_or_default();
        let pins = read("pins.txt").lines().map(PathBuf::from).collect();
        let mut lists: Vec<(String, Vec<PathBuf>)> = vec![];
        for line in read("lists.txt").lines() {
            if let Some(n) = line.strip_prefix('#') { lists.push((n.into(), vec![])) } else if let Some(l) = lists.last_mut() { l.1.push(line.into()) }
        }
        if !data.join("lists.txt").exists() {
            let old: Vec<PathBuf> = read("playlist.m3u").lines().map(PathBuf::from).collect();
            if !old.is_empty() { lists.push(("My playlist".into(), old)) }
        }
        let mut cfg = Cfg { theme: 0, upnext: true, list: false, card: 230.0, sub_size: 1.0, sub_pos: 100.0, font: 0 };
        for (k, v) in read("settings.txt").lines().filter_map(|l| l.split_once('=')) {
            let n: f32 = v.parse().unwrap_or(0.0);
            match k { "theme" => cfg.theme = (n as usize).min(15), "upnext" => cfg.upnext = n == 1.0, "list" => cfg.list = n == 1.0, "card" => cfg.card = n.clamp(170.0, 420.0),
                "sub_size" => cfg.sub_size = n.clamp(0.3, 3.0), "sub_pos" => cfg.sub_pos = n.clamp(0.0, 150.0), "font" => cfg.font = (n as usize).min(4), _ => {} }
        }
        let recent = read("recent.txt").lines().map(PathBuf::from).collect();
        fonts(&cc.egui_ctx);
        theme::apply(&cc.egui_ctx, cfg.theme, cfg.theme, 1.0);
        let fade = (cfg.theme, Instant::now());
        let cloud = read("cloud.txt").lines().map(PathBuf::from).collect();
        let (tree_tx, tree_rx) = mpsc::channel();
        let logo = cc.egui_ctx.load_texture("logo", egui::ColorImage::from_rgba_unmultiplied([128, 128], include_bytes!("../assets/icon.rgba")), egui::TextureOptions::LINEAR);
        let progress = read("progress.txt").lines().filter_map(|l| l.split_once('\t')).filter_map(|(f, p)| Some((p.into(), f.parse().ok()?))).collect();
        let ctx = cc.egui_ctx.clone();
        mpv.on_wake(move || ctx.request_repaint());
        let pics = home.join("Pictures");
        mpv.cmd(&["set", "screenshot-directory", &pics.to_string_lossy()]);
        mpv.cmd(&["set", "sub-ass-override", "force"]);
        mpv.cmd(&["set", "sub-scale", &cfg.sub_size.to_string()]);
        mpv.cmd(&["set", "sub-pos", &cfg.sub_pos.to_string()]);
        mpv.cmd(&["set", "sub-font", FONTS[cfg.font]]);
        let start = home.join("Videos");
        let mut app = App { mpv, data, roots, tree: HashMap::new(), pins, lists, new_list: String::new(), view: View::List(usize::MAX), clips: vec![],
            scanning: None, shown: vec![], dirty: true, sort: 0, reverse: false, search: String::new(), queue: vec![], at: 0, playing: false, ended: false,
            frame: None, buf: vec![], size: [0, 0], thumbs: HashMap::new(), ask, got, sel: None, confirm: None, deleting: None,
            osd: (String::new(), Instant::now()), full: false, moved: Instant::now(), panel: true, cfg, recent, meta: None, shuffle: false, mini: false, looping: false, bass: false, cloud, tree_tx, tree_rx, fade, focus_search: false, fbo: Default::default(), hover: None, preview: vec![], incoming: None, logo, tab: 0, pic: [0; 4], progress, saved: Instant::now(), marked: Default::default(), rename: None, job: None, moving: false, bar_h: 90.0, chapters: (0.0, vec![]), loading: Default::default() };
        app.show(View::Folder(if start.is_dir() { start } else { home }), &cc.egui_ctx);
        if let Some(p) = std::env::args_os().nth(1) { app.open(p.into(), &cc.egui_ctx) }
        Ok(app)
    }
    fn show(&mut self, view: View, ctx: &egui::Context) {
        self.clips.clear();
        self.scanning = None;
        if let View::Folder(p) = &view {
            let (tx, rx) = mpsc::channel();
            scan(p.clone(), tx, ctx.clone());
            self.scanning = Some(rx);
        }
        self.marked.clear();
        (self.view, self.dirty) = (view, true);
        self.search.clear();
    }
    fn open(&mut self, p: PathBuf, ctx: &egui::Context) {
        if p.is_dir() { self.show(View::Folder(p), ctx) } else if is_video(&p) { self.play(vec![p], 0) }
    }
    fn refresh_shown(&mut self) {
        let q = self.search.to_lowercase();
        self.shown = match &self.view {
            View::Folder(_) => {
                let t = &self.thumbs;
                let secs = |p: &Path| t.get(p).map_or(0, |t| t.secs);
                self.clips.sort_by_cached_key(|c| name(&c.path).to_lowercase());
                match self.sort {
                    1 => self.clips.sort_by(|a, b| b.time.cmp(&a.time)),
                    2 => self.clips.sort_by_key(|c| c.time),
                    3 => self.clips.sort_by(|a, b| b.size.cmp(&a.size)),
                    4 => self.clips.sort_by_key(|c| std::cmp::Reverse(secs(&c.path))),
                    5 => self.clips.sort_by_key(|c| match secs(&c.path) { 0 => u32::MAX, n => n }),
                    6 => self.clips.sort_by_key(|c| std::cmp::Reverse(t.get(&c.path).map_or(0, |t| t.pixels))),
                    _ => {}
                }
                // Length and resolution are only known once each clip has been read.
                if self.sort >= 4 { for c in &self.clips { request(&mut self.thumbs, &self.ask, &c.path, &self.cloud); } }
                self.clips.iter().map(|c| c.path.clone()).collect()
            }
            View::List(i) => self.lists.get(*i).map_or(vec![], |l| l.1.clone()),
            View::Recent => self.recent.clone(),
        };
        self.shown.retain(|p| name(p).to_lowercase().contains(&q));
        if self.reverse { self.shown.reverse() }
        self.dirty = false;
    }
    fn save_progress(&self) {
        let text: String = self.recent.iter().filter_map(|p| Some(format!("{}\t{}\n", self.progress.get(p)?, p.to_string_lossy()))).collect();
        let _ = fs::write(self.data.join("progress.txt"), text);
    }
    fn start_job(&mut self, pairs: Vec<(PathBuf, PathBuf)>, moving: bool, ctx: &egui::Context) {
        // The player must let go of a file before it can be moved.
        if moving && self.playing && pairs.iter().any(|x| self.queue.get(self.at) == Some(&x.0)) { self.close(); self.set_full(ctx, false) }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            let done = pairs.into_iter().map(|(a, b)| { let res = transfer(&a, &b, moving); (a, b, res) }).collect();
            let _ = tx.send(done);
            ctx.request_repaint();
        });
        (self.job, self.moving) = (Some(rx), moving);
        self.say("Working…");
    }
    fn say(&mut self, text: impl Into<String>) { self.osd = (text.into(), Instant::now()) }
    fn play(&mut self, queue: Vec<PathBuf>, at: usize) {
        let Some(p) = queue.get(at).cloned() else { return };
        if self.playing { self.mpv.cmd(&["write-watch-later-config"]) }
        self.mpv.forget();
        // Keep RAM low for local files; read far ahead on cloud drives.
        let far = self.cloud.iter().any(|c| p.starts_with(c));
        for (k, v) in [("cache", if far { "yes" } else { "auto" }), ("demuxer-max-bytes", if far { "256MiB" } else { "48MiB" }),
            ("demuxer-max-back-bytes", "16MiB"), ("demuxer-readahead-secs", if far { "120" } else { "5" }), ("cache-pause-wait", if far { "4" } else { "1" })] {
            self.mpv.cmd(&["set", k, v]);
        }
        self.mpv.cmd(&["loadfile", &p.to_string_lossy()]);
        self.mpv.cmd(&["set", "pause", "no"]);
        self.recent.retain(|x| *x != p);
        self.recent.insert(0, p.clone());
        self.recent.truncate(200);
        let text: Vec<_> = self.recent.iter().map(|p| p.to_string_lossy()).collect();
        let _ = fs::write(self.data.join("recent.txt"), text.join("\n"));
        self.say(name(&p));
        self.sel = Some(p);
        (self.queue, self.at, self.playing, self.frame, self.ended) = (queue, at, true, None, true);
    }
    fn step(&mut self, by: isize) {
        let n = self.at as isize + by;
        if n >= 0 && (n as usize) < self.queue.len() { self.play(self.queue.clone(), n as usize) }
    }
    fn close(&mut self) { self.mpv.cmd(&["write-watch-later-config"]); self.mpv.cmd(&["stop"]); self.playing = false; self.frame = None; }
    fn seek_to(&mut self, t: f64) {
        let len = self.mpv.num("duration");
        let t = t.clamp(0.0, len.max(0.0));
        self.mpv.cmd(&["seek", &t.to_string(), "absolute"]);
        self.say(format!("{} / {}", clock(t), clock(len)));
    }
    fn skip(&mut self, by: f64) { if self.playing { self.seek_to(self.mpv.num("time-pos") + by) } }
    fn volume(&mut self, v: f64) {
        let v = v.clamp(0.0, 130.0).round();
        self.mpv.cmd(&["set", "volume", &v.to_string()]);
        self.mpv.cmd(&["set", "mute", "no"]);
        self.say(format!("Volume {v}%"));
    }
    fn persist(&self) {
        let pins: Vec<_> = self.pins.iter().map(|p| p.to_string_lossy()).collect();
        let _ = fs::write(self.data.join("pins.txt"), pins.join("\n"));
        let mut text = String::new();
        for (n, items) in &self.lists {
            text += &format!("#{n}\n");
            for p in items { text += &format!("{}\n", p.to_string_lossy()) }
        }
        let _ = fs::write(self.data.join("lists.txt"), text);
        let c = &self.cfg;
        let _ = fs::write(self.data.join("settings.txt"), format!("upnext={}\ntheme={}\nlist={}\ncard={}\nsub_size={}\nsub_pos={}\nfont={}", c.upnext as u8, c.theme, c.list as u8, c.card, c.sub_size, c.sub_pos, c.font));
    }
    fn set_full(&mut self, ctx: &egui::Context, on: bool) { self.full = on; self.moved = Instant::now(); ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on)); }
    fn act(&mut self, act: Act, p: PathBuf, ctx: &egui::Context) {
        match act {
            Act::Play => { let at = self.shown.iter().position(|x| *x == p).unwrap_or(0); self.play(self.shown.clone(), at) }
            Act::Add(i) => { if let Some(l) = self.lists.get_mut(i) { if !l.1.contains(&p) { l.1.push(p) } } self.persist(); self.dirty = true }
            Act::Fav => {
                let i = self.lists.iter().position(|l| l.0 == "Favourites").unwrap_or_else(|| { self.lists.push(("Favourites".into(), vec![])); self.lists.len() - 1 });
                self.act(Act::Add(i), p, ctx)
            }
            Act::Unlist => { if let View::List(i) = self.view { if let Some(l) = self.lists.get_mut(i) { l.1.retain(|x| *x != p) } } self.persist(); self.dirty = true }
            Act::Reveal => {
                #[cfg(windows)] { use std::os::windows::process::CommandExt; let _ = Command::new("explorer").raw_arg(format!("/select,\"{}\"", p.display())).spawn(); }
                #[cfg(target_os = "macos")] { let _ = Command::new("open").arg("-R").arg(&p).spawn(); }
                #[cfg(all(unix, not(target_os = "macos")))] { let _ = Command::new("xdg-open").arg(p.parent().unwrap_or(&p)).spawn(); }
            }
            Act::CopyFile => {
                // The path goes through an environment variable so odd file names cannot break the script.
                let ok = hide(Command::new("powershell").args(["-NoProfile", "-Command", "Set-Clipboard -LiteralPath $env:RP_FILE"]).env("RP_FILE", &p)).spawn().is_ok();
                self.say(if ok { "File copied" } else { "Copy failed" });
            }
            Act::CopyPath => { ctx.copy_text(p.to_string_lossy().into_owned()); self.say("Path copied") }
            Act::Info => { self.sel = Some(p); self.panel = true }
            Act::Delete => self.confirm = Some(vec![p]),
            Act::Rename => { let n = name(&p); self.rename = Some((p, n)) }
        }
    }
    fn delete_now(&mut self, p: &Path) {
        if let Err(e) = trash::delete(p) { self.say(format!("Delete failed: {e}")); return }
        self.clips.retain(|c| c.path != p);
        for l in &mut self.lists { l.1.retain(|x| x != p) }
        self.recent.retain(|x| x != p);
        if let Some(i) = self.queue.iter().position(|x| x == p) { self.queue.remove(i); if i < self.at { self.at -= 1 } }
        if self.sel.as_deref() == Some(p) { self.sel = None }
        self.persist();
        self.dirty = true;
        self.say("Moved to Recycle Bin");
    }
    fn folder_row(&mut self, ui: &mut egui::Ui, p: &Path, label: String, go: &mut Option<View>) {
        let on = matches!(&self.view, View::Folder(f) if f == p);
        let r = ui.selectable_label(on, label).on_hover_text(p.display().to_string());
        if r.clicked() { *go = Some(View::Folder(p.into())) }
        let pinned = self.pins.iter().any(|x| x == p);
        r.context_menu(|ui| {
            if ui.button(if pinned { "Unpin" } else { "Pin folder" }).clicked() {
                if pinned { self.pins.retain(|x| x != p) } else { self.pins.push(p.into()) }
                self.persist();
                ui.close();
            }
            let mut far = self.cloud.iter().any(|x| x == p);
            if ui.checkbox(&mut far, "Cloud drive (no thumbnails, big buffer)").changed() {
                if far { self.cloud.push(p.into()) } else { self.cloud.retain(|x| x != p) }
                let text: Vec<_> = self.cloud.iter().map(|p| p.to_string_lossy()).collect();
                let _ = fs::write(self.data.join("cloud.txt"), text.join("\n"));
                self.thumbs.clear();
                ui.close();
            }
        });
    }
    fn node(&mut self, ui: &mut egui::Ui, p: &Path, go: &mut Option<View>) {
        let id = ui.make_persistent_id(p);
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
            .show_header(ui, |ui| { let n = if p.file_name().is_none() { p.display().to_string() } else { name(p) }; self.folder_row(ui, p, format!("{}  {n}", icon::FOLDER), go) })
            .body(|ui| match self.tree.get(p).cloned() {
                Some(subs) => for s in subs { self.node(ui, &s, go) },
                None => {
                    ui.spinner();
                    if self.loading.insert(p.into()) {
                        let (tx, dir, ctx) = (self.tree_tx.clone(), p.to_path_buf(), ui.ctx().clone());
                        std::thread::spawn(move || { let found = subdirs(&dir); let _ = tx.send((dir, found)); ctx.request_repaint(); });
                    }
                }
            });
    }
    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let mut go = None;
        egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            ui.horizontal(|ui| {
                section(ui, "PINNED");
                if ui.button(format!("{} Add folder", icon::FOLDER_PLUS)).clicked() {
                    if let Some(p) = rfd::FileDialog::new().pick_folder() { if !self.pins.contains(&p) { self.pins.push(p.clone()); self.persist(); } go = Some(View::Folder(p)) }
                }
            });
            if self.pins.is_empty() { ui.weak("Right-click a folder to pin it"); }
            for p in self.pins.clone() { self.folder_row(ui, &p, format!("{}  {}", icon::PUSH_PIN, name(&p)), &mut go) }
            ui.add_space(6.0);
            ui.separator();
            section(ui, "PLAYLISTS");
            if ui.selectable_label(self.view == View::Recent, format!("{}  Recently played", icon::CLOCK)).clicked() { go = Some(View::Recent) }
            let mut drop_list = None;
            for (i, (n, items)) in self.lists.iter().enumerate() {
                let r = ui.selectable_label(self.view == View::List(i), format!("{n}  ({})", items.len()));
                if r.clicked() { go = Some(View::List(i)) }
                r.context_menu(|ui| if ui.button("Delete playlist").clicked() { drop_list = Some(i); ui.close(); });
            }
            if let Some(i) = drop_list {
                self.lists.remove(i);
                self.persist();
                if let View::List(_) = self.view { go = Some(View::List(usize::MAX)) }
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.new_list).hint_text("New playlist").desired_width(130.0));
                if ui.button("➕").clicked() && !self.new_list.trim().is_empty() {
                    self.lists.push((self.new_list.trim().replace(['\n', '\r'], " "), vec![]));
                    self.new_list.clear();
                    self.persist();
                }
            });
            ui.add_space(6.0);
            ui.separator();
            section(ui, "FOLDERS");
            for r in self.roots.clone() { self.node(ui, &r, &mut go) }
        });
        if let Some(v) = go { self.show(v, ui.ctx()) }
    }
    fn up_next(&mut self, ui: &mut egui::Ui) {
        section(ui, "UP NEXT");
        let mut jump = None;
        for (i, q) in self.queue.iter().enumerate().skip(self.at).take(8) {
            let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::click());
            if !ui.is_rect_visible(rect) { continue }
            let t = request(&mut self.thumbs, &self.ask, q, &self.cloud);
            let v = ui.visuals();
            let fg = v.strong_text_color();
            let bg = if i == self.at { v.selection.bg_fill } else if r.hovered() { v.widgets.hovered.weak_bg_fill } else { v.faint_bg_color };
            ui.painter().rect_filled(rect, theme::RADIUS, bg);
            let pic = egui::Rect::from_min_size(rect.min + vec2(5.0, 5.0), vec2(92.0, 52.0));
            ui.painter().rect_filled(pic, 6.0, Color32::BLACK);
            if let Some(tex) = &t.tex { egui::Image::new((tex.id(), pic.size())).corner_radius(6.0).paint_at(ui, pic) }
            let mut job = egui::text::LayoutJob::simple_singleline(name(q), egui::FontId::proportional(14.0), fg);
            job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - 112.0).max(20.0));
            let title = ui.painter().layout_job(job);
            ui.painter().galley(pic.right_top() + vec2(9.0, 6.0), title, fg);
            ui.painter().text(pic.right_bottom() + vec2(9.0, -6.0), egui::Align2::LEFT_BOTTOM, &t.length, egui::FontId::proportional(13.0), ui.visuals().weak_text_color());
            if r.clicked() { jump = Some(i) }
        }
        if let Some(i) = jump { self.play(self.queue.clone(), i) }
    }
    fn details(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| for (i, t) in ["Queue", "Chapters", "Picture", "Details"].iter().enumerate() { ui.selectable_value(&mut self.tab, i, *t); });
        ui.separator();
        if self.tab < 3 {
            egui::ScrollArea::vertical().id_salt("tabs").auto_shrink(false).show(ui, |ui| match self.tab {
                0 => if self.playing { self.up_next(ui) } else { ui.weak("Nothing is playing"); },
                1 => {
                    if !self.playing || self.chapters.1.is_empty() { ui.weak("No chapters"); return }
                    for (i, t) in self.chapters.1.clone().into_iter().enumerate() { if ui.button(format!("Chapter {}   {}", i + 1, clock(t))).clicked() { self.seek_to(t) } }
                }
                _ => {
                    for (i, key) in ["brightness", "contrast", "saturation", "gamma"].iter().enumerate() {
                        ui.label(*key);
                        if ui.add(egui::Slider::new(&mut self.pic[i], -100..=100)).changed() { self.mpv.cmd(&["set", key, &self.pic[i].to_string()]) }
                    }
                    if ui.button("Reset").clicked() { self.pic = [0; 4]; for key in ["brightness", "contrast", "saturation", "gamma"] { self.mpv.cmd(&["set", key, "0"]) } }
                }
            });
            return
        }
        egui::ScrollArea::vertical().id_salt("right").auto_shrink(false).show(ui, |ui| {
            let Some(p) = self.sel.clone() else { ui.weak("Click a clip to see its details"); return };
            section(ui, "DETAILS");
            ui.add(egui::Label::new(egui::RichText::new(name(&p)).strong()).wrap());
            let known = self.clips.iter().find(|c| c.path == p).map(|c| (c.size, Some(c.time)));
            if self.meta.as_ref().is_none_or(|m| m.0 != p) {
                let far = self.cloud.iter().any(|c| p.starts_with(c));
                let m = known.or_else(|| if far { None } else { fs::metadata(&p).ok().map(|m| (m.len(), m.modified().ok())) });
                let (size, time) = m.unwrap_or((0, None));
                self.meta = Some((p.clone(), size, time));
            }
            let t = self.thumbs.get(&p);
            if let Some(tex) = t.and_then(|t| t.tex.as_ref()) { ui.add(egui::Image::new((tex.id(), vec2(ui.available_width(), ui.available_width() * 0.5625))).corner_radius(theme::RADIUS)); }
            let (size, time) = self.meta.as_ref().map_or((0, None), |m| (m.1, m.2));
            let rows = [
                ("Size", mb(size)),
                ("Modified", time.map_or("-".into(), |t| chrono::DateTime::<chrono::Local>::from(t).format("%d %b %Y, %H:%M").to_string())),
                ("Duration", t.map_or("-".into(), |t| t.length.clone())),
                ("Resolution", t.and_then(|t| resolution(&t.info)).map_or("-".into(), |(w, h)| format!("{w} × {h}"))),
                ("Type", p.extension().map_or("-".into(), |e| e.to_string_lossy().to_uppercase())),
            ];
            egui::Grid::new("meta").striped(true).num_columns(2).min_row_height(28.0).show(ui, |ui| for (k, v) in rows { ui.weak(k); ui.label(v); ui.end_row(); });
            ui.add(egui::Label::new(egui::RichText::new(p.display().to_string()).small().weak()).wrap());
            if let Some(t) = t { ui.collapsing("Streams", |ui| ui.label(egui::RichText::new(&t.info).small())); }
        });
    }
    fn tracks(&mut self, ui: &mut egui::Ui, kind: &str, prop: &str, title: &str) {
        popup(ui, title, |ui| {
            if kind == "sub" { self.sub_style(ui) }
            let mut found = false;
            for i in 0..self.mpv.num("track-list/count") as usize {
                let get = |k: &str| self.mpv.get(&format!("track-list/{i}/{k}"));
                if get("type").as_deref() != Some(kind) { continue }
                found = true;
                let id = get("id").unwrap_or_default();
                let label = format!("{id}. {} {}", get("lang").unwrap_or_else(|| "unknown".into()), get("title").unwrap_or_default());
                if ui.selectable_label(get("selected").as_deref() == Some("yes"), label).clicked() { self.mpv.cmd(&["set", prop, &id]); ui.close(); }
            }
            if !found { ui.weak("Empty"); } else if kind == "sub" && ui.button("Off").clicked() { self.mpv.cmd(&["set", prop, "no"]); ui.close(); }
        });
    }
    fn sub_style(&mut self, ui: &mut egui::Ui) {
        let mut c = self.cfg.clone();
        ui.add(egui::Slider::new(&mut c.sub_size, 0.3..=3.0).text("Size"));
        ui.add(egui::Slider::new(&mut c.sub_pos, 0.0..=150.0).integer().text("Position (100 = bottom)"));
        egui::ComboBox::from_label("Font").selected_text(FONTS[c.font]).show_ui(ui, |ui| for (i, f) in FONTS.iter().enumerate() { ui.selectable_value(&mut c.font, i, *f); });
        if c.sub_size != self.cfg.sub_size || c.sub_pos != self.cfg.sub_pos || c.font != self.cfg.font {
            self.mpv.cmd(&["set", "sub-scale", &c.sub_size.to_string()]);
            self.mpv.cmd(&["set", "sub-pos", &c.sub_pos.to_string()]);
            self.mpv.cmd(&["set", "sub-font", FONTS[c.font]]);
            self.cfg = c;
            self.persist();
        }
        ui.horizontal(|ui| {
            ui.label("Delay");
            if ui.button("−0.5 s").clicked() { self.mpv.cmd(&["add", "sub-delay", "-0.5"]) }
            if ui.button("+0.5 s").clicked() { self.mpv.cmd(&["add", "sub-delay", "0.5"]) }
        });
        if ui.button("Load subtitle file…").clicked() {
            if let Some(f) = rfd::FileDialog::new().add_filter("Subtitles", &["srt", "ass", "ssa", "vtt", "sub"]).pick_file() { self.mpv.cmd(&["sub-add", &f.to_string_lossy()]) }
        }
        ui.separator();
    }
    fn tools(&mut self, ui: &mut egui::Ui) {
        popup(ui, format!("{} Tools", icon::SLIDERS), |ui| {
            let run = |ui: &mut egui::Ui, label: &str, cmd: &[&str]| if ui.button(label).clicked() { self.mpv.cmd(cmd) };
            ui.horizontal(|ui| { run(ui, "Set A / B repeat", &["ab-loop"]); run(ui, "Skip intro +85 s", &["seek", "85"]) });
            ui.horizontal(|ui| { run(ui, "◀ Frame", &["frame-back-step"]); run(ui, "Frame ▶", &["frame-step"]); run(ui, "Screenshot", &["screenshot"]) });
            ui.horizontal(|ui| { run(ui, "◀ Chapter", &["add", "chapter", "-1"]); run(ui, "Chapter ▶", &["add", "chapter", "1"]) });
            ui.horizontal(|ui| { run(ui, "Audio −0.1 s", &["add", "audio-delay", "-0.1"]); run(ui, "Audio +0.1 s", &["add", "audio-delay", "0.1"]) });
            ui.horizontal(|ui| { run(ui, "Brighter", &["add", "brightness", "5"]); run(ui, "Darker", &["add", "brightness", "-5"]); run(ui, "Contrast +", &["add", "contrast", "5"]); run(ui, "Contrast −", &["add", "contrast", "-5"]) });
            ui.horizontal(|ui| { run(ui, "Zoom +", &["add", "video-zoom", "0.1"]); run(ui, "Zoom −", &["add", "video-zoom", "-0.1"]); run(ui, "Crop to fill", &["cycle-values", "panscan", "1", "0"]); run(ui, "Rotate", &["cycle-values", "video-rotate", "90", "180", "270", "0"]) });
            if ui.button("Reset picture").clicked() { for p in ["brightness", "contrast", "video-zoom", "panscan", "video-rotate"] { self.mpv.cmd(&["set", p, "0"]) } }
            if ui.checkbox(&mut self.looping, "Loop this clip").changed() { self.mpv.cmd(&["set", "loop-file", if self.looping { "inf" } else { "no" }]) }
            ui.checkbox(&mut self.shuffle, "Shuffle");
            if ui.checkbox(&mut self.cfg.upnext, "Up Next in full screen (mouse to left edge)").changed() { self.persist() }
            if ui.checkbox(&mut self.bass, "Bass boost").changed() { self.mpv.cmd(&["set", "af", if self.bass { "lavfi=[bass=g=8]" } else { "" }]) }
            ui.weak(if self.mpv.gpu { "Video drawing: GPU" } else { "Video drawing: CPU" });
            // A marker file, because mpv is set up before the other settings are read.
            let marker = self.data.join("cpu-video");
            let mut gpu = !marker.exists();
            if ui.checkbox(&mut gpu, "GPU video (restart to apply)").changed() { let _ = if gpu { fs::remove_file(&marker) } else { fs::write(&marker, "") }; }
            if ui.button("Mini player (Esc to leave)").clicked() { let on = !self.mini; self.set_mini(ui.ctx(), on) }
        });
    }
    fn set_mini(&mut self, ctx: &egui::Context, on: bool) {
        use egui::{ViewportCommand as V, WindowLevel as L};
        self.set_full(ctx, false);
        self.mini = on;
        ctx.send_viewport_cmd(V::Maximized(!on));
        if on { ctx.send_viewport_cmd(V::InnerSize(vec2(520.0, 300.0))) }
        ctx.send_viewport_cmd(V::WindowLevel(if on { L::AlwaysOnTop } else { L::Normal }));
    }
    fn seekbar(&mut self, ui: &mut egui::Ui, pos: f64, len: f64) -> Option<f64> {
        // Chapter times are read once per clip.
        if self.chapters.0 != len {
            let count = self.mpv.get("chapter-list/count").and_then(|c| c.parse().ok()).unwrap_or(0usize);
            self.chapters = (len, (0..count).filter_map(|i| self.mpv.get(&format!("chapter-list/{i}/time"))?.parse().ok()).collect());
        }
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click_and_drag());
        let line = rect.shrink2(vec2(9.0, 7.0));
        let x = |t: f64| line.left() + line.width() * (t / len.max(0.001)).clamp(0.0, 1.0) as f32;
        let time = |px: f32| ((px - line.left()) / line.width()).clamp(0.0, 1.0) as f64 * len;
        let grow = ui.ctx().animate_bool_with_time(r.id, r.hovered() || r.dragged(), 0.15);
        let (a, b) = (ui.visuals().hyperlink_color, theme::color(theme::THEMES[self.cfg.theme].4));
        let p = ui.painter();
        p.rect_filled(line, 3.0, ui.visuals().widgets.inactive.bg_fill);
        let done = egui::Rect::from_min_max(line.min, egui::pos2(x(pos), line.bottom()));
        let end = b;
        let mut mesh = egui::Mesh::default();
        for (at, c) in [(done.left_top(), a), (done.right_top(), end), (done.right_bottom(), end), (done.left_bottom(), a)] { mesh.colored_vertex(at, c) }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        p.add(mesh);
        for c in &self.chapters.1 { p.vline(x(*c), line.y_range(), (2.0, ui.visuals().panel_fill)); }
        for (key, mark) in [("ab-loop-a", "A"), ("ab-loop-b", "B")] {
            let t = self.mpv.num(key);
            if t > 0.0 { p.text(egui::pos2(x(t), line.center().y), egui::Align2::CENTER_CENTER, mark, egui::FontId::proportional(15.0), ui.visuals().strong_text_color()); }
        }
        p.circle_filled(egui::pos2(x(pos), line.center().y), 5.0 + 3.0 * ease(grow), end);
        if let Some(at) = r.hover_pos() {
            let tip = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, r.id));
            let g = tip.layout_no_wrap(clock(time(at.x)), egui::FontId::proportional(14.0), Color32::WHITE);
            let corner = egui::pos2(at.x - g.size().x / 2.0, rect.top() - g.size().y - 8.0);
            tip.rect_filled(egui::Rect::from_min_size(corner, g.size()).expand(5.0), 6.0, Color32::from_black_alpha(220));
            tip.galley(corner, g, Color32::WHITE);
        }
        r.interact_pointer_pos().filter(|_| r.clicked() || r.dragged()).map(|at| time(at.x))
    }
    /// Glass bar floating over the video; slides and fades away when the mouse is idle.
    fn hud(&mut self, ui: &mut egui::Ui, video: egui::Rect) {
        let width = (video.width() - 24.0).min(900.0);
        let at = egui::pos2(video.center().x - width / 2.0, video.bottom() - self.bar_h - 12.0);
        let zone = egui::Rect::from_min_size(at, vec2(width, self.bar_h));
        let ctx = ui.ctx().clone();
        let show = self.mpv.flag("pause") || self.moved.elapsed() < Duration::from_millis(2500) || ui.rect_contains_pointer(zone) || egui::Popup::is_any_open(&ctx);
        let t = ease(ctx.animate_bool_with_time(egui::Id::new("hud"), show, 0.22));
        if t <= 0.01 {
            if self.full { ctx.set_cursor_icon(egui::CursorIcon::None) }
            return
        }
        let zone = zone.translate(vec2(0.0, (1.0 - t) * 18.0));
        ui.interact(zone, egui::Id::new("hud-back"), Sense::click()); // clicks on the bar must not pause
        let v = ui.visuals();
        let fill = v.panel_fill.gamma_multiply(0.88 * t);
        ui.painter().rect(zone, 14.0, fill, (1.0, v.hyperlink_color.gamma_multiply(0.45 * t)), egui::StrokeKind::Inside);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(zone.shrink2(vec2(12.0, 8.0))));
        child.set_opacity(t);
        self.controls(&mut child);
        let height = child.min_rect().height() + 16.0;
        if (height - self.bar_h).abs() > 1.0 { self.bar_h = height; ctx.request_repaint() }
    }
    fn controls(&mut self, ui: &mut egui::Ui) {
        let (pos, len) = (self.mpv.num("time-pos"), self.mpv.num("duration"));
        if let Some(t) = self.seekbar(ui, pos, len) { self.seek_to(t) }
        ui.horizontal_wrapped(|ui| {
            if ui.button(icon::SKIP_BACK).clicked() { self.step(-1) }
            let face = egui::RichText::new(if self.mpv.flag("pause") { icon::PLAY } else { icon::PAUSE }).size(20.0).color(ui.visuals().extreme_bg_color);
            let round = egui::Button::new(face).fill(ui.visuals().hyperlink_color).corner_radius(20.0).min_size(vec2(40.0, 40.0));
            if ui.add(round).clicked() { self.mpv.cmd(&["cycle", "pause"]) }
            if ui.button(icon::SKIP_FORWARD).clicked() { self.step(1) }
            ui.label(format!("{} / {}", clock(pos), clock(len)));
            ui.horizontal(|ui| {
            let mut vol = self.mpv.num("volume");
            if ui.button(if self.mpv.flag("mute") { icon::SPEAKER_X } else { icon::SPEAKER_HIGH }).clicked() { self.mpv.cmd(&["cycle", "mute"]) }
            ui.spacing_mut().slider_width = 90.0;
            if ui.add(egui::Slider::new(&mut vol, 0.0..=130.0).show_value(false).trailing_fill(true)).changed() { self.volume(vol) }
            ui.label(format!("{vol:.0}%"));
            });
            let speed = self.mpv.num("speed");
            ui.menu_button(format!("{speed:.2}×"), |ui| for s in ["0.5", "1", "1.25", "1.5", "2"] {
                if ui.button(s).clicked() { self.mpv.cmd(&["set", "speed", s]); ui.close(); }
            });
            self.tracks(ui, "sub", "sid", "Subtitles");
            self.tracks(ui, "audio", "aid", "Audio");
            self.tools(ui);
            if ui.button(icon::CORNERS_OUT).clicked() { let f = !self.full; self.set_full(ui.ctx(), f) }
            if ui.button(icon::X).clicked() { if self.mini { self.set_mini(ui.ctx(), false) } self.close(); self.set_full(ui.ctx(), false) }
        });
    }
    fn video(&mut self, ui: &mut egui::Ui, area: egui::Vec2) {
        let (rect, r) = ui.allocate_exact_size(area, Sense::click());
        ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
        let scale = ui.ctx().pixels_per_point();
        let fit = (1920.0 / (rect.width() * scale)).min(1.0) * scale;
        // Never render more pixels than the video has; the GPU does the upscaling.
        let (vw, vh) = (self.mpv.num("width") as f32, self.mpv.num("height") as f32);
        let fit = if vw > 0.0 && vh > 0.0 { fit.min((vw / rect.width()).max(vh / rect.height())) } else { fit };
        let size = [(rect.width() * fit).max(16.0) as usize, (rect.height() * fit).max(16.0) as usize];
        let fresh = self.mpv.new_frame();
        if !self.mpv.gpu && (fresh || size != self.size || self.frame.is_none()) {
            self.size = size;
            self.mpv.draw(size[0], size[1], &mut self.buf);
            let img = egui::ColorImage::from_rgba_premultiplied(size, &self.buf);
            match &mut self.frame {
                Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                None => self.frame = Some(ui.ctx().load_texture("video", img, egui::TextureOptions::LINEAR)),
            }
        }
        let cover = if self.mpv.loaded() { self.frame.as_ref() } else { self.sel.as_ref().and_then(|p| self.thumbs.get(p)).and_then(|t| t.tex.as_ref()) };
        if self.mpv.gpu && self.mpv.loaded() { ui.painter().add(gl_video(rect, self.mpv.gl_renderer(), self.fbo.clone())); }
        else if let Some(t) = cover { ui.painter().image(t.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE); }
        if self.osd.1.elapsed() < Duration::from_millis(1500) {
            let text = ui.painter().layout_no_wrap(self.osd.0.clone(), egui::FontId::proportional(22.0), Color32::WHITE);
            let at = rect.left_top() + vec2(20.0, 20.0);
            ui.painter().with_clip_rect(rect).rect_filled(egui::Rect::from_min_size(at, text.size()).expand(10.0), 8.0, Color32::from_black_alpha(180));
            ui.painter().with_clip_rect(rect).galley(at, text, Color32::WHITE);
        }
        self.hud(ui, rect);
        if r.double_clicked() { let f = !self.full; self.set_full(ui.ctx(), f) }
        if r.clicked() { self.mpv.cmd(&["cycle", "pause"]) }
        let wheel = ui.input(|i| i.raw_scroll_delta.y);
        if r.hovered() && wheel != 0.0 { self.volume(self.mpv.num("volume") + 5.0 * wheel.signum() as f64) }
    }
    /// Loads five frames for the one clip under the mouse; only those are kept in memory.
    fn preview_tick(&mut self, ctx: &egui::Context, over: Option<PathBuf>) {
        let Some(p) = over else { self.hover = None; self.preview.clear(); self.incoming = None; return };
        if self.hover.as_ref().is_none_or(|h| h.0 != p) { self.hover = Some((p.clone(), Instant::now())); self.preview.clear(); self.incoming = None; }
        ctx.request_repaint_after(Duration::from_millis(200));
        let secs = self.thumbs.get(&p).map_or(0, |t| t.secs);
        let waited = self.hover.as_ref().is_some_and(|h| h.1.elapsed() > Duration::from_millis(500));
        if self.incoming.is_none() && waited && secs > 10 && !self.cloud.iter().any(|c| p.starts_with(c)) {
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            std::thread::spawn(move || for i in 1..=5 {
                let mut c = Command::new("ffmpeg");
                c.args(["-nostdin", "-v", "error", "-threads", "1", "-ss", &(secs * i / 6).to_string(), "-i"]).arg(&p)
                    .args(["-frames:v", "1", "-vf", "scale=240:135:force_original_aspect_ratio=decrease,pad=240:135:(ow-iw)/2:(oh-ih)/2", "-f", "rawvideo", "-pix_fmt", "rgba", "-"]);
                let Ok(out) = hide(&mut c).output() else { break };
                if out.stdout.len() != 240 * 135 * 4 || tx.send(out.stdout).is_err() { break }
                ctx.request_repaint();
            });
            self.incoming = Some(rx);
        }
        while let Some(Ok(px)) = self.incoming.as_ref().map(|r| r.try_recv()) {
            self.preview.push(ctx.load_texture("preview", egui::ColorImage::from_rgba_unmultiplied([240, 135], &px), Default::default()));
        }
    }
    fn grid(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            let title = match &self.view { View::Folder(p) => p.display().to_string(), View::List(i) => self.lists.get(*i).map_or("No playlist selected".into(), |l| l.0.clone()), View::Recent => "Recently played".into() };
            ui.heading(title);
            ui.weak(format!("{} clips", self.shown.len()));
            if self.scanning.is_some() { ui.spinner(); }
            if ui.button(format!("{} Play all", icon::PLAY)).clicked() { self.play(self.shown.clone(), 0) }
            if let View::Folder(_) = self.view {
                egui::ComboBox::from_id_salt("sort").selected_text(SORTS[self.sort]).show_ui(ui, |ui| for (i, s) in SORTS.iter().enumerate() {
                    if ui.selectable_value(&mut self.sort, i, *s).changed() { self.dirty = true }
                });
            }
            if ui.toggle_value(&mut self.reverse, format!("{} Reverse", icon::ARROWS_DOWN_UP)).changed() { self.dirty = true }
            if ui.button(if self.cfg.list { icon::SQUARES_FOUR } else { icon::LIST }).on_hover_text("Grid / list view").clicked() { self.cfg.list = !self.cfg.list; self.persist() }
            ui.spacing_mut().slider_width = 130.0;
            if !self.cfg.list && ui.add(egui::Slider::new(&mut self.cfg.card, 170.0..=420.0).show_value(false)).on_hover_text("Thumbnail size").drag_stopped() { self.persist() }
        });
        if !self.playing && self.marked.is_empty() {
            let resume: Vec<PathBuf> = self.recent.iter().filter(|p| self.progress.get(*p).is_some_and(|f| *f > 0.02 && *f < 0.95)).take(10).cloned().collect();
            if !resume.is_empty() {
                section(ui, "CONTINUE WATCHING");
                let mut go = None;
                egui::ScrollArea::horizontal().id_salt("resume").show(ui, |ui| ui.horizontal(|ui| for (i, p) in resume.iter().enumerate() {
                    let (rect, r) = ui.allocate_exact_size(vec2(192.0, 108.0), Sense::click());
                    let t = request(&mut self.thumbs, &self.ask, p, &self.cloud);
                    ui.painter().rect_filled(rect, 10.0, Color32::BLACK);
                    if let Some(tex) = &t.tex { egui::Image::new((tex.id(), rect.size())).corner_radius(10.0).paint_at(ui, rect) }
                    bar(ui, rect, self.progress[p]);
                    if r.on_hover_text(name(p)).clicked() { go = Some(i) }
                }));
                if let Some(i) = go { self.play(resume, i) }
                ui.add_space(6.0);
            }
        }
        if !self.marked.is_empty() {
            let mut add = None;
            ui.horizontal_wrapped(|ui| {
                ui.strong(format!("{} selected", self.marked.len()));
                let picked: Vec<PathBuf> = self.shown.iter().filter(|p| self.marked.contains(*p)).cloned().collect();
                ui.menu_button("Add to playlist", |ui| for (i, l) in self.lists.iter().enumerate() { if ui.button(&l.0).clicked() { add = Some((i, picked.clone())); ui.close(); } });
                let busy = self.job.is_some();
                for (label, moving) in [("Move to…", true), ("Copy to…", false)] {
                    if ui.add_enabled(!busy, egui::Button::new(label)).clicked() {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            let pairs = picked.iter().map(|p| (p.clone(), dir.join(name(p)))).collect();
                            self.start_job(pairs, moving, ui.ctx());
                        }
                    }
                }
                if ui.button("Delete…").clicked() { self.confirm = Some(picked.clone()) }
                if ui.button("Clear").clicked() { self.marked.clear() }
                if busy { ui.spinner(); }
            });
            if let Some((i, items)) = add { for p in items { self.act(Act::Add(i), p, &ui.ctx().clone()) } self.marked.clear() }
        }
        let list = self.cfg.list;
        let card = if list { vec2(ui.available_width() - 14.0, 66.0) } else { vec2(self.cfg.card, self.cfg.card * 0.5625 + 52.0) };
        let cols = if list { 1 } else { ((ui.available_width() / (card.x + 10.0)) as usize).max(1) };
        let rows = self.shown.len().div_ceil(cols);
        let mut chosen = None;
        let mut over: Option<PathBuf> = None;
        let mut ticked: Option<(PathBuf, bool)> = None;
        egui::ScrollArea::vertical().id_salt("grid").auto_shrink(false).show_rows(ui, card.y, rows, |ui, range| for row in range {
            ui.horizontal(|ui| for p in self.shown.iter().skip(row * cols).take(cols) {
                let (rect, r) = ui.allocate_exact_size(card, Sense::click());
                let t = request(&mut self.thumbs, &self.ask, p, &self.cloud);
                let v = ui.visuals();
                let (fg, bg) = (v.strong_text_color(), if self.sel.as_ref() == Some(p) || self.marked.contains(p) { v.selection.bg_fill } else if r.hovered() { v.widgets.hovered.weak_bg_fill } else { v.panel_fill });
                ui.painter().rect_filled(rect, 10.0, bg);
                let pw = if list { 96.0 } else { card.x - 10.0 };
                let pic = egui::Rect::from_min_size(rect.min + vec2(5.0, 5.0), vec2(pw, pw * 0.5625));
                ui.painter().rect_filled(pic, 8.0, Color32::BLACK);
                let hover = ease(ui.ctx().animate_bool_with_time(r.id, r.hovered(), 0.15));
                let zoom = 0.02 * hover;
                if let Some(tex) = &t.tex { egui::Image::new((tex.id(), pic.size())).uv(egui::Rect::from_min_max(egui::pos2(zoom, zoom), egui::pos2(1.0 - zoom, 1.0 - zoom))).corner_radius(8.0).paint_at(ui, pic) }
                if hover > 0.0 { ui.painter().rect_stroke(rect, 10.0, (1.5, ui.visuals().hyperlink_color.gamma_multiply(hover)), egui::StrokeKind::Inside); }
                let mark = if self.recent.contains(p) { format!("{} ", icon::CHECK) } else { String::new() };
                let label = if list { format!("{mark}{}\n{}", name(p), t.length) } else { format!("{mark}{}", name(p)) };
                if !list && !t.length.is_empty() {
                    let g = ui.painter().layout_no_wrap(t.length.clone(), egui::FontId::proportional(13.0), Color32::WHITE);
                    let at = pic.right_bottom() - g.size() - vec2(6.0, 4.0);
                    ui.painter().rect_filled(egui::Rect::from_min_size(at, g.size()).expand(3.0), 4.0, Color32::from_black_alpha(180));
                    ui.painter().galley(at, g, Color32::WHITE);
                }
                let mut job = egui::text::LayoutJob::simple(label, egui::FontId::proportional(14.0), fg, if list { card.x - 120.0 } else { pw });
                job.wrap.max_rows = 2;
                job.wrap.break_anywhere = true;
                let text = ui.painter().layout_job(job);
                ui.painter().galley(if list { pic.right_top() + vec2(12.0, 6.0) } else { pic.left_bottom() + vec2(2.0, 4.0) }, text, fg);
                if r.hovered() {
                    over = Some(p.clone());
                    if !self.preview.is_empty() && self.hover.as_ref().is_some_and(|h| h.0 == *p) {
                        let i = (ui.input(|i| i.time) * 1.6) as usize % self.preview.len();
                        egui::Image::new((self.preview[i].id(), pic.size())).corner_radius(8.0).paint_at(ui, pic);
                    }
                }
                if let Some(f) = self.progress.get(p) { bar(ui, pic, *f) }
                if r.clicked() {
                    let m = ui.input(|i| i.modifiers);
                    if m.command || m.shift { ticked = Some((p.clone(), m.shift)) } else { chosen = Some((Act::Play, p.clone())) }
                }
                r.context_menu(|ui| {
                    let mut pick = None;
                    if ui.button("▶ Play").clicked() { pick = Some(Act::Play) }
                    ui.menu_button("Add to playlist", |ui| {
                        if self.lists.is_empty() { ui.weak("Create a playlist on the left first"); }
                        for (i, l) in self.lists.iter().enumerate() { if ui.button(&l.0).clicked() { pick = Some(Act::Add(i)) } }
                    });
                    if matches!(self.view, View::List(_)) && ui.button("Remove from playlist").clicked() { pick = Some(Act::Unlist) }
                    for (label, a) in [("★ Favourite", Act::Fav), ("Info", Act::Info), ("Open file location", Act::Reveal), ("Copy file", Act::CopyFile), ("Copy path", Act::CopyPath), ("Rename…", Act::Rename), ("Delete…", Act::Delete)] {
                        if ui.button(label).clicked() { pick = Some(a) }
                    }
                    if let Some(a) = pick { chosen = Some((a, p.clone())); ui.close(); }
                });
            });
        });
        self.preview_tick(ui.ctx(), over);
        if let Some((p, range)) = ticked {
            let at = |x: &PathBuf| self.shown.iter().position(|y| y == x);
            match (range, self.sel.as_ref().and_then(at), at(&p)) {
                (true, Some(a), Some(b)) => self.marked.extend(self.shown[a.min(b)..=a.max(b)].iter().cloned()),
                _ => { if !self.marked.remove(&p) { self.marked.insert(p.clone()); } self.sel = Some(p) }
            }
        }
        if let Some((a, p)) = chosen { let ctx = ui.ctx().clone(); self.act(a, p, &ctx) }
    }
}
impl eframe::App for App {
    fn on_exit(&mut self, _: Option<&glow::Context>) { self.mpv.free_renderer() }
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.mpv.pump();
        while let Ok((dir, subs)) = self.tree_rx.try_recv() { self.loading.remove(&dir); self.tree.insert(dir, subs); }
        // Theme crossfade.
        if self.fade.0 != self.cfg.theme {
            let t = self.fade.1.elapsed().as_secs_f32() / 0.25;
            theme::apply(ctx, self.fade.0, self.cfg.theme, t.min(1.0));
            if t >= 1.0 { self.fade.0 = self.cfg.theme }
            ctx.request_repaint();
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::K)) { self.focus_search = true }
        if self.playing && self.mpv.flag("paused-for-cache") { self.say("Buffering…") }
        while let Ok((p, pixels, length, info)) = self.got.try_recv() {
            let tex = pixels.map(|px| ctx.load_texture(name(&p), egui::ColorImage::from_rgba_unmultiplied([320, 180], &px), Default::default()));
            let secs = length.split(':').fold(0, |a, x| a * 60 + x.parse::<u32>().unwrap_or(0));
            let pixels = resolution(&info).map_or(0, |(w, h)| w as u64 * h as u64);
            self.thumbs.insert(p, Thumb { tex, length, info, secs, pixels });
            self.dirty |= self.sort >= 4;
        }
        if let Some(rx) = &self.scanning {
            for _ in 0..200 {
                match rx.try_recv() {
                    Ok(batch) => { self.dirty |= !batch.is_empty(); self.clips.extend(batch) }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => { self.scanning = None; break }
                }
            }
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.playing && self.mpv.loaded() {
            let len = self.mpv.num("duration");
            if let Some(p) = self.queue.get(self.at) { if len > 0.0 { self.progress.insert(p.clone(), (self.mpv.num("time-pos") / len) as f32); } }
            if self.saved.elapsed() > Duration::from_secs(10) { self.save_progress(); self.saved = Instant::now() }
        }
        if let Some(Ok(done)) = self.job.as_ref().map(|j| j.try_recv()) {
            self.job = None;
            let failed: Vec<_> = done.iter().filter_map(|d| d.2.as_ref().err().cloned()).collect();
            if self.moving {
                for (a, b, res) in &done {
                    if res.is_err() { continue }
                    for x in self.lists.iter_mut().flat_map(|l| l.1.iter_mut()).chain(self.recent.iter_mut()) { if x == a { *x = b.clone() } }
                    if let Some(f) = self.progress.remove(a) { self.progress.insert(b.clone(), f); }
                    if self.sel.as_ref() == Some(a) { self.sel = Some(b.clone()) }
                }
                self.persist();
            }
            self.show(self.view.clone(), ctx);
            self.say(failed.first().map_or("Done".to_string(), |e| format!("{} failed: {e}", failed.len())));
        }
        if self.dirty { self.refresh_shown() }
        if self.deleting.as_ref().is_some_and(|d| d.1.elapsed() > Duration::from_millis(500)) {
            if let Some((files, _)) = self.deleting.take() { for p in files { self.delete_now(&p) } }
        }
        if self.deleting.is_some() { ctx.request_repaint_after(Duration::from_millis(100)) }
        if let Some(p) = ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone())) {
            let sub = p.extension().is_some_and(|e| ["srt", "ass", "ssa", "vtt"].iter().any(|x| e.eq_ignore_ascii_case(x)));
            if sub { self.mpv.cmd(&["sub-add", &p.to_string_lossy()]) } else { self.open(p, ctx) }
        }
        if !ctx.wants_keyboard_input() && self.confirm.is_none() && self.rename.is_none() {
            let hit = |k| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
            if hit(Key::Space) { self.mpv.cmd(&["cycle", "pause"]) }
            if hit(Key::ArrowLeft) { self.skip(-5.0) }
            if hit(Key::ArrowRight) { self.skip(5.0) }
            if hit(Key::ArrowUp) { self.volume(self.mpv.num("volume") + 5.0) }
            if hit(Key::ArrowDown) { self.volume(self.mpv.num("volume") - 5.0) }
            if hit(Key::M) { self.mpv.cmd(&["cycle", "mute"]) }
            if hit(Key::N) { self.step(1) }
            if hit(Key::P) { self.step(-1) }
            if hit(Key::F) && self.playing { let f = !self.full; self.set_full(ctx, f) }
            if hit(Key::Escape) { if self.full { self.set_full(ctx, false) } else if self.mini { self.set_mini(ctx, false) } }
        }
        let eof = self.playing && self.mpv.flag("eof-reached");
        if !eof { self.ended = false } else if !self.ended {
            self.ended = true;
            self.mpv.cmd(&["delete-watch-later-config"]);
            let n = self.queue.len();
            if self.shuffle && n > 1 {
                let r = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(1, |d| d.subsec_nanos() as usize / 1000);
                self.playing = false;
                self.play(self.queue.clone(), (self.at + 1 + r % (n - 1)) % n);
            } else if self.at + 1 < n { self.playing = false; self.step(1) }
        }
        if ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO || i.pointer.any_down()) { self.moved = Instant::now() }
        if (self.full || self.mini) && self.playing {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| { let a = ui.available_size(); self.video(ui, a) });
            let screen = ctx.content_rect();
            if self.cfg.upnext && !self.mini && ctx.input(|i| i.pointer.hover_pos().is_some_and(|p| p.x < 350.0 && p.y < screen.height() - 120.0)) {
                egui::Area::new("upnext".into()).anchor(egui::Align2::LEFT_TOP, vec2(10.0, 10.0)).show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_width(320.0);
                        egui::ScrollArea::vertical().max_height(screen.height() - 160.0).show(ui, |ui| self.up_next(ui));
                    });
                });
            }
        } else {
            egui::TopBottomPanel::top("top").show(ctx, |ui| ui.horizontal(|ui| {
                ui.set_height(44.0);
                let accent = ui.visuals().hyperlink_color;
                ui.add(egui::Image::new((self.logo.id(), vec2(34.0, 34.0))));
                ui.label(egui::RichText::new("GCP Player").size(21.0).strong().color(accent));
                let width = (ui.ctx().content_rect().width() * 0.34).clamp(200.0, 560.0).min((ui.ctx().content_rect().width() - 790.0).max(160.0));
                ui.add_space(((ui.ctx().content_rect().width() - width) / 2.0 - ui.min_rect().width() - 16.0).min(ui.ctx().content_rect().width() - ui.min_rect().width() - width - 470.0).max(8.0));
                let found = ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search clips  (Ctrl+K)").desired_width(width).margin(vec2(14.0, 9.0)));
                if found.changed() { self.dirty = true }
                if std::mem::take(&mut self.focus_search) { found.request_focus() }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let current = self.cfg.theme;
                    egui::ComboBox::from_id_salt("theme").height(520.0).selected_text(egui::RichText::new(format!("{} {}", icon::CIRCLE, theme::THEMES[current].0))).show_ui(ui, |ui| {
                        for (i, t) in theme::THEMES.iter().enumerate() {
                            let text = egui::RichText::new(format!("{} {}", icon::CIRCLE, t.0)).color(theme::color(if t.2 == 0xFFFFFF { 0xAAAAAA } else { t.2 }));
                            if ui.selectable_label(i == current, text).clicked() && i != current {
                                self.fade = (current, Instant::now());
                                self.cfg.theme = i;
                                self.persist();
                            }
                        }
                    });
                    ui.toggle_value(&mut self.panel, format!("{} Details", icon::INFO));
                    if ui.button(format!("{} Refresh", icon::ARROWS_CLOCKWISE)).clicked() { self.tree.clear(); self.thumbs.clear(); self.show(self.view.clone(), ui.ctx()) }
                });
            }));
            egui::SidePanel::left("side").default_width(290.0).show(ctx, |ui| self.sidebar(ui));
            if self.panel { egui::SidePanel::right("info").default_width(310.0).show(ctx, |ui| self.details(ui)); }
            egui::CentralPanel::default().frame(egui::Frame::NONE.fill(ctx.style().visuals.extreme_bg_color).inner_margin(12.0)).show(ctx, |ui| {
                if self.playing {
                    let a = vec2(ui.available_width(), (ui.available_height() * 0.64).min(ui.available_height() - 90.0).max(100.0));
                    self.video(ui, a);
                    ui.add_space(4.0);
                }
                self.grid(ui);
            });
        }
        if let Some(files) = self.confirm.clone() {
            egui::Modal::new("confirm".into()).show(ctx, |ui| {
                ui.heading("Move to Recycle Bin?");
                ui.label(if files.len() == 1 { name(&files[0]) } else { format!("{} clips", files.len()) });
                ui.horizontal(|ui| {
                    if ui.button("Delete").clicked() {
                        if self.playing && self.queue.get(self.at).is_some_and(|p| files.contains(p)) { self.close(); self.set_full(ctx, false) }
                        self.deleting = Some((files.clone(), Instant::now()));
                        self.confirm = None;
                        self.marked.clear();
                    }
                    if ui.button("Cancel").clicked() { self.confirm = None }
                });
            });
        }
        if let Some((from, mut text)) = self.rename.take() {
            let mut keep = true;
            egui::Modal::new("rename".into()).show(ctx, |ui| {
                ui.heading("Rename");
                ui.add(egui::TextEdit::singleline(&mut text).desired_width(420.0));
                ui.horizontal(|ui| {
                    let valid = !text.trim().is_empty() && !text.contains(['/', '\\', ':']) && text != name(&from);
                    if ui.add_enabled(valid && self.job.is_none(), egui::Button::new("Rename")).clicked() {
                        let to = from.with_file_name(text.trim());
                        self.start_job(vec![(from.clone(), to)], true, ctx);
                        keep = false;
                    }
                    if ui.button("Cancel").clicked() { keep = false }
                });
            });
            if keep { self.rename = Some((from, text)) }
        }
        if self.playing { ctx.request_repaint_after(Duration::from_millis(250)) }
    }
}
fn main() -> eframe::Result {
    // Apps opened from Finder do not see Homebrew's folders, where ffmpeg lives.
    #[cfg(target_os = "macos")]
    std::env::set_var("PATH", format!("{}:/opt/homebrew/bin:/usr/local/bin", std::env::var("PATH").unwrap_or_default()));
    let options = eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size([1100.0, 650.0]).with_maximized(true).with_icon(egui::IconData { rgba: include_bytes!("../assets/icon.rgba").to_vec(), width: 128, height: 128 }).with_drag_and_drop(true), ..Default::default() };
    eframe::run_native("GCP Player", options, Box::new(|cc| Ok(Box::new(App::new(cc)?))))
}
