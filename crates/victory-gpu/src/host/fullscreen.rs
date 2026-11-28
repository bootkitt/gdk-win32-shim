//! Borderless full screen for the host window (F11). DXGI Alt+Enter is kept
//! off for Streamline frame generation (`DXGI_MWA_NO_ALT_ENTER`); this is the
//! same borderless path as `scripts/fullscreen.ps1`, toggled in-game.
//!
//! Streamline's guide: frame generation must be off across a windowed /
//! full-screen change. Live crash after F11 restore was `0xc0000005` in the
//! title right after Streamline flip metering. F11 turns FG off, waits until
//! presents are 1:1, then resizes. Re-enable FG in F1. Two-second cooldown.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, Once, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetWindowLongPtrW, GetWindowRect, HWND_TOP, SWP_FRAMECHANGED, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_VISIBLE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_F11};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

const COOLDOWN: Duration = Duration::from_secs(2);

/// 0 idle, 1 waiting for frame gen to stop, 2 apply the resize this frame.
const IDLE: u8 = 0;
const WAIT_FG: u8 = 1;
const APPLY: u8 = 2;

struct Windowed {
    style: isize,
    rect: RECT,
}

fn saved() -> &'static Mutex<Option<Windowed>> {
    static SAVED: OnceLock<Mutex<Option<Windowed>>> = OnceLock::new();
    SAVED.get_or_init(|| Mutex::new(None))
}

fn borderless() -> &'static AtomicBool {
    static ON: OnceLock<AtomicBool> = OnceLock::new();
    ON.get_or_init(|| AtomicBool::new(false))
}

fn last_toggle() -> &'static Mutex<Option<Instant>> {
    static LAST: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(None))
}

fn phase() -> &'static AtomicU8 {
    static PHASE: OnceLock<AtomicU8> = OnceLock::new();
    PHASE.get_or_init(|| AtomicU8::new(IDLE))
}

fn dpi_once() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // Same as `scripts/fullscreen.ps1`: without it GetMonitorInfo can
        // report a scaled size (e.g. 1920x1080 on a 2560x1440 display).
        // SAFETY: process-wide; best-effort before the first F11.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::SetProcessDPIAware();
        }
    });
}

/// F11 was pressed since the last call, with one of our windows in front.
fn pressed() -> bool {
    static DOWN: AtomicBool = AtomicBool::new(false);
    // SAFETY: a plain query.
    let down = unsafe { GetAsyncKeyState(i32::from(VK_F11)) } < 0;
    if DOWN.swap(down, Ordering::Relaxed) || !down {
        return false;
    }
    let mut process = 0;
    // SAFETY: plain queries; room for the answer.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut process) };
    process == std::process::id()
}

/// Called once a frame from the presenter: F11 toggles borderless full screen.
pub(super) fn frame(hwnd: HWND) {
    match phase().load(Ordering::Relaxed) {
        WAIT_FG => {
            if crate::streamline::shown_per_frame() <= 1 {
                phase().store(APPLY, Ordering::Relaxed);
            }
            return;
        }
        APPLY => {
            phase().store(IDLE, Ordering::Relaxed);
            dpi_once();
            if borderless().load(Ordering::Relaxed) {
                restore(hwnd);
            } else {
                enter(hwnd);
            }
            return;
        }
        _ => {}
    }

    if !pressed() {
        return;
    }
    {
        let mut last = last_toggle().lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| t.elapsed() < COOLDOWN) {
            tracing::warn!("F11 ignored: wait 2 seconds between full-screen toggles");
            return;
        }
        *last = Some(Instant::now());
    }

    // Streamline proxy is live even with FG "off"; still force off before resize.
    if crate::streamline::framegen_live() {
        crate::streamline::set_framegen(0);
        if crate::streamline::shown_per_frame() > 1 {
            tracing::warn!(
                "F11: frame generation off for the resize (Streamline); re-enable in F1 if you want it"
            );
            phase().store(WAIT_FG, Ordering::Relaxed);
            return;
        }
        tracing::warn!(
            "F11: frame generation kept off for the resize (Streamline); re-enable in F1 if you want it"
        );
    }

    dpi_once();
    if borderless().load(Ordering::Relaxed) {
        restore(hwnd);
    } else {
        enter(hwnd);
    }
}

fn enter(hwnd: HWND) {
    // SAFETY: the swap-chain window (ours or the title's); monitor and style.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            tracing::warn!("F11: GetWindowRect failed");
            return;
        }
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            tracing::warn!("F11: GetMonitorInfo failed");
            return;
        }
        *saved().lock().unwrap_or_else(|e| e.into_inner()) = Some(Windowed { style, rect });
        let _ = SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_POPUP | WS_VISIBLE).0 as isize);
        let r = info.rcMonitor;
        tracing::warn!(
            width = r.right - r.left,
            height = r.bottom - r.top,
            "F11: applying borderless full screen"
        );
        if SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_FRAMECHANGED | SWP_SHOWWINDOW,
        )
        .is_err()
        {
            tracing::warn!("F11: SetWindowPos failed");
            return;
        }
    }
    borderless().store(true, Ordering::Relaxed);
}

fn restore(hwnd: HWND) {
    tracing::warn!("F11: restoring windowed");
    let Some(Windowed { style, rect }) = saved().lock().unwrap_or_else(|e| e.into_inner()).take() else {
        // SAFETY: the swap-chain window.
        unsafe {
            let _ = SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_OVERLAPPEDWINDOW | WS_VISIBLE).0 as isize);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE,
            );
        }
        borderless().store(false, Ordering::Relaxed);
        return;
    };
    // SAFETY: the swap-chain window; style and rect from before enter.
    unsafe {
        let _ = SetWindowLongPtrW(hwnd, GWL_STYLE, style);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_FRAMECHANGED | SWP_SHOWWINDOW,
        );
    }
    borderless().store(false, Ordering::Relaxed);
}
