use std::{
    path::PathBuf,
    sync::mpsc::{self, Sender},
};

use bon::Builder;
use webview2_com_sys::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions,
    ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler,
    ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler_Impl, ICoreWebView2Environment,
    ICoreWebView2EnvironmentOptions, ICoreWebView2EnvironmentOptions_Impl,
};
use windows::core::{BOOL, Error, HRESULT, HSTRING, PCWSTR, PWSTR, Ref, Result, implement};

#[implement(ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler)]
struct Callback {
    tx: Sender<Result<ICoreWebView2Environment>>,
}

impl ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler_Impl for Callback_Impl {
    fn Invoke(&self, errorcode: HRESULT, result: Ref<ICoreWebView2Environment>) -> Result<()> {
        let ret = errorcode.ok().and_then(|_| result.ok().cloned());
        self.tx.send(ret).map_err(|_| Error::empty()) // TODO: proper error: channel is closed
    }
}

// TODO: store as WString in builder, saving reallocations
// TODO: optionally expose set-callbacks
// TODO: split builder and COM object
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
        if let Some(current_value) = &self.additional_browser_args {
            let string = HSTRING::from(current_value);
            unsafe { *value = PWSTR::from_raw(string.as_ptr() as *mut _) }; // TODO: check safety
        }

        Ok(())
    }

    fn AllowSingleSignOnUsingOSPrimaryAccount(&self, allow: *mut BOOL) -> Result<()> {
        unsafe { *allow = BOOL::from(self.allow_sso_with_os_account) };
        Ok(())
    }

    fn Language(&self, value: *mut PWSTR) -> Result<()> {
        if let Some(current_value) = &self.language {
            let string = HSTRING::from(current_value);
            unsafe { *value = PWSTR::from_raw(string.as_ptr() as *mut _) }; // TODO: check safety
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

    fn TargetCompatibleBrowserVersion(&self, _: *mut PWSTR) -> Result<()> {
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

        let (tx, rx) = mpsc::channel();

        let callback = Callback { tx };
        let callback = ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler::from(callback);

        maybe_pass_string!(userdatafolder = options.user_data_folder);
        maybe_pass_string!(browserexecutablefolder = options.browser_executable_folder);

        let options = ICoreWebView2EnvironmentOptions::from(options);

        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                browserexecutablefolder,
                userdatafolder,
                &options,
                &callback,
            )?
        };

        rx.recv().map_err(|_| Error::empty()).flatten()
    }
}
