use std::path::PathBuf;

use bon::Builder;
use webview2_com_sys::Microsoft::Web::WebView2::Win32::{
    CORE_WEBVIEW_TARGET_PRODUCT_VERSION, CreateCoreWebView2EnvironmentWithOptions,
    ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler,
    ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler_Impl, ICoreWebView2Environment,
    ICoreWebView2EnvironmentOptions, ICoreWebView2EnvironmentOptions_Impl,
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::Com::{
            COWAIT_DISPATCH_CALLS, COWAIT_DISPATCH_WINDOW_MESSAGES, CoWaitForMultipleHandles,
        },
        System::Threading::{CreateEventW, INFINITE, SetEvent},
    },
    core::{BOOL, Error, HRESULT, HSTRING, PCWSTR, PWSTR, Ref, Result, implement},
};

use co_str::{CoTaskMemString, co_pass_optional_string};
mod co_str {
    use windows::Win32::Foundation::E_OUTOFMEMORY;
    use windows::Win32::System::Com::{CoTaskMemAlloc, CoTaskMemFree};
    use windows::core::{Error, PCWSTR, PWSTR, Result};

    #[repr(transparent)]
    pub struct CoTaskMemString(PWSTR);

    impl CoTaskMemString {
        pub fn from_wide(wide: &[u16]) -> Result<Self> {
            let nul = wide.last().copied() != Some(0);
            let len = wide.len() + usize::from(nul);
            let bytes = len
                .checked_mul(std::mem::size_of::<u16>())
                .ok_or_else(Error::empty)?;
            unsafe {
                let ptr = CoTaskMemAlloc(bytes) as *mut u16;
                if ptr.is_null() {
                    return Err(E_OUTOFMEMORY.into());
                }
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                if nul {
                    ptr.add(wide.len()).write(0);
                }
                Ok(Self(PWSTR(ptr)))
            }
        }

        /// Relinquish ownership to a COM caller (which frees with `CoTaskMemFree`).
        pub fn into_raw(self) -> PWSTR {
            let ptr = self.0;
            std::mem::forget(self);
            ptr
        }
    }

    impl Drop for CoTaskMemString {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CoTaskMemFree(Some(self.0.0 as *const _)) };
            }
        }
    }

    impl CoTaskMemString {
        pub fn try_from_str(s: &str) -> Result<Self> {
            let wide: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
            Self::from_wide(&wide)
        }

        /// Copy a borrowed null-terminated wide string (e.g. a `PCWSTR` constant).
        /// Safety: `src` must point to a valid null-terminated wide string.
        pub unsafe fn try_from_pcwstr(src: PCWSTR) -> Result<Self> {
            if src.is_null() {
                return Ok(Self(PWSTR::null()));
            }
            let len = unsafe { PWSTR(src.0 as *mut u16).len() };
            let wide = unsafe { std::slice::from_raw_parts(src.0, len) };
            Self::from_wide(wide)
        }
    }

    pub fn co_pass_optional_string(value: &Option<String>) -> Result<PWSTR> {
        Ok(match value {
            Some(s) => CoTaskMemString::try_from_str(s)?.into_raw(),
            None => PWSTR::null(),
        })
    }
}

#[implement(ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler)]
struct Callback {
    result_ptr: *mut Option<Result<ICoreWebView2Environment>>,
    done_event: HANDLE,
}

impl ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler_Impl for Callback_Impl {
    fn Invoke(&self, errorcode: HRESULT, result: Ref<ICoreWebView2Environment>) -> Result<()> {
        let res = errorcode.ok().and_then(|_| result.ok().cloned());
        // SAFETY: `result_ptr` points to a valid `Option` on the calling thread's stack.
        // The calling thread is blocked in `CoWaitForMultipleHandles` and will not
        // access this memory until `done_event` is signaled.
        unsafe {
            *self.result_ptr = Some(res);
            let _ = SetEvent(self.done_event);
        }
        Ok(())
    }
}

#[implement(ICoreWebView2EnvironmentOptions)]
#[derive(Builder)]
#[builder(finish_fn(vis = ""))]
#[builder(on(String, into))]
#[builder(on(PathBuf, into))]
pub struct WebviewEnv {
    user_data_folder: Option<PathBuf>,
    browser_executable_folder: Option<PathBuf>,
    additional_browser_args: Option<String>,
    #[builder(default)]
    allow_sso_with_os_account: bool,
    language: Option<String>,
}

impl ICoreWebView2EnvironmentOptions_Impl for WebviewEnv_Impl {
    fn AdditionalBrowserArguments(&self, value: *mut PWSTR) -> Result<()> {
        unsafe {
            *value = co_pass_optional_string(&self.additional_browser_args)?;
        }
        Ok(())
    }

    fn Language(&self, value: *mut PWSTR) -> Result<()> {
        unsafe {
            *value = co_pass_optional_string(&self.language)?;
        }
        Ok(())
    }

    fn AllowSingleSignOnUsingOSPrimaryAccount(&self, allow: *mut BOOL) -> Result<()> {
        unsafe { *allow = BOOL::from(self.allow_sso_with_os_account) };
        Ok(())
    }

    fn TargetCompatibleBrowserVersion(&self, value: *mut PWSTR) -> Result<()> {
        unsafe {
            *value =
                CoTaskMemString::try_from_pcwstr(CORE_WEBVIEW_TARGET_PRODUCT_VERSION)?.into_raw();
        }
        Ok(())
    }

    fn SetAdditionalBrowserArguments(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn SetAllowSingleSignOnUsingOSPrimaryAccount(&self, _: BOOL) -> Result<()> {
        Ok(())
    }

    fn SetLanguage(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn SetTargetCompatibleBrowserVersion(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
}

macro_rules! maybe_pass_string {
    ($target:ident = $($source:tt)*) => { pastey::paste! {
        let [<$target _alloc>] = $($source)*.as_ref().map(|x| HSTRING::from(x.as_os_str()));
        let $target = [<$target _alloc>].map(|x| PCWSTR::from_raw(x.as_ptr())).unwrap_or(PCWSTR::null());
    }};
}

impl<S> WebviewEnvBuilder<S>
where
    S: webview_env_builder::IsComplete,
{
    pub fn define_over_com(self) -> Result<ICoreWebView2Environment> {
        let options = self.build();

        let mut result_slot: Option<Result<ICoreWebView2Environment>> = None;
        let done_event = unsafe { CreateEventW(None, true, false, PCWSTR::null())? };

        let callback = Callback {
            result_ptr: &mut result_slot as *mut _,
            done_event,
        };
        let callback = ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler::from(callback);

        maybe_pass_string!(be_ptr = options.browser_executable_folder);
        maybe_pass_string!(ud_ptr = options.user_data_folder);

        let options = ICoreWebView2EnvironmentOptions::from(options);

        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(be_ptr, ud_ptr, &options, &callback)?;
        }

        let wait_result = unsafe {
            CoWaitForMultipleHandles(
                (COWAIT_DISPATCH_CALLS | COWAIT_DISPATCH_WINDOW_MESSAGES).0 as _,
                INFINITE,
                &[done_event],
            )
        };

        let _ = unsafe { CloseHandle(done_event) };
        wait_result?;

        result_slot.unwrap_or(Err(Error::empty()))
    }
}
