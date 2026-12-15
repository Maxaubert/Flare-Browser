//! The system's "Open" dialog for one picture (the new tab's background, look pick 10.7A). It blocks until the
//! person answers, so it runs on a thread of its own, never the window's; COM is started for the call and closed
//! again when this call opened it.

use std::path::PathBuf;

/// Shows the Open dialog for one picture, owned by `owner` (a window handle; 0 for none), and answers the file's
/// path. None when it was cancelled or could not be shown. Call it on a thread that is not the window's.
#[cfg(windows)]
pub fn pick_picture(owner: isize) -> Option<PathBuf> {
    use windows::Win32::Foundation::{HWND, RPC_E_CHANGED_MODE};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FileOpenDialog, IFileOpenDialog,
        SIGDN_FILESYSPATH,
    };
    use windows::core::w;

    // SAFETY: COM init on this thread; S_FALSE and a changed mode are fine.
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if hr.is_err() && hr != RPC_E_CHANGED_MODE {
        return None;
    }
    let path = (|| {
        // SAFETY: a COM object made and used on this thread, released when it drops before COM is closed.
        let dialog: IFileOpenDialog =
            unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }.ok()?;
        let filter = [COMDLG_FILTERSPEC {
            pszName: w!("Pictures (PNG, JPEG)"),
            pszSpec: w!("*.png;*.jpg;*.jpeg"),
        }];
        // SAFETY: the filter's strings are static; the calls are on the object's own thread.
        unsafe {
            let opts = dialog.GetOptions().ok()?;
            dialog
                .SetOptions(opts | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST)
                .ok()?;
            dialog.SetFileTypes(&filter).ok()?;
            dialog
                .SetTitle(w!("Choose a picture for the new tab"))
                .ok()?;
            dialog.Show(Some(HWND(owner as *mut _))).ok()?;
            let item = dialog.GetResult().ok()?;
            let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let text = name.to_string().ok();
            CoTaskMemFree(Some(name.0 as *const _));
            text.map(PathBuf::from)
        }
    })();
    if hr.is_ok() {
        // SAFETY: balances the successful CoInitializeEx above on the same thread.
        unsafe { CoUninitialize() };
    }
    path
}

/// No dialog off Windows.
#[cfg(not(windows))]
pub fn pick_picture(_owner: isize) -> Option<PathBuf> {
    None
}
