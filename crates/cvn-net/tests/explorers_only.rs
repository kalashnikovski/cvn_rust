//! A node that follows Bitcoin through block explorers alone, when its
//! newest blocks are replaced.
//!
//! This is one of the few places where the Rust code does not do as the Go
//! program does, on purpose (number 78 in `PARITY.md`; Nikola's word of 4
//! December 2026: mend it in the Rust program). The Go program asks for the
//! page of ten blocks above its newest; if that page does not join what it
//! holds it asks once for the page that ends at its own height, and shows
//! that page by itself. A branch no longer than the one held is not taken,
//! so a node whose newest blocks were replaced stays where it is, round
//! after round. The Rust code shows the lower page together with what it
//! fetched above it, and goes on looking lower, a page at a time, until the
//! explorer's blocks join what it holds.
//!
//! `vectors/explorers_only.json` holds every page an explorer serves of a
//! made-up Bitcoin chain at three moments, and how far the Go program
//! follows at each. It was written by `node/answer_key_explorers_test.go`
//! in the Go project. The Rust follower is shown the same pages.

use std::collections::HashMap;
use std::sync::Mutex;

use cvn_core::bitcoin_chain::BitcoinFigures;
use cvn_core::hash::decode_hex;
use cvn_net::bitcoin_peers::{
    BitcoinFollower, BitcoinSetting, BitcoinSources, EXPLORER_LOOKS_LOWER,
    EXPLORER_PAGES_PER_ROUND, trim_space_as_go,
};
use serde_json::Value;

const EXPLORER: &str = "http://explorer.test";

fn answers() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../vectors/explorers_only.json"
    );
    let text = std::fs::read_to_string(path).expect("vectors/explorers_only.json");
    let file: Value = serde_json::from_str(&text).expect("the answers are JSON");
    file["answers"].clone()
}

fn number(value: &Value, name: &str) -> i64 {
    value[name]
        .as_i64()
        .unwrap_or_else(|| panic!("no number called {name}"))
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name]
        .as_str()
        .unwrap_or_else(|| panic!("no text called {name}"))
}

/// One explorer, which serves the pages it was given, and nobody on the
/// Bitcoin network.
#[derive(Default)]
struct Explorer {
    pages: Mutex<HashMap<String, (i64, Vec<u8>)>>,
    asked: Mutex<Vec<String>>,
}

impl Explorer {
    /// Goes over to the chain of a moment in the answers.
    fn hold(&self, moment: &Value) {
        let pages = moment["pages"].as_object().expect("the pages");
        *self.pages.lock().unwrap() = pages
            .iter()
            .map(|(path, page)| {
                let body = decode_hex(text(page, "body")).expect("a body in hex");
                (path.clone(), (number(page, "status"), body))
            })
            .collect();
        self.asked.lock().unwrap().clear();
    }

    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

impl BitcoinSources for Explorer {
    fn find_bitcoin_peers(&self) -> Vec<String> {
        Vec::new()
    }

    fn explorers(&self) -> Vec<String> {
        vec![EXPLORER.to_string()]
    }

    fn get(&self, url: &str, _at_most: u64) -> Option<Vec<u8>> {
        let path = url.strip_prefix(EXPLORER)?;
        self.asked.lock().unwrap().push(path.to_string());
        let pages = self.pages.lock().unwrap();
        let (status, body) = pages.get(path)?;
        (*status == 200).then(|| trim_space_as_go(body).to_vec())
    }
}

fn header_of(moment: &Value, start: i64, height: i64) -> &str {
    moment["headers"][usize::try_from(height - start).expect("a height from the start on")]
        .as_str()
        .expect("a header")
}

#[test]
fn a_node_that_follows_explorers_alone_moves_over_when_its_newest_blocks_are_replaced() {
    let answers = answers();
    let start = number(&answers, "start_height");
    let setting = BitcoinSetting {
        figures: BitcoinFigures {
            period_blocks: number(&answers, "period_blocks"),
            period_seconds: number(&answers, "period_seconds"),
            easiest_bits: number(&answers, "easiest_bits") as u32,
        },
        start_height: start,
        start_header: text(&answers, "start_header").to_string(),
        anchor_easiest_bits: number(&answers, "anchor_easiest_bits") as u32,
    };
    let follower = BitcoinFollower::new(number(&answers, "height"), &setting).expect("a follower");
    let explorer = Explorer::default();
    let moments = answers["moments"].as_array().expect("the moments");
    assert_eq!(moments.len(), 3);

    // The chain a node follows first: both programs follow it to its end.
    let first = &moments[0];
    explorer.hold(first);
    assert_eq!(number(first, "tip"), 846);
    assert_eq!(follower.advance(&explorer), 846);
    assert_eq!(number(first, "go_tip"), 846, "the Go program");
    assert_eq!(
        follower.header_at(846).as_deref(),
        Some(text(first, "go_header")),
        "the header held at the newest height is the Go program's"
    );
    assert_eq!(
        follower.advance(&explorer),
        846,
        "nothing new, nothing done"
    );

    // The explorer goes over to a branch that parts three blocks down and
    // is twenty-four blocks further on. The Go program stays at block 846
    // on the branch that was replaced, this round and the next.
    let replaced = &moments[1];
    explorer.hold(replaced);
    assert_eq!(number(replaced, "tip"), 870);
    assert_eq!(
        (number(replaced, "go_tip"), number(replaced, "go_tip_again")),
        (846, 846),
        "the Go program stays where it was"
    );
    assert_eq!(
        text(replaced, "go_header"),
        text(first, "go_header"),
        "the Go program still holds the block that was replaced"
    );
    // The Rust follower moves over, in one round.
    assert_eq!(
        follower.advance(&explorer),
        870,
        "the follower did not move over"
    );
    assert!(
        explorer.asked() <= 6,
        "{} pages were asked for",
        explorer.asked()
    );
    for height in [843, 844, 845, 846, 870] {
        assert_eq!(
            follower.header_at(height).as_deref(),
            Some(header_of(replaced, start, height)),
            "the header held at {height} is not the explorer's"
        );
    }
    assert_eq!(
        header_of(replaced, start, 843),
        header_of(first, start, 843)
    );
    assert_ne!(
        header_of(replaced, start, 844),
        header_of(first, start, 844)
    );
    assert_eq!(follower.advance(&explorer), 870);

    // And to a branch that parts sixteen blocks below the first chain's
    // newest block, further down than one page. The Go program stays here
    // too. The Rust follower looks lower a page at a time until the
    // explorer's blocks join what it holds, and moves over.
    let deep = &moments[2];
    explorer.hold(deep);
    assert_eq!(number(deep, "tip"), 875);
    assert_eq!(
        (number(deep, "go_tip"), number(deep, "go_tip_again")),
        (846, 846),
        "the Go program stays where it was"
    );
    assert_eq!(
        follower.advance(&explorer),
        875,
        "the follower did not move over"
    );
    assert!(
        explorer.asked() <= 8,
        "{} pages were asked for",
        explorer.asked()
    );
    for height in [830, 831, 846, 870, 875] {
        assert_eq!(
            follower.header_at(height).as_deref(),
            Some(header_of(deep, start, height)),
            "the header held at {height} is not the explorer's"
        );
    }
    assert_ne!(header_of(deep, start, 831), header_of(replaced, start, 831));
}

// The looking lower has an allowance of its own: six pages for one explorer
// in one round. An explorer whose blocks never join what the node holds is
// asked for its height, the page above, and six pages lower, and nothing
// changes. (Without the allowance it would use up the sixty pages of the
// whole round, and the explorers after it would not be asked.) The node
// here has followed to block 875, so that seven pages lower would still be
// above its starting block: it is the allowance that stops the looking.
#[test]
fn an_explorer_whose_blocks_never_join_is_asked_to_look_lower_six_times_and_no_more() {
    let answers = answers();
    let start = number(&answers, "start_height");
    let moments = answers["moments"].as_array().expect("the moments");
    let setting = BitcoinSetting {
        figures: BitcoinFigures {
            period_blocks: number(&answers, "period_blocks"),
            period_seconds: number(&answers, "period_seconds"),
            easiest_bits: number(&answers, "easiest_bits") as u32,
        },
        start_height: start,
        start_header: text(&answers, "start_header").to_string(),
        anchor_easiest_bits: number(&answers, "anchor_easiest_bits") as u32,
    };
    let follower = BitcoinFollower::new(number(&answers, "height"), &setting).expect("a follower");
    let explorer = Explorer::default();
    for (moment, tip) in moments.iter().zip([846, 870, 875]) {
        explorer.hold(moment);
        assert_eq!(follower.advance(&explorer), tip, "set-up");
    }
    assert!(
        875 - 10 * (EXPLORER_LOOKS_LOWER as i64 + 1) >= start,
        "set-up"
    );

    // The explorer now says Bitcoin is at block 900, and whatever page is
    // asked for, it serves ten blocks of the branch the node left, which
    // join nothing it holds.
    explorer.hold(&moments[1]);
    {
        let mut pages = explorer.pages.lock().unwrap();
        let (status, above) = pages.get("/blocks/870").cloned().expect("the page");
        pages.clear();
        pages.insert("/blocks/tip/height".to_string(), (status, b"900".to_vec()));
        for top in 0..=900 {
            pages.insert(format!("/blocks/{top}"), (status, above.clone()));
        }
    }
    assert_eq!(follower.advance(&explorer), 875, "the newest block changed");
    assert_eq!(
        explorer.asked(),
        2 + EXPLORER_LOOKS_LOWER,
        "how many questions were put in one round: {:?}",
        explorer.asked.lock().unwrap()
    );
    const { assert!(EXPLORER_LOOKS_LOWER < EXPLORER_PAGES_PER_ROUND / 2) };
}

// A page of blocks may have a block missing in its middle: one whose hashes
// cannot be read is left out (`headers_of_page`). What was fetched above is
// joined to the page below only as far as each block names the one before
// it, so the blocks after the gap are left off, and the round goes on from
// where the joined run ended. The node still ends at the explorer's newest
// block.
#[test]
fn a_page_with_a_block_missing_is_joined_only_as_far_as_its_blocks_follow_one_another() {
    let answers = answers();
    let start = number(&answers, "start_height");
    let moments = answers["moments"].as_array().expect("the moments");
    let setting = BitcoinSetting {
        figures: BitcoinFigures {
            period_blocks: number(&answers, "period_blocks"),
            period_seconds: number(&answers, "period_seconds"),
            easiest_bits: number(&answers, "easiest_bits") as u32,
        },
        start_height: start,
        start_header: text(&answers, "start_header").to_string(),
        anchor_easiest_bits: number(&answers, "anchor_easiest_bits") as u32,
    };
    let follower = BitcoinFollower::new(number(&answers, "height"), &setting).expect("a follower");
    let explorer = Explorer::default();
    explorer.hold(&moments[0]);
    assert_eq!(follower.advance(&explorer), 846);

    // The explorer goes over to the branch that parts three blocks down.
    // On the first page a node at 846 asks for (847 to 856), block 852 has
    // a hash that cannot be read.
    let replaced = &moments[1];
    explorer.hold(replaced);
    {
        let mut pages = explorer.pages.lock().unwrap();
        let (status, body) = pages.get("/blocks/856").cloned().expect("the page");
        let mut blocks: Vec<Value> = serde_json::from_slice(&body).expect("a page of blocks");
        assert_eq!(blocks.len(), 10, "set-up: ten blocks to a page");
        let spoilt = blocks
            .iter_mut()
            .find(|block| block["height"].as_i64() == Some(852))
            .expect("block 852 on the page");
        spoilt["merkle_root"] = Value::String("not a hash".to_string());
        let body = serde_json::to_vec(&blocks).expect("the page written again");
        pages.insert("/blocks/856".to_string(), (status, body));
    }
    assert_eq!(
        follower.advance(&explorer),
        870,
        "the follower did not reach the explorer's newest block"
    );
    for height in [846, 851, 852, 853, 870] {
        assert_eq!(
            follower.header_at(height).as_deref(),
            Some(header_of(replaced, start, height)),
            "the header held at {height} is not the explorer's"
        );
    }
}

/// Two explorers, asked in the order they are named: the first serves pages
/// that join nothing the node holds, the second the chain as it is.
struct BrokenThenSound {
    broken: Explorer,
    sound: Explorer,
}

impl BitcoinSources for BrokenThenSound {
    fn find_bitcoin_peers(&self) -> Vec<String> {
        Vec::new()
    }

    fn explorers(&self) -> Vec<String> {
        vec!["http://broken.test".to_string(), EXPLORER.to_string()]
    }

    fn shuffled(&self, list: Vec<String>) -> Vec<String> {
        list
    }

    fn get(&self, url: &str, at_most: u64) -> Option<Vec<u8>> {
        match url.strip_prefix("http://broken.test") {
            Some(path) => self.broken.get(&format!("{EXPLORER}{path}"), at_most),
            None => self.sound.get(url, at_most),
        }
    }
}

// An explorer whose blocks never join what the node holds, asked first,
// does not keep the next explorer from being asked: the node moves over to
// the chain the second explorer serves, in the same round.
#[test]
fn a_broken_explorer_asked_first_leaves_the_next_explorer_its_turn() {
    let answers = answers();
    let start = number(&answers, "start_height");
    let moments = answers["moments"].as_array().expect("the moments");
    let setting = BitcoinSetting {
        figures: BitcoinFigures {
            period_blocks: number(&answers, "period_blocks"),
            period_seconds: number(&answers, "period_seconds"),
            easiest_bits: number(&answers, "easiest_bits") as u32,
        },
        start_height: start,
        start_header: text(&answers, "start_header").to_string(),
        anchor_easiest_bits: number(&answers, "anchor_easiest_bits") as u32,
    };
    let follower = BitcoinFollower::new(number(&answers, "height"), &setting).expect("a follower");
    let sources = BrokenThenSound {
        broken: Explorer::default(),
        sound: Explorer::default(),
    };
    sources.sound.hold(&moments[0]);
    sources.broken.hold(&moments[0]);
    assert_eq!(follower.advance(&sources), 846);

    // The sound explorer goes over to the branch that parts three blocks
    // down. The broken one says the same height, and serves the same ten
    // blocks whatever page is asked for.
    let replaced = &moments[1];
    sources.sound.hold(replaced);
    sources.broken.hold(replaced);
    {
        let mut pages = sources.broken.pages.lock().unwrap();
        let above = pages.get("/blocks/870").cloned().expect("the page");
        let height = pages
            .get("/blocks/tip/height")
            .cloned()
            .expect("the height");
        pages.clear();
        pages.insert("/blocks/tip/height".to_string(), height);
        for top in 0..=900 {
            pages.insert(format!("/blocks/{top}"), above.clone());
        }
    }
    assert_eq!(
        follower.advance(&sources),
        870,
        "the node did not move over to what the second explorer serves"
    );
    // The broken one was asked for its height, the page above, and the
    // pages lower down to the node's starting block.
    assert!(
        sources.broken.asked() <= 2 + EXPLORER_LOOKS_LOWER,
        "the broken explorer was asked {} times",
        sources.broken.asked()
    );
    assert!(
        sources.sound.asked() >= 3,
        "the second explorer was not asked"
    );
    assert_eq!(
        follower.header_at(846).as_deref(),
        Some(header_of(replaced, start, 846))
    );
}

// Nothing below the block following began from can join what is held, so
// no page below it is asked for. A node five blocks above its starting
// block, shown pages that join nothing, asks for its height, the page
// above, and the one page lower that still reaches the starting block.
#[test]
fn no_page_below_the_starting_block_is_asked_for() {
    let answers = answers();
    let start = number(&answers, "start_height");
    let moments = answers["moments"].as_array().expect("the moments");
    let setting = BitcoinSetting {
        figures: BitcoinFigures {
            period_blocks: number(&answers, "period_blocks"),
            period_seconds: number(&answers, "period_seconds"),
            easiest_bits: number(&answers, "easiest_bits") as u32,
        },
        start_height: start,
        start_header: text(&answers, "start_header").to_string(),
        anchor_easiest_bits: number(&answers, "anchor_easiest_bits") as u32,
    };
    let follower = BitcoinFollower::new(number(&answers, "height"), &setting).expect("a follower");
    let explorer = Explorer::default();
    // The node holds only its starting block. Every page is the same ten
    // blocks from far above, which join nothing.
    explorer.hold(&moments[1]);
    {
        let mut pages = explorer.pages.lock().unwrap();
        let above = pages.get("/blocks/870").cloned().expect("the page");
        let height = pages
            .get("/blocks/tip/height")
            .cloned()
            .expect("the height");
        pages.clear();
        pages.insert("/blocks/tip/height".to_string(), height);
        for top in 0..=900 {
            pages.insert(format!("/blocks/{top}"), above.clone());
        }
    }
    assert_eq!(follower.advance(&explorer), start);
    let asked = explorer.asked.lock().unwrap().clone();
    assert_eq!(
        asked,
        vec![
            "/blocks/tip/height".to_string(),
            format!("/blocks/{}", start + 10),
            format!("/blocks/{start}"),
        ],
        "what was asked of the explorer"
    );
}
