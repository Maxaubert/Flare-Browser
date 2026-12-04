//! The exe's version resource, as resource-script text (copied from Flare's `rc_text.rs`, with the
//! browser's names and no icon yet: the app icon comes with the design pass). Pure: no dependency.
//! `build.rs` writes the text into OUT_DIR and compiles it; the tests below check it.

/// Resource script text for `version` (the workspace version). The numbers come from the first three
/// parts of `version`; the strings keep the whole text, so a pre-release reads as itself.
pub fn rc_text(version: &str) -> String {
    let [a, b, c] = numbers(version);
    format!(
        r#"#include <winver.h>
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
        let t = rc_text("1.2.3-beta.1");
        assert!(t.contains("FILEVERSION 1,2,3,0"));
        assert!(t.contains("\"ProductVersion\", \"1.2.3-beta.1\""));
        assert!(t.contains("\"OriginalFilename\", \"FlareBrowser.exe\""));
        assert!(t.contains("\"ProductName\", \"Flare Browser\""));
    }

    #[test]
    fn junk_numbers_read_as_zero() {
        assert_eq!(numbers("x.7"), [0, 7, 0]);
        assert_eq!(numbers(""), [0, 0, 0]);
    }
}
