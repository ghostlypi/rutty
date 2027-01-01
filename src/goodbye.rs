//! A moment for goodbyes at shutdown. We hold a logind "delay" lock, so when the machine is
//! told to power off or reboot we hear first, and it waits for us (logind caps this at 5 s).
use libloading::Library;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;
use std::time::Duration;

type P = *mut c_void;

/// How long the farewell stays on screen before shutdown carries on.
pub const LINGER: Duration = Duration::from_millis(1500);

/// Calls `leaving` (then waits `LINGER`) when shutdown starts. Without logind, does nothing.
pub fn watch(leaving: impl Fn() + Send + 'static) {
    if cfg!(target_os = "macos") {
        return;
    }
    std::thread::spawn(move || {
        if let Err(e) = unsafe { run(Box::new(leaving)) } {
            eprintln!("rutty: no shutdown goodbye: {e}");
        }
    });
}

struct Watch {
    leaving: Box<dyn Fn()>,
    read: unsafe extern "C" fn(P, c_char, P) -> c_int,
    lock: c_int,
    relock: bool,
}

unsafe extern "C" fn on_signal(msg: P, data: P, _err: P) -> c_int {
    // SAFETY: `data` is the Watch in `run`, which outlives the bus loop on this same thread.
    let w = unsafe { &mut *data.cast::<Watch>() };
    let mut starting: c_int = 0;
    if unsafe { (w.read)(msg, b'b' as c_char, (&raw mut starting).cast()) } < 0 {
        return 0;
    }
    if starting != 0 {
        (w.leaving)();
        std::thread::sleep(LINGER);
        if w.lock >= 0 {
            unsafe { libc::close(w.lock) }; // shutdown continues
            w.lock = -1;
        }
    } else {
        w.relock = true; // shutdown was called off
    }
    0
}

unsafe fn run(leaving: Box<dyn Fn()>) -> Result<(), String> {
    const NAME: *const c_char = c"org.freedesktop.login1".as_ptr();
    const PATH: *const c_char = c"/org/freedesktop/login1".as_ptr();
    const MANAGER: *const c_char = c"org.freedesktop.login1.Manager".as_ptr();
    type Handler = unsafe extern "C" fn(P, P, P) -> c_int;
    unsafe {
        let lib = Library::new("libsystemd.so.0").map_err(|e| e.to_string())?;
        macro_rules! f {
            ($name:literal, $ty:ty) => {
                *lib.get::<$ty>(concat!($name, "\0").as_bytes()).map_err(|e| e.to_string())?
            };
        }
        let check = |r: c_int, what: &str| {
            if r < 0 { Err(format!("{what}: {}", std::io::Error::from_raw_os_error(-r))) } else { Ok(r) }
        };
        let read = f!("sd_bus_message_read_basic", unsafe extern "C" fn(P, c_char, P) -> c_int);
        let unref = f!("sd_bus_message_unref", unsafe extern "C" fn(P) -> P);
        let call = f!("sd_bus_call_method", unsafe extern "C" fn(P, *const c_char, *const c_char, *const c_char,
            *const c_char, P, *mut P, *const c_char, ...) -> c_int);
        let subscribe = f!("sd_bus_match_signal", unsafe extern "C" fn(P, P, *const c_char, *const c_char,
            *const c_char, *const c_char, Handler, P) -> c_int);
        let process = f!("sd_bus_process", unsafe extern "C" fn(P, P) -> c_int);
        let wait = f!("sd_bus_wait", unsafe extern "C" fn(P, u64) -> c_int);

        let mut bus: P = null_mut();
        check(f!("sd_bus_open_system", unsafe extern "C" fn(*mut P) -> c_int)(&mut bus), "system bus")?;
        let mut w = Watch { leaving, read, lock: -1, relock: true };
        let data: P = (&raw mut w).cast();
        check(
            subscribe(bus, null_mut(), NAME, PATH, MANAGER, c"PrepareForShutdown".as_ptr(), on_signal, data),
            "subscribe",
        )?;
        loop {
            // Re-read through the pointer: the callback changes these behind the compiler's back.
            if std::mem::take(&mut (*data.cast::<Watch>()).relock) {
                let mut reply: P = null_mut();
                let r = call(bus, NAME, PATH, MANAGER, c"Inhibit".as_ptr(), null_mut(), &mut reply, c"ssss".as_ptr(),
                    c"shutdown".as_ptr(), c"rutty".as_ptr(), c"Letting the terminal say goodbye".as_ptr(), c"delay".as_ptr());
                check(r, "inhibit")?;
                let mut fd: c_int = -1;
                check(read(reply, b'h' as c_char, (&raw mut fd).cast()), "inhibit reply")?;
                // The message owns `fd`; keep our own, and do not leak it to the shell.
                (*data.cast::<Watch>()).lock = libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3);
                unref(reply);
            }
            if check(process(bus, null_mut()), "bus")? == 0 {
                check(wait(bus, u64::MAX), "bus")?;
            }
        }
    }
}

/// The program file of a process.
pub fn exe(pid: i32) -> Option<std::path::PathBuf> {
    #[cfg(target_os = "macos")]
    return crate::mac::exe_of(pid);
    #[cfg(not(target_os = "macos"))]
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

/// The Zellij in the foreground, if there is one.
pub fn zellij(pty: &std::fs::File) -> Option<i32> {
    use std::os::fd::AsRawFd;
    let group = unsafe { libc::tcgetpgrp(pty.as_raw_fd()) };
    #[cfg(target_os = "macos")]
    let is = |g: &i32| exe(*g).is_some_and(|e| e.file_name().is_some_and(|n| n == "zellij"));
    #[cfg(not(target_os = "macos"))]
    let is = |g: &i32| std::fs::read_to_string(format!("/proc/{g}/comm")).is_ok_and(|c| c.trim() == "zellij");
    Some(group).filter(|g| *g > 1).filter(is)
}

/// If Zellij is in the foreground, ask it to leave, so it prints its farewell while there is
/// still a window to show it. Its session lives on in the server. Other programs are left
/// alone: the system stops them moments later as usual.
pub fn dismiss_zellij(pty: &std::fs::File) {
    if let Some(group) = zellij(pty) {
        unsafe { libc::kill(group, libc::SIGTERM) };
    }
}
