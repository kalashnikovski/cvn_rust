//! The root of a block's transactions, and the proof that one of them is
//! under it.
//!
//! A block's identifier covers its transactions through one digest in the
//! header. As the Go program makes that digest, it is a hash of every
//! transaction's digest set end to end. Whoever wants to check that one
//! transaction is in a block must then be given the digest of every
//! transaction in it: 500 of them in a full block.
//!
//! From a height a network names (`Network::transactions_root_from`), the
//! digest is made from the root of a tree. Each transaction is a leaf; two
//! neighbours are hashed into the one above them, and so on up to the one
//! hash at the top, the root. To check that a transaction is in a block,
//! one hash for each level of the tree is enough: nine for a full block.
//! That is what a wallet that keeps no chain of its own needs (a light
//! client, "SPV" in Bitcoin's words). This file makes the root and the
//! proof and checks the proof; it does not make the light client.
//!
//! The tree is the one of RFC 6962 (Certificate Transparency), and not
//! Bitcoin's, for two faults Bitcoin's is known to have:
//!
//! - Bitcoin doubles the last hash of a row with an odd number. Two
//!   different lists then have one root (CVE-2012-2459). Here a list is
//!   split at the largest power of two below its length, and nothing is
//!   doubled.
//! - Bitcoin hashes a leaf and a pair the same way, so a pair can be passed
//!   off as a leaf. Here a leaf and a pair begin with different marks.
//!
//! The header's digest also covers how many transactions there are, so a
//! proof is checked against a count the block's identifier stands for.
//!
//! This is a rule the Go program does not have. It changes every block's
//! identifier from the height on, so every node of a network must have it
//! from the same height. No published network names a height (see
//! `PARITY.md`).

use crate::hash::{is_lower_hex, sha256_hex};

/// What a leaf's hash begins with.
const LEAF_MARK: &str = "CVN_TX_LEAF_V1|";
/// What the hash of two neighbours begins with.
const PAIR_MARK: &str = "CVN_TX_PAIR_V1|";
/// What the root of no transactions at all is the hash of. A block always
/// holds its reward, so no block has this root.
const NONE_MARK: &str = "CVN_TX_NONE_V1|";
/// What the header's digest begins with. The Go program's digest begins
/// with `CVN_BLOCK_TXS_V2|`.
const DIGEST_MARK: &str = "CVN_BLOCK_TXS_V3|";

/// The leaf a transaction stands as, given the digest of its contents
/// (`transfer::content_digest`).
///
/// This, [`root_of`] and [`digest_of`] take what this program made itself
/// and do not look at it: a list of one leaf is its own root, whatever the
/// text. What a stranger sends goes through [`root_from_path`] and
/// [`holds`], which take nothing but 64 lower-case hex digits.
pub fn leaf(content_digest: &str) -> String {
    sha256_hex(format!("{LEAF_MARK}{content_digest}").as_bytes())
}

/// The hash above two neighbours.
fn pair(left: &str, right: &str) -> String {
    sha256_hex(format!("{PAIR_MARK}{left}|{right}").as_bytes())
}

/// How many of `count` leaves go to the left: the largest power of two
/// below `count`. `count` is two or more.
fn left_share(count: usize) -> usize {
    1 << (count - 1).ilog2()
}

/// The root of a list of leaves.
pub fn root_of(leaves: &[String]) -> String {
    match leaves {
        [] => sha256_hex(NONE_MARK.as_bytes()),
        [only] => only.clone(),
        _ => {
            let (left, right) = leaves.split_at(left_share(leaves.len()));
            pair(&root_of(left), &root_of(right))
        }
    }
}

/// The digest that goes in a block's header, given how many transactions
/// the block holds and their root.
pub fn digest_of(count: usize, root: &str) -> String {
    sha256_hex(format!("{DIGEST_MARK}{count}|{root}").as_bytes())
}

/// The digest that goes in a block's header, given the digest of each of
/// its transactions' contents, in the block's order.
pub fn digest(content_digests: &[String]) -> String {
    let leaves: Vec<String> = content_digests.iter().map(|one| leaf(one)).collect();
    digest_of(leaves.len(), &root_of(&leaves))
}

/// The hashes that lead from the leaf at `place` to the root: its
/// neighbour first, then the neighbour of the hash above the two, and so on
/// up. Nothing is returned for a place the list does not have.
pub fn path_to(leaves: &[String], place: usize) -> Option<Vec<String>> {
    if place >= leaves.len() {
        return None;
    }
    let mut path = Vec::new();
    climb(leaves, place, &mut path);
    Some(path)
}

fn climb(leaves: &[String], place: usize, path: &mut Vec<String>) {
    if leaves.len() < 2 {
        return;
    }
    let (left, right) = leaves.split_at(left_share(leaves.len()));
    if place < left.len() {
        climb(left, place, path);
        path.push(root_of(right));
    } else {
        climb(right, place - left.len(), path);
        path.push(root_of(left));
    }
}

/// The root a path leads to from a leaf at `place` among `count` leaves
/// (RFC 9162, section 2.1.3.2). Nothing is returned for a place the count
/// does not have, for a path that is longer or shorter than that place
/// has, or for a hash that is not 64 lower-case hex digits.
///
/// A path comes from a stranger. Each hash read halves what is left of the
/// count, so a path longer than its count has levels is refused at the
/// first hash too many: after 64 at the very most, however long it is.
pub fn root_from_path(leaf: &str, place: usize, count: usize, path: &[String]) -> Option<String> {
    if place >= count || !is_lower_hex(leaf, 64) {
        return None;
    }
    let mut at = place;
    let mut last = count - 1;
    let mut hash = leaf.to_string();
    for step in path {
        if last == 0 || !is_lower_hex(step, 64) {
            return None;
        }
        if at & 1 == 1 || at == last {
            hash = pair(step, &hash);
            // A hash that stood alone at the end of its row went up
            // unpaired, once for each level skipped here.
            while at & 1 == 0 && at != 0 {
                at >>= 1;
                last >>= 1;
            }
        } else {
            hash = pair(&hash, step);
        }
        at >>= 1;
        last >>= 1;
    }
    (last == 0).then_some(hash)
}

/// Whether a transaction with this content digest is the one at `place`
/// among the `count` transactions of a block whose header holds
/// `header_digest`. A content digest that is not 64 lower-case hex digits
/// is refused, as every other hash of a proof is.
pub fn holds(
    header_digest: &str,
    content_digest: &str,
    place: usize,
    count: usize,
    path: &[String],
) -> bool {
    is_lower_hex(content_digest, 64)
        && root_from_path(&leaf(content_digest), place, count, path)
            .is_some_and(|root| digest_of(count, &root) == header_digest)
}
