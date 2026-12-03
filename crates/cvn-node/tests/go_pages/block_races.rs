//! From `block_races_test.go`: its one test, in full.

use cvn_node::races::{NOT_BEGUN_SINCE, Races, race_percent};

use crate::support::NOW;

/// Two miners finding a block at the same height is one race, however many
/// times it is heard of. A new start counts from nothing.
///
/// Go: TestRacesAreCountedOncePerHeight
#[test]
fn races_are_counted_once_per_height() {
    // The Go count keeps its time in the package; here the count is given the
    // moment it begins and the moment of each race, as the node's clock says.
    let counted = Races::new();
    counted.begin(100, NOW);
    let (races, blocks, _) = counted.count(100);
    assert!(
        races == 0 && blocks == 0,
        "a fresh count reads {races} of {blocks}"
    );
    // The same height heard of twice (both miners send their block) is one race.
    counted.note(105, 105, "aaaa", "bbbb", NOW);
    counted.note(105, 105, "bbbb", "aaaa", NOW);
    counted.note(108, 108, "cccc", "dddd", NOW);
    let (races, blocks, since) = counted.count(120);
    assert!(
        races == 2 && blocks == 20 && since != NOT_BEGUN_SINCE,
        "counted {races} races over {blocks} blocks; want 2 over 20"
    );
    let got = race_percent(races, blocks);
    assert!(got == "10.0%", "2 in 20 is shown as {got}");
    let got = race_percent(0, 0);
    assert!(got == "0%", "no blocks at all is shown as {got}");
    // Starting again starts from nothing.
    counted.begin(120, NOW);
    let (races, _, _) = counted.count(125);
    assert!(races == 0, "a new start kept {races} old races");
}
