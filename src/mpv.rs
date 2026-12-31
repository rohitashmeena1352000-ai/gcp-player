use libloading::Library;
use std::{ffi::{c_char, c_int, c_void, CStr, CString}, ptr::null_mut};
type H = *mut c_void;
type Wake = unsafe extern "C" fn(*mut c_void);
#[repr(C)]
struct Event { id: c_int, error: c_int, user: u64, data: *mut c_void }
#[repr(C)]
struct Prop { name: *const c_char, format: c_int, data: *mut c_void }
#[repr(C)]
struct Param { kind: c_int, data: *mut c_void }
fn p<T>(kind: c_int, d: *mut T) -> Param { Param { kind, data: d.cast() } }

pub type GetProc<'a> = &'a dyn Fn(&CStr) -> *const c_void;
#[repr(C)]
struct GlInit { get: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void, ctx: *mut c_void }
#[repr(C)]
struct Fbo { fbo: c_int, w: c_int, h: c_int, format: c_int }
unsafe extern "C" fn lookup(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    // SAFETY: ctx points at the GetProc that lives for the whole render-context creation call.
    unsafe { (*ctx.cast::<GetProc>())(CStr::from_ptr(name)).cast_mut() }
}
/// What the paint callback needs to draw a video frame into an OpenGL framebuffer.
#[derive(Clone, Copy)]
pub struct GlRender { r: H, render: unsafe extern "C" fn(H, *mut Param) -> c_int }
// SAFETY: eframe paints on the UI thread, the same thread that owns Mpv.
unsafe impl Send for GlRender {}
unsafe impl Sync for GlRender {}
impl GlRender {
    pub fn draw(&self, fbo: u32, w: i32, h: i32) {
        let mut target = Fbo { fbo: fbo as c_int, w, h, format: 0 };
        let (mut flip, mut block): (c_int, c_int) = (1, 0);
        let mut params = [p(3, &mut target), p(4, &mut flip), p(12, &mut block), p::<c_void>(0, null_mut())];
        unsafe { (self.render)(self.r, params.as_mut_ptr()) };
    }
}
pub struct Mpv {
    pub gpu: bool,
    h: H, r: H,
    command: unsafe extern "C" fn(H, u64, *const *const c_char) -> c_int,
    wait: unsafe extern "C" fn(H, f64) -> *const Event,
    cache: std::collections::HashMap<String, String>,
    get: unsafe extern "C" fn(H, *const c_char) -> *mut c_char,
    free: unsafe extern "C" fn(*mut c_void),
    update: unsafe extern "C" fn(H) -> u64,
    render: unsafe extern "C" fn(H, *mut Param) -> c_int,
    rfree: unsafe extern "C" fn(H),
    destroy: unsafe extern "C" fn(H),
    _lib: Library,
}
impl Mpv {
    pub fn new(watch_dir: &str, gl: Option<GetProc>) -> Result<Self, String> {
        let names = ["libmpv-2.dll", "mpv-2.dll", "libmpv.so.2", "libmpv.2.dylib", "/opt/homebrew/lib/libmpv.2.dylib", "/usr/local/lib/libmpv.2.dylib"];
        let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf()));
        // SAFETY: symbol signatures below match mpv's client.h and render.h.
        unsafe {
            let lib = names.iter()
                .find_map(|n| exe_dir.as_ref().and_then(|d| Library::new(d.join(n)).ok()).or_else(|| Library::new(n).ok()))
                .ok_or("libmpv not found. Put libmpv-2.dll next to the program.")?;
            macro_rules! f { ($n:literal) => { *lib.get($n).map_err(|e| e.to_string())? } }
            let create: unsafe extern "C" fn() -> H = f!(b"mpv_create");
            let init: unsafe extern "C" fn(H) -> c_int = f!(b"mpv_initialize");
            let opt: unsafe extern "C" fn(H, *const c_char, *const c_char) -> c_int = f!(b"mpv_set_option_string");
            let rnew: unsafe extern "C" fn(*mut H, H, *mut Param) -> c_int = f!(b"mpv_render_context_create");
            let mut m = Mpv {
                gpu: false, h: create(), r: null_mut(),
                command: f!(b"mpv_command_async"), wait: f!(b"mpv_wait_event"), cache: Default::default(), get: f!(b"mpv_get_property_string"), free: f!(b"mpv_free"),
                update: f!(b"mpv_render_context_update"), render: f!(b"mpv_render_context_render"),
                rfree: f!(b"mpv_render_context_free"), destroy: f!(b"mpv_terminate_destroy"),
                _lib: lib,
            };
            if m.h.is_null() { return Err("mpv_create failed".into()); }
            for (k, v) in [("vo", "libmpv"), ("hwdec", if gl.is_some() { "auto-safe" } else { "auto-copy" }), ("keep-open", "yes"), ("video-timing-offset", "0"), ("profile", if gl.is_some() { "fast" } else { "sw-fast" }),
                           ("save-position-on-quit", "yes"), ("watch-later-dir", watch_dir)] {
                let (k, v) = (CString::new(k).unwrap(), CString::new(v).map_err(|e| e.to_string())?);
                opt(m.h, k.as_ptr(), v.as_ptr());
            }
            if init(m.h) < 0 { return Err("mpv failed to start".into()); }
            if let Some(get) = gl {
                let mut api = *b"opengl\0";
                let mut init = GlInit { get: lookup, ctx: (&get as *const GetProc).cast_mut().cast() };
                let mut params = [p(1, api.as_mut_ptr()), p(2, &mut init), p::<c_void>(0, null_mut())];
                m.gpu = rnew(&mut m.r, m.h, params.as_mut_ptr()) >= 0;
            }
            if !m.gpu {
                // No usable OpenGL: fall back to drawing frames on the CPU.
                let mut api = *b"sw\0";
                let mut params = [p(1, api.as_mut_ptr()), p::<c_void>(0, null_mut())];
                if rnew(&mut m.r, m.h, params.as_mut_ptr()) < 0 { return Err("mpv renderer failed".into()); }
                let (k, v) = (CString::new("hwdec").unwrap(), CString::new("auto-copy").unwrap());
                opt(m.h, k.as_ptr(), v.as_ptr());
            }
            let observe: unsafe extern "C" fn(H, u64, *const c_char, c_int) -> c_int = *m._lib.get(b"mpv_observe_property").map_err(|e| e.to_string())?;
            for n in ["time-pos", "duration", "pause", "volume", "mute", "speed", "eof-reached", "paused-for-cache", "ab-loop-a", "ab-loop-b", "width", "height"] {
                let n = CString::new(n).unwrap();
                observe(m.h, 0, n.as_ptr(), 1);
            }
            Ok(m)
        }
    }
    pub fn gl_renderer(&self) -> GlRender { GlRender { r: self.r, render: self.render } }
    /// Must run while the OpenGL context still exists.
    pub fn free_renderer(&mut self) {
        if !self.r.is_null() { unsafe { (self.rfree)(self.r) } self.r = null_mut(); }
    }
    pub fn cmd(&self, args: &[&str]) {
        let Ok(c) = args.iter().map(|a| CString::new(*a)).collect::<Result<Vec<_>, _>>() else { return };
        let mut v: Vec<_> = c.iter().map(|s| s.as_ptr()).collect();
        v.push(std::ptr::null());
        unsafe { (self.command)(self.h, 0, v.as_ptr()) };
    }
    /// Calls `wake` from mpv's threads whenever there is a new frame or property change.
    pub fn on_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        unsafe extern "C" fn call(d: *mut c_void) { unsafe { (*d.cast::<Box<dyn Fn() + Send + Sync>>())() } }
        let data = Box::into_raw(Box::new(Box::new(wake) as Box<dyn Fn() + Send + Sync>)).cast();
        unsafe {
            if let Ok(f) = self._lib.get::<unsafe extern "C" fn(H, Wake, *mut c_void)>(b"mpv_set_wakeup_callback") { f(self.h, call, data) }
            if let Ok(f) = self._lib.get::<unsafe extern "C" fn(H, Wake, *mut c_void)>(b"mpv_render_context_set_update_callback") { f(self.r, call, data) }
        }
    }
    /// Drains pending events without waiting.
    pub fn pump(&mut self) {
        loop {
            // SAFETY: the event and its data stay valid until the next wait_event call.
            unsafe {
                let e = &*(self.wait)(self.h, 0.0);
                if e.id == 0 { break }
                if e.id != 22 { continue }
                let p = &*e.data.cast::<Prop>();
                let key = CStr::from_ptr(p.name).to_string_lossy().into_owned();
                if p.format == 1 {
                    let v = CStr::from_ptr(*p.data.cast::<*const c_char>()).to_string_lossy().into_owned();
                    self.cache.insert(key, v);
                } else { self.cache.remove(&key); }
            }
        }
    }
    pub fn forget(&mut self) { for k in ["time-pos", "duration", "eof-reached", "paused-for-cache", "ab-loop-a", "ab-loop-b", "width", "height"] { self.cache.remove(k); } }
    pub fn loaded(&self) -> bool { self.cache.contains_key("time-pos") }
    pub fn get(&self, name: &str) -> Option<String> {
        let n = CString::new(name).ok()?;
        unsafe {
            let s = (self.get)(self.h, n.as_ptr());
            if s.is_null() { return None; }
            let out = CStr::from_ptr(s).to_string_lossy().into_owned();
            (self.free)(s.cast());
            Some(out)
        }
    }
    pub fn num(&self, name: &str) -> f64 { self.cache.get(name).and_then(|s| s.parse().ok()).unwrap_or(0.0) }
    pub fn flag(&self, name: &str) -> bool { self.cache.get(name).is_some_and(|s| s == "yes") }
    pub fn new_frame(&self) -> bool { unsafe { (self.update)(self.r) & 1 != 0 } }
    /// Draws the current frame into an RGBA buffer of w*h*4 bytes.
    pub fn draw(&self, w: usize, h: usize, buf: &mut Vec<u8>) {
        buf.resize(w * h * 4, 0);
        let mut size = [w as c_int, h as c_int];
        let mut format = *b"rgb0\0";
        let mut stride = w * 4;
        let mut block: c_int = 0;
        let mut params = [p(17, size.as_mut_ptr()), p(18, format.as_mut_ptr()), p(19, &mut stride),
                          p(20, buf.as_mut_ptr()), p(12, &mut block), p::<c_void>(0, null_mut())];
        unsafe { (self.render)(self.r, params.as_mut_ptr()) };
        buf.chunks_exact_mut(4).for_each(|px| px[3] = 255);
    }
}
impl Drop for Mpv {
    fn drop(&mut self) {
        unsafe {
            if !self.r.is_null() { (self.rfree)(self.r) }
            (self.destroy)(self.h)
        }
    }
}
