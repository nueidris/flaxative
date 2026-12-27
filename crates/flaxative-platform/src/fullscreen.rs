//! Windows correction for toolkit borderless fullscreen: use monitor bounds, not work area,
//! and capture a valid WINDOWPLACEMENT before the toolkit changes styles. This only touches
//! the application's supplied HWND on its UI thread, never the taskbar window or display mode.
use iced::window::raw_window_handle::RawWindowHandle;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::UI::Shell::{ITaskbarList2, TaskbarList};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, GetWindowRect, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER,
    SetWindowPlacement, SetWindowPos, WINDOWPLACEMENT,
};

/// Kept only while a window is fullscreen. The raw handle is stored as its numeric identity,
/// not dereferenced; the host clears this on close and checks the current HWND each time.
#[derive(Default)]
pub struct FullscreenWindow {
    saved: Option<(isize, WINDOWPLACEMENT)>,
}

impl std::fmt::Debug for FullscreenWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FullscreenWindow")
            .field("saved", &self.saved.is_some())
            .finish()
    }
}

impl FullscreenWindow {
    /// Capture normal or maximized placement before Iced enters borderless mode.
    pub fn prepare(&mut self, raw: RawWindowHandle) {
        let RawWindowHandle::Win32(handle) = raw else {
            return;
        };
        let id = handle.hwnd.get();
        if self.saved.as_ref().is_some_and(|(known, _)| *known == id) {
            return;
        }
        let hwnd = HWND(id as *mut std::ffi::c_void);
        let mut placement = WINDOWPLACEMENT {
            length: u32::try_from(std::mem::size_of::<WINDOWPLACEMENT>()).unwrap_or_default(),
            ..Default::default()
        };
        // SAFETY: the caller's live HWND belongs to this window host and runs on its UI thread.
        match unsafe { GetWindowPlacement(hwnd, &mut placement) } {
            Ok(()) => self.saved = Some((id, placement)),
            Err(error) => tracing::warn!(%error, "cannot capture fullscreen placement"),
        }
    }

    /// Called after Iced's ordinary cross-platform mode action. Correct only the window's
    /// actual rectangle when entering; on exit restore the captured normal/maximized placement.
    pub fn finish(&mut self, raw: RawWindowHandle, fullscreen: bool) {
        let RawWindowHandle::Win32(handle) = raw else {
            return;
        };
        let id = handle.hwnd.get();
        let hwnd = HWND(id as *mut std::ffi::c_void);
        if fullscreen {
            // SAFETY: same live HWND; monitor info is sized according to the Win32 contract.
            let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
            let mut info = MONITORINFO {
                cbSize: u32::try_from(std::mem::size_of::<MONITORINFO>()).unwrap_or_default(),
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
                let bounds = info.rcMonitor;
                let mut current = RECT::default();
                let matched = unsafe { GetWindowRect(hwnd, &mut current) }.is_ok()
                    && (current.left, current.top, current.right, current.bottom)
                        == (bounds.left, bounds.top, bounds.right, bounds.bottom);
                if !matched {
                    let (x, y, w, h) = rectangle(bounds);
                    if let Err(error) = unsafe {
                        SetWindowPos(
                            hwnd,
                            None,
                            x,
                            y,
                            w,
                            h,
                            SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE,
                        )
                    } {
                        tracing::warn!(%error, "cannot cover fullscreen monitor");
                    }
                }
            }
            // Explorer should consider our own window fullscreen after the monitor-sized
            // rectangle is established. Do not make it globally topmost or hide the taskbar.
            mark(hwnd, true);
        } else if let Some((known, placement)) = self.saved.take() {
            if known == id {
                mark(hwnd, false);
                // SAFETY: this placement was obtained before entering fullscreen for this HWND.
                if let Err(error) = unsafe { SetWindowPlacement(hwnd, &placement) } {
                    tracing::warn!(%error, "cannot restore fullscreen placement");
                }
            }
        }
    }

    pub fn closed(&mut self) {
        self.saved = None;
    }
}

fn rectangle(rect: RECT) -> (i32, i32, i32, i32) {
    (
        rect.left,
        rect.top,
        rect.right.saturating_sub(rect.left),
        rect.bottom.saturating_sub(rect.top),
    )
}

fn mark(hwnd: HWND, fullscreen: bool) {
    // Winit normally initialises COM on the UI thread; this also handles an already
    // initialised apartment, and balances only a successful initialization of our own.
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let created: windows::core::Result<ITaskbarList2> =
        unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) };
    let result = created.and_then(|list| unsafe {
        list.HrInit()?;
        list.MarkFullscreenWindow(hwnd, fullscreen)
    });
    if initialized {
        unsafe {
            CoUninitialize();
        }
    }
    if let Err(error) = result {
        tracing::debug!(%error, "taskbar fullscreen notification unavailable");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn monitor_rectangle_handles_negative_origin_and_full_extent() {
        assert_eq!(
            rectangle(RECT {
                left: -1920,
                top: -100,
                right: 0,
                bottom: 980
            }),
            (-1920, -100, 1920, 1080)
        );
    }
}
