//! What macOS does differently: the clipboard, the layer Vulkan draws on, and being started from
//! the Finder, which gives a program next to no environment.
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString, NSView};
use objc2_foundation::{CGSize, NSDictionary, NSLocale, NSNumber, NSString, NSUserDefaults};
use objc2_quartz_core::{CAMetalLayer, kCAGravityTopLeft};
use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::Mutex;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

/// Like smithay-clipboard's. macOS has no primary selection, so that one is this window's own.
#[derive(Default)]
pub struct Clipboard(Mutex<String>);

impl Clipboard {
    pub fn store(&self, text: String) {
        // SAFETY: plain calls; the pasteboard may be used from any thread.
        unsafe {
            let p = NSPasteboard::generalPasteboard();
            p.clearContents();
            p.setString_forType(&NSString::from_str(&text), NSPasteboardTypeString);
        }
    }
    pub fn load(&self) -> std::io::Result<String> {
        // SAFETY: as above.
        let text = unsafe { NSPasteboard::generalPasteboard().stringForType(NSPasteboardTypeString) };
        Ok(text.map(|t| t.to_string()).unwrap_or_default())
    }
    pub fn store_primary(&self, text: String) {
        *self.0.lock().unwrap() = text;
    }
    pub fn load_primary(&self) -> std::io::Result<String> {
        Ok(self.0.lock().unwrap().clone())
    }
}

/// Gives the window a Metal layer, or adjusts the one it has to the window's size and scale.
/// On the main thread only.
pub fn fit_layer(window: &Window) {
    let Ok(RawWindowHandle::AppKit(h)) = window.window_handle().map(|h| h.as_raw()) else { return };
    // SAFETY: the view lives as long as the window, and window events come on the main thread.
    unsafe {
        let view: &NSView = h.ns_view.cast().as_ref();
        let layer = match view.layer().map(|l| Retained::cast::<AnyObject>(l)) {
            Some(l) if l.class().name() == "CAMetalLayer" => Retained::cast::<CAMetalLayer>(l),
            _ => {
                let l = CAMetalLayer::new();
                view.setLayer(Some(&l));
                view.setWantsLayer(true);
                // While the window is being resized the old picture stays as it is, not stretched.
                l.setContentsGravity(kCAGravityTopLeft);
                l
            }
        };
        let px = window.inner_size();
        layer.setContentsScale(window.scale_factor());
        layer.setDrawableSize(CGSize { width: px.width as f64, height: px.height as f64 });
    }
}

/// Before the event loop. Holding a key repeats it rather than offering accents.
pub fn prepare() {
    // SAFETY: a dictionary of strings to property list values, as it must be.
    unsafe {
        let key = NSString::from_str("ApplePressAndHoldEnabled");
        let off: Retained<AnyObject> = Retained::cast(NSNumber::new_bool(false));
        NSUserDefaults::standardUserDefaults().registerDefaults(&NSDictionary::from_vec(&[&*key], vec![off]));
    }
    // The Finder starts programs in /.
    if std::env::current_dir().is_ok_and(|d| d == std::path::Path::new("/"))
        && let Some(home) = std::env::var_os("HOME")
    {
        let _ = std::env::set_current_dir(home);
    }
}

/// The user's shell, as a login shell: that is what sets PATH here.
pub fn shell() -> (String, Vec<String>) {
    let program = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).or_else(|| {
        // SAFETY: the result is copied before anyone else could ask.
        unsafe {
            let p = libc::getpwuid(libc::getuid());
            (!p.is_null()).then(|| std::ffi::CStr::from_ptr((*p).pw_shell).to_string_lossy().into_owned())
        }
    });
    (program.filter(|s| !s.is_empty()).unwrap_or("/bin/zsh".into()), vec!["-l".into()])
}

/// A LANG, if nothing says so far that text is UTF-8.
pub fn lang() -> Option<String> {
    if ["LC_ALL", "LC_CTYPE", "LANG"].iter().any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty())) {
        return None;
    }
    // SAFETY: plain calls.
    let id = unsafe { NSLocale::currentLocale().localeIdentifier() }.to_string();
    let name = format!("{}.UTF-8", id.split('@').next().unwrap_or_default());
    let known = std::path::Path::new("/usr/share/locale").join(&name).is_dir();
    Some(if known { name } else { "en_US.UTF-8".into() })
}

/// `Contents` of the app this runs from.
pub fn contents() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let dir = exe.parent()?.parent()?;
    dir.join("Info.plist").is_file().then(|| dir.to_owned())
}

/// The program file of a process.
pub fn exe_of(pid: i32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let mut b = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: writes at most the length given.
    let n = unsafe { libc::proc_pidpath(pid, b.as_mut_ptr().cast(), b.len() as u32) };
    b.truncate(usize::try_from(n).ok().filter(|n| *n > 0)?);
    Some(std::ffi::OsString::from_vec(b).into())
}

pub fn new_window() {
    let started = match contents().as_deref().and_then(|c| c.parent()) {
        Some(app) => std::process::Command::new("/usr/bin/open").arg("-na").arg(app).spawn(),
        None => std::env::current_exe().and_then(|e| std::process::Command::new(e).spawn()),
    };
    match started {
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => eprintln!("rutty: no new window: {e}"),
    }
}

/// Nobody sees what an app started from the Finder prints.
pub fn alert(text: &str) {
    if !std::io::stderr().is_terminal() && contents().is_some() {
        let script = "on run a\ndisplay alert \"rutty\" message (item 1 of a) as critical\nend run";
        let _ = std::process::Command::new("/usr/bin/osascript").args(["-e", script, text]).output();
    }
}
