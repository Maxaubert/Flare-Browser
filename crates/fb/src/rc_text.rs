//! The exe's icon and version resource, as resource-script text (copied from Flare's `rc_text.rs`, with
//! the browser's names). Pure: no dependency.
//! `build.rs` writes the text into OUT_DIR and compiles it; the tests below check it.

/// The app icon's resource id. The first icon is the one Explorer shows, and
/// `fb_win::window_icon::ICON_ID` loads the same number onto the windows.
pub const ICON_ID: u16 = 1;

/// Resource script text for `version` (the workspace version) and `icon_path` (the absolute path of
/// `build/icon.ico`, made by `tools/make-icon.py`). The numbers come from the first three parts of
/// `version`; the strings keep the whole text, so a pre-release reads as itself.
pub fn rc_text(version: &str, icon_path: &str) -> String {
    let [a, b, c] = numbers(version);
    let icon = icon_path.replace('\\', "\\\\");
    format!(
        r#"{ICON_ID} ICON "{icon}"
#include <winver.h>
VS_VERSION_INFO VERSIONINFO
FILEVERSION {a},{b},{c},0
PRODUCTVERSION {a},{b},{c},0
FILEFLAGSMASK 0x3fL
FILEOS 0x40004L
FILETYPE 0x1L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "Max"
            VALUE "FileDescription", "Flare Browser"
            VALUE "FileVersion", "{version}.0"
            VALUE "InternalName", "FlareBrowser"
            VALUE "LegalCopyright", "Copyright (c) Max"
            VALUE "OriginalFilename", "FlareBrowser.exe"
            VALUE "ProductName", "Flare Browser"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#
    )
}

/// The `major.minor.patch` numbers of `version`; a part that is missing or not a number is 0.
/// A pre-release suffix (`-beta.1`) is not a number and is cut off first.
fn numbers(version: &str) -> [u16; 3] {
    let core = version.split(['-', '+']).next().unwrap_or("");
    let mut out = [0u16; 3];
    for (slot, part) in out.iter_mut().zip(core.split('.')) {
        *slot = part.parse().unwrap_or(0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_numbers_and_the_names_are_the_browsers() {
        let t = rc_text("1.2.3-beta.1", "C:/x/build/icon.ico");
        assert!(t.contains("FILEVERSION 1,2,3,0"));
        assert!(t.contains("\"ProductVersion\", \"1.2.3-beta.1\""));
        assert!(t.contains("\"OriginalFilename\", \"FlareBrowser.exe\""));
        assert!(t.contains("\"ProductName\", \"Flare Browser\""));
    }

    #[test]
    fn the_icon_comes_first_with_its_backslashes_doubled() {
        let t = rc_text("0.1.0", r"C:\repo\build\icon.ico");
        assert!(t.starts_with("1 ICON \"C:\\\\repo\\\\build\\\\icon.ico\"\n"));
        assert_eq!(t.matches(" ICON ").count(), 1);
    }

    #[test]
    fn the_icon_id_is_the_one_the_windows_load() {
        assert_eq!(ICON_ID, fb_win::window_icon::ICON_ID);
    }

    #[test]
    fn junk_numbers_read_as_zero() {
        assert_eq!(numbers("x.7"), [0, 7, 0]);
        assert_eq!(numbers(""), [0, 0, 0]);
    }
}
