//! The chat page's text rules have node tests: this is CI's way in to them; without node it says so and passes.

use std::path::Path;
use std::process::Command;

#[test]
fn the_chat_page_passes_its_node_tests() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    match Command::new("node")
        .args(["--test", "tools/chat/test.mjs"])
        .current_dir(&root)
        .output()
    {
        Ok(out) => assert!(
            out.status.success(),
            "node tests failed:\n{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
        Err(_) => eprintln!("node is not installed: the chat page's tests were skipped"),
    }
}
