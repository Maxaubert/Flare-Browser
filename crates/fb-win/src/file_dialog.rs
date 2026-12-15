//! The system's "Open" dialog for one picture (the new tab's background, look pick 10.7A). It blocks until the
//! person answers, so it runs on a thread of its own, never the window's; COM is started for the call and closed
//! again when this call opened it.

use std::path::PathBuf;

/// Shows the Open dialog for one picture, owned by `owner` (a window handle; 0 for none), and answers the file's
/// path. None when it was cancelled or could not be shown. Call it on a thread that is not the window's.
#[cfg(windows)]
pub fn pick_picture(owner: isize) -> Option<PathBuf> {
    pick(owner, Pick::Picture)
}

/// Shows the Open dialog for one video (MP4 or WebM), as [`pick_picture`] does.
#[cfg(windows)]
pub fn pick_video(owner: isize) -> Option<PathBuf> {
    pick(owner, Pick::Video)
}

#[cfg(windows)]
#[derive(Clone, Copy)]
enum Pick {
    Picture,
    Video,
}

#[cfg(windows)]
fn pick(owner: isize, what: Pick) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::Foundation::{HWND, RPC_E_CHANGED_MODE};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_DONTADDTORECENT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST,
        FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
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
        let filter = [match what {
            Pick::Picture => COMDLG_FILTERSPEC {
                pszName: w!("Pictures (PNG, JPEG)"),
                pszSpec: w!("*.png;*.jpg;*.jpeg"),
            },
            Pick::Video => COMDLG_FILTERSPEC {
                pszName: w!("Videos (MP4, WebM)"),
                pszSpec: w!("*.mp4;*.webm"),
            },
        }];
        // SAFETY: the filter's strings are static; the calls are on the object's own thread.
        unsafe {
            let opts = dialog.GetOptions().ok()?;
            // A file on disk that exists; and the pick is not added to the person's "recent files" list.
            dialog
                .SetOptions(
                    opts | FOS_FORCEFILESYSTEM
                        | FOS_FILEMUSTEXIST
                        | FOS_PATHMUSTEXIST
                        | FOS_DONTADDTORECENT,
                )
                .ok()?;
            dialog.SetFileTypes(&filter).ok()?;
            dialog
                .SetTitle(match what {
                    Pick::Picture => w!("Choose a picture for the new tab"),
                    Pick::Video => w!("Choose a video for the new tab"),
                })
                .ok()?;
            // No owner (0): the dialog has none; a cancel is an error code, and so is any failure to show.
            let owner = (owner != 0).then_some(HWND(owner as *mut _));
            dialog.Show(owner).ok()?;
            let item = dialog.GetResult().ok()?;
            let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            // The path as UTF-16, whole: a name with an unpaired surrogate is kept as Windows has it.
            let path = std::ffi::OsString::from_wide(name.as_wide());
            CoTaskMemFree(Some(name.0 as *const _));
            Some(PathBuf::from(path))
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

/// No dialog off Windows.
#[cfg(not(windows))]
pub fn pick_video(_owner: isize) -> Option<PathBuf> {
    None
}
