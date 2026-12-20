//! The new tab page's pure scripts (`tools/ntp/test.mjs`) run under node when it is on the PATH (look N1).
//! The repo's CI has no node step, so this test is its way in; without node it says so and passes.

use std::path::Path;
use std::process::Command;

#[test]
fn the_new_tab_scripts_pass_their_node_tests() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let test = root.join("tools/ntp/test.mjs");
    let ran = Command::new("node")
        .arg("--test")
        .arg(&test)
        .current_dir(&root)
        .output();
    match ran {
        Ok(out) => assert!(
            out.status.success(),
            "node tests failed:\n{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
        Err(_) => eprintln!("node is not installed: the page's script tests were skipped"),
    }
}
