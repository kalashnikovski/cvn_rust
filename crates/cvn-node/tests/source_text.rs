//! Every Rust file of the workspace is plain text.
//!
//! `crates/cvn-node/src/proofs.rs` held a raw NUL byte inside a character
//! literal from 16 December 2026 to 17 December 2026. It compiled the same
//! as `'\0'`, but git and GitHub took the whole file for binary and showed
//! no difference in it, so a reviewer reading the commits of release
//! candidates 20 and 21 saw nothing of the file that held most of the
//! change. A byte the eye cannot see is written as an escape instead.

use std::path::{Path, PathBuf};

/// Every `.rs` file under `folder`, leaving out what builds write.
fn rust_files(folder: &Path, found: &mut Vec<PathBuf>) {
    let entries =
        std::fs::read_dir(folder).unwrap_or_else(|why| panic!("{}: {why}", folder.display()));
    for entry in entries {
        let entry = entry.expect("an entry of the folder");
        let path = entry.path();
        let name = entry.file_name();
        if entry.file_type().expect("what the entry is").is_dir() {
            if name != "target" && name != "node_modules" {
                rust_files(&path, found);
            }
        } else if path.extension().is_some_and(|ending| ending == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn no_rust_file_of_the_workspace_holds_a_control_byte_but_tab_and_line_ends() {
    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    rust_files(&crates, &mut files);
    assert!(
        files.len() > 100,
        "set-up: the workspace's Rust files were not found ({} of them)",
        files.len()
    );
    let mut faults = Vec::new();
    for file in &files {
        let bytes = std::fs::read(file).unwrap_or_else(|why| panic!("{}: {why}", file.display()));
        for (line, text) in bytes.split(|byte| *byte == b'\n').enumerate() {
            if let Some(byte) = text
                .iter()
                .find(|byte| byte.is_ascii_control() && !matches!(byte, b'\t' | b'\r'))
            {
                faults.push(format!("{}:{}: byte {byte:#04x}", file.display(), line + 1));
            }
        }
    }
    assert!(
        faults.is_empty(),
        "write these as escapes, so that git reads the file as text:\n{}",
        faults.join("\n")
    );
}
