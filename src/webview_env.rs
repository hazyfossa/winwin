use std::sync::mpsc::{self, Sender};

use bon::Builder;
use webview2_com_sys::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions,
    ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler,
    ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler_Impl, ICoreWebView2Environment,
    ICoreWebView2EnvironmentOptions, ICoreWebView2EnvironmentOptions_Impl,
};
use windows::core::{BOOL, Error, HRESULT, HSTRING, PCWSTR, PWSTR, Ref, Result, implement};

use crate::WString;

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
#[implement(ICoreWebView2EnvironmentOptions)]
#[derive(Builder)]
struct Options {
    additional_browser_args: Option<String>,
    language: Option<String>,
    #[builder(default)]
    allow_sso_with_os_account: bool,
}

impl ICoreWebView2EnvironmentOptions_Impl for Options_Impl {
    fn AdditionalBrowserArguments(&self, value: *mut PWSTR) -> Result<()> {
        if let Some(current_value) = &self.additional_browser_args {
            let string = WString::new(&current_value).as_pwstr();
            unsafe { *value = string };
        }

        Ok(())
    }

    fn AllowSingleSignOnUsingOSPrimaryAccount(&self, allow: *mut BOOL) -> Result<()> {
        unsafe { *allow = BOOL::from(self.allow_sso_with_os_account) };
        Ok(())
    }

    fn Language(&self, value: *mut PWSTR) -> Result<()> {
        if let Some(current_value) = &self.language {
            let string = WString::new(&current_value).as_pwstr();
            unsafe { *value = string };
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

#[allow(private_interfaces)]
pub fn define_webview_environment(
    user_data_folder: &str,
    options: Options,
) -> Result<ICoreWebView2Environment> {
    let (tx, rx) = mpsc::channel();

    let callback = Callback { tx };
    let callback = ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler::from(callback);

    let user_data_folder = HSTRING::from(user_data_folder);

    let options = ICoreWebView2EnvironmentOptions::from(options);

    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(None, &user_data_folder, &options, &callback)?
    };

    rx.recv().map_err(|_| Error::empty()).flatten()
}
