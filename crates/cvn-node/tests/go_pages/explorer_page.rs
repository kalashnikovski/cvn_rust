//! From `explorer_page_test.go`: its three tests, the first two in full and
//! the third in part.
//!
//! The Go tests move into an empty folder (`os.Chdir`) and say where the
//! program is by setting a package variable (`programFolder`). The Rust
//! program has no such variable: `explorer_page` looks in the folder the
//! process was started in and then beside the program's own file
//! (`std::env::current_exe`). So here the process moves into an empty folder,
//! and a page "beside the program" is a file put beside the test program
//! itself, and taken away again when the test ends. The folder a process is in
//! is the process's, not the test's, so these three tests wait for one another.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use cvn_node::pages::explorer_page;

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Moves the process into a new, empty folder, as a seed runs in the folder of
/// its chain, and moves back when this is dropped (Go:
/// `startedInAnEmptyFolder`).
struct StartedInAnEmptyFolder {
    before: PathBuf,
    folder: tempfile::TempDir,
}

fn started_in_an_empty_folder() -> StartedInAnEmptyFolder {
    let before = std::env::current_dir().expect("the folder the test is in");
    let folder = tempfile::tempdir().expect("a new folder");
    std::env::set_current_dir(folder.path()).expect("moving into it");
    StartedInAnEmptyFolder { before, folder }
}

impl StartedInAnEmptyFolder {
    fn path(&self) -> &Path {
        self.folder.path()
    }
}

impl Drop for StartedInAnEmptyFolder {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.before);
    }
}

/// The folder the program is in, as the node reads it.
fn program_folder() -> PathBuf {
    std::env::current_exe()
        .expect("the test program's own file")
        .parent()
        .expect("its folder")
        .to_path_buf()
}

/// A page put beside the program, taken away when this is dropped.
struct BesideTheProgram(PathBuf);

fn beside_the_program(page: &str) -> BesideTheProgram {
    let place = program_folder().join("explorer.html");
    assert!(
        !place.exists(),
        "set-up: a page is already beside the test program"
    );
    std::fs::write(&place, page).expect("writing the page beside the program");
    BesideTheProgram(place)
}

impl Drop for BesideTheProgram {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A seed set up by deploy/install_seed.sh runs in /var/lib/cvn_seed/NETWORK,
/// and the page is with the program in /opt/cvn_node. Every seed showed one
/// bare line in place of the explorer until the node looked there too.
///
/// Go: TestTheExplorerPageIsFoundBesideTheProgramWhenTheNodeRunsElsewhere
#[test]
fn the_explorer_page_is_found_beside_the_program_when_the_node_runs_elsewhere() {
    let _alone = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|gone| gone.into_inner());
    let _in_a_folder = started_in_an_empty_folder();
    let _page = beside_the_program("beside the program");

    let page = explorer_page().expect("the page beside the program was not found");
    assert!(
        page == b"beside the program",
        "read {:?}, want the page beside the program",
        String::from_utf8_lossy(&page)
    );
}

/// Go: TestTheExplorerPageInTheFolderTheNodeWasStartedInComesFirst
#[test]
fn the_explorer_page_in_the_folder_the_node_was_started_in_comes_first() {
    let _alone = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|gone| gone.into_inner());
    let here = started_in_an_empty_folder();
    std::fs::write(here.path().join("explorer.html"), "where it was started")
        .expect("writing the page");
    let _page = beside_the_program("beside the program");

    let page = explorer_page().expect("a page was not found");
    assert!(
        page == b"where it was started",
        "read {:?}, want the page in the folder the node was started in",
        String::from_utf8_lossy(&page)
    );
}

/// In part. The Go test first puts the program in an empty folder of its own,
/// and then in no folder at all (`programIsIn(t, "")`, "the program's folder is
/// not known"). The first is the test program's own folder here, with no page
/// in it. The second is left out: the Rust node cannot be told that the
/// program's folder is not known (`std::env::current_exe` is what it asks), so
/// it needs a way to give `explorer_page` the program's folder.
///
/// Go: TestWithNoExplorerPageAnywhereTheNodeSaysSo
#[test]
fn with_no_explorer_page_anywhere_the_node_says_so() {
    let _alone = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|gone| gone.into_inner());
    let _in_a_folder = started_in_an_empty_folder();
    assert!(
        !program_folder().join("explorer.html").exists(),
        "set-up: a page is beside the test program"
    );
    assert!(
        explorer_page().is_none(),
        "a page was read although there is none"
    );
    // Left out: the same with the program's folder not known.
}
