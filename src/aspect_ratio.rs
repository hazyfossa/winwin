use raw_window_handle::HasWindowHandle;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetPropW, GetWindowRect, SetPropW, WM_DPICHANGED, WM_NCDESTROY, WM_SIZING,
    WM_STYLECHANGED, WMSZ_BOTTOM, WMSZ_BOTTOMLEFT, WMSZ_BOTTOMRIGHT, WMSZ_LEFT, WMSZ_RIGHT,
    WMSZ_TOP, WMSZ_TOPLEFT, WMSZ_TOPRIGHT,
};
use windows::core::{PCWSTR, Result, w};

const SUBCLASS_ID: usize = 0xA5A5;
const STATE_PROP: PCWSTR = w!("AspectRatioLockState");

struct State {
    frame_w: i32,
    frame_h: i32,
}

pub fn lock_aspect_ratio(window: impl HasWindowHandle, aspect_ratio: f64) -> Result<()> {
    assert!(
        aspect_ratio.is_finite() && aspect_ratio > 0.0,
        "aspect_ratio must be positive and finite, got {aspect_ratio}"
    );
    let hwnd = crate::rwh::hwnd(window);
    let ratio_bits = aspect_ratio.to_bits() as usize;

    // Safety: hwnd is live; subclass_proc has the SUBCLASSPROC ABI.
    unsafe { SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, ratio_bits).ok()? };

    // Cache the frame once, up front.
    if let Some((fw, fh)) = frame_size(hwnd) {
        let state = Box::into_raw(Box::new(State {
            frame_w: fw,
            frame_h: fh,
        }));
        unsafe {
            SetPropW(hwnd, STATE_PROP, Some(HANDLE(state as *mut _)))?;
        }
    }

    Ok(())
}

unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    ref_data: usize,
) -> LRESULT {
    match msg {
        WM_SIZING => {
            let ratio = f64::from_bits(ref_data as u64);
            // Safety: WM_SIZING lParam points to the proposed window rect.
            let rect = unsafe { &mut *(lparam.0 as *mut RECT) };
            if let Some(state) = get_state(hwnd) {
                // Safety: state is a live Box we own via the window property.
                let s = unsafe { &*state };
                constrain_to_ratio(rect, wparam.0 as u32, ratio, s.frame_w, s.frame_h);
            }
            LRESULT(1)
        }
        // Frame changes on DPI / style changes -> refresh the cache
        WM_DPICHANGED | WM_STYLECHANGED => {
            let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            if let Some(state) = get_state(hwnd) {
                if let Some((fw, fh)) = frame_size(hwnd) {
                    // Safety: exclusive access on the UI thread.
                    let s = unsafe { &mut *state };
                    s.frame_w = fw;
                    s.frame_h = fh;
                }
            }
            r
        }
        WM_NCDESTROY => {
            if let Some(state) = get_state(hwnd) {
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::RemovePropW(hwnd, STATE_PROP);
                    drop(Box::from_raw(state));
                }
            }
            let _ = unsafe { RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID) };
            unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}

fn get_state(hwnd: HWND) -> Option<*mut State> {
    unsafe {
        let h = GetPropW(hwnd, STATE_PROP);
        if h.0.is_null() {
            None
        } else {
            Some(h.0 as *mut State)
        }
    }
}

fn constrain_to_ratio(rect: &mut RECT, edge: u32, ratio: f64, frame_w: i32, frame_h: i32) {
    let client_w = (rect.right - rect.left - frame_w).max(0) as f64;
    let client_h = (rect.bottom - rect.top - frame_h).max(0) as f64;

    match edge {
        // Width-driven: keep the dragged vertical edge, derive height from width.
        WMSZ_LEFT | WMSZ_RIGHT | WMSZ_BOTTOMLEFT | WMSZ_BOTTOMRIGHT => {
            let h = (client_w / ratio).round() as i32 + frame_h;
            match edge {
                WMSZ_TOPLEFT | WMSZ_TOPRIGHT => rect.top = rect.bottom - h,
                _ => rect.bottom = rect.top + h,
            }
            if edge == WMSZ_LEFT || edge == WMSZ_RIGHT {
                rect.bottom = rect.top + h;
            }
        }
        // Height-driven: keep the dragged horizontal edge, derive width from height.
        WMSZ_TOP | WMSZ_BOTTOM => {
            let w = (client_h * ratio).round() as i32 + frame_w;
            rect.right = rect.left + w;
        }
        WMSZ_TOPLEFT | WMSZ_TOPRIGHT => {
            let h = (client_w / ratio).round() as i32 + frame_h;
            rect.top = rect.bottom - h;
        }
        _ => {}
    }
}

fn frame_size(hwnd: HWND) -> Option<(i32, i32)> {
    let mut outer = RECT::default();
    let mut client = RECT::default();
    // Safety: both pointers refer to locally owned RECTs.
    unsafe {
        GetWindowRect(hwnd, &mut outer).ok()?;
        GetClientRect(hwnd, &mut client).ok()?;
    }
    Some((
        (outer.right - outer.left) - (client.right - client.left),
        (outer.bottom - outer.top) - (client.bottom - client.top),
    ))
}
