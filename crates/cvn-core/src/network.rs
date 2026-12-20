//! One network's settings.
//!
//! Only what the rules read is here. Ports, seeds and file names belong to
//! the node and come with it.

use crate::amount::UNITS_PER_CVN;
use crate::difficulty::HEARTBEAT_MIN_DIFFICULTY;

/// The numbers of the reward schedule, the vault, the sweep and the limits
/// that go with them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Economics {
    /// Target seconds per block.
    pub block_seconds: i64,
    /// Blocks in one epoch (seven years on the launch figures).
    pub epoch_blocks: i64,
    /// Epochs that carry a block reward.
    pub emission_epochs: i64,
    /// The reward in the first epoch, in units.
    pub initial_reward_units: i64,
    /// A coin unmoved for this many blocks is swept.
    pub sweep_interval_blocks: i64,
    /// A sweep sets aside one part in this many.
    pub sweep_divisor: i64,
    /// Each block pays out the vault's balance divided by this.
    pub vault_payout_blocks: i64,
    /// The smallest coin that may be made, in units.
    pub min_output_units: i64,
    /// A node will not replace more of its own history than this.
    pub reorg_limit_blocks: i64,
}

impl Economics {
    /// The launch figures, confirmed on 13 November 2026.
    pub fn launch() -> Self {
        Economics {
            block_seconds: 45,
            epoch_blocks: 4_905_600,
            emission_epochs: 7,
            initial_reward_units: 50 * UNITS_PER_CVN,
            sweep_interval_blocks: 4_905_600,
            sweep_divisor: 5,
            vault_payout_blocks: 9_811_200,
            min_output_units: 10_000,
            reorg_limit_blocks: 100,
        }
    }
}

/// A way of proving the work in a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowAlgorithm {
    /// The block's identifier itself must be at or below the target.
    Sha256,
    /// The RandomX hash of the block's mining blob must be at or below it.
    RandomX,
}

/// One stretch of the chain mined with one algorithm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowEra {
    /// The first height of the stretch.
    pub from_height: i64,
    pub algorithm: PowAlgorithm,
    /// The lowest difficulty a block may have in this stretch. Nought means
    /// the general lowest applies.
    pub min_difficulty: i64,
    /// Where difficulty restarts when the algorithm changes part-way through
    /// a chain. Nought where it does not restart.
    pub start_difficulty: i64,
}

/// The Bitcoin block the CVN Testnet's first block is tied to.
pub const CVN_TESTNET_BITCOIN_HEIGHT: i64 = 982_000;
/// The earliest date that block may carry: 20 December 2026, 00:00 UTC,
/// the day its height was written into this program.
pub const CVN_TESTNET_NOT_BEFORE: i64 = 1_797_724_800;

/// How a network's first block is tied to a moment in time.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Anchor {
    /// The height of the Bitcoin block the first block is tied to.
    pub bitcoin_height: i64,
    /// That block's header: 160 hex digits. Empty until it is known.
    pub bitcoin_header: String,
    /// The earliest date the Bitcoin block may carry, or nought for no limit.
    pub not_before: i64,
    /// A launch network whose Bitcoin height has not been announced.
    pub unscheduled: bool,
    /// A development network's statement in place of a real anchor.
    pub placeholder: String,
    /// The Bitcoin block's hash, worked out from the header.
    pub bitcoin_hash: String,
}

impl Anchor {
    /// Whether this network needs a real anchor.
    pub fn is_required(&self) -> bool {
        self.bitcoin_height > 0 || self.unscheduled
    }
}

/// Why a name is not a network this program can follow.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UnknownNetwork {
    #[error(
        "testnet-1, the first test network, has been retired and this program can no longer follow it (known networks: cvn_testnet, devnet)"
    )]
    Retired,
    #[error("unknown network {} (known: cvn_testnet, devnet)", crate::amount::quoted(.0))]
    NoSuchNetwork(String),
}

/// The settings of one network that the rules read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    /// The network's name. It is part of what a transfer's sender signs.
    pub name: String,
    /// The date of the first block, in seconds since 1970.
    pub genesis_timestamp: i64,
    pub anchor: Anchor,
    /// The most bytes a block may measure. Nought or less means no limit.
    pub max_block_bytes: i64,
    /// The difficulty the first block after the genesis block starts from.
    pub initial_difficulty: i64,
    /// Keeps the relief given to a late block to that block alone.
    pub relief_not_inherited: bool,
    /// Applies each block's difficulty step as e to its power.
    pub exponential_steps: bool,
    pub economics: Economics,
    /// Which mining algorithm applies from which height. Empty means
    /// SHA-256 throughout, which only tests use.
    pub pow_schedule: Vec<PowEra>,
    /// How often the RandomX key changes, in blocks.
    pub key_epoch_blocks: i64,
    /// How far behind the newest block the key block must be.
    pub key_lag_blocks: i64,
    /// The height from which a block is refused if a transfer in it came
    /// with its size written as anything but `0` (numbers 6, 46 and 47 in
    /// `PARITY.md`). The Go program has no such rule, and every node of a
    /// network must have it from the same height, so only a network that
    /// this program alone runs names one: the development network, from
    /// height 1.
    pub plain_sizes_from: Option<i64>,
    /// The height from which a RandomX key is made into programs as
    /// published RandomX makes them, and not as the Go program does
    /// (numbers 25, 26, 44 and 45 in `PARITY.md`). Named on the same
    /// network alone, for the same reason.
    pub published_randomx_from: Option<i64>,
    /// The height from which the digest of a block's transactions in its
    /// header is made from the root of a tree of them, so that one
    /// transaction can be shown to be in a block with a few hashes
    /// (`transactions_root.rs`). It changes every block's identifier from
    /// that height on. The Go program has no such rule, so a network
    /// names a height only where every node of it has the rule: the
    /// development network, from height 1.
    pub transactions_root_from: Option<i64>,
    /// The height from which a transfer may spend the coins of an address
    /// that three keys share, with the signatures of two of them
    /// (`transfer.rs`, "Two of three"). Below it, and on a network that
    /// names none, such a transfer is of a version nobody knows, as it is
    /// to the Go program. Every node of a network must have the rule from
    /// the same height. The CVN Testnet names height 1; the development
    /// network names none.
    pub shared_addresses_from: Option<i64>,
}

impl Network {
    /// The development network, as it is released: no anchor.
    ///
    /// Since it was begun afresh in December 2026 only this program runs
    /// it, and it names height 1 for the three rules the Go program does
    /// not have, so every block it ever has follows them. A Go node, or a
    /// release of this program from before that, takes none of its blocks.
    /// It takes shared addresses from block 4,000, a release from before
    /// v5.0.0-rc18 refuses the first block with such a transfer.
    pub fn devnet() -> Self {
        Network {
            name: "devnet".to_string(),
            genesis_timestamp: 1_794_614_400, // 14 November 2026 00:00 UTC
            anchor: Anchor {
                placeholder: "development network, no anchor, no value".to_string(),
                ..Anchor::default()
            },
            max_block_bytes: 300_000,
            initial_difficulty: 5000,
            relief_not_inherited: true,
            exponential_steps: true,
            economics: Economics::launch(),
            pow_schedule: vec![PowEra {
                from_height: 1,
                algorithm: PowAlgorithm::RandomX,
                min_difficulty: 5000,
                start_difficulty: 0,
            }],
            key_epoch_blocks: 1920,
            key_lag_blocks: 100,
            plain_sizes_from: Some(1),
            published_randomx_from: Some(1),
            transactions_root_from: Some(1),
            // Decided 16 December 2026, with the network at block 3,815:
            // transfers from an address three keys share are taken from
            // block 4,000, so the rule is rehearsed here before the CVN
            // Testnet without beginning the network afresh. Every machine
            // on it must run a release that names this height before then.
            shared_addresses_from: Some(4000),
        }
    }

    /// The development network as the Go program ran it, until it was begun
    /// afresh in December 2026: the same network with none of the four
    /// heights named. The Go program's answer files and the blocks copied
    /// from that chain are held to this, and no node is started on it.
    pub fn devnet_as_go() -> Self {
        Network {
            plain_sizes_from: None,
            published_randomx_from: None,
            transactions_root_from: None,
            shared_addresses_from: None,
            ..Network::devnet()
        }
    }

    /// The CVN Testnet: the public test of the launch rules. Its first
    /// block is tied to Bitcoin block 982,000, which a node waits for.
    pub fn cvn_testnet() -> Self {
        Network {
            name: "cvn_testnet".to_string(),
            genesis_timestamp: 0,
            // Named on 20 December 2026, when Bitcoin stood at block
            // 980,867: block 982,000 was then looked for on 28 December.
            // The earliest date is the day the height was named and not
            // the day the block is looked for: a block that carries an
            // earlier date is refused for good, so a date near the start
            // would leave the network with no start at all if Bitcoin ran
            // ahead of it.
            anchor: Anchor {
                bitcoin_height: CVN_TESTNET_BITCOIN_HEIGHT,
                not_before: CVN_TESTNET_NOT_BEFORE,
                ..Anchor::default()
            },
            initial_difficulty: 2_500_000,
            // A size must be written as a node writes it from this
            // network's first block (14 December 2026). Without it a size
            // of minus nought, which reads as nought, gave one transfer
            // two writings on a network that has shared addresses (the
            // third round of outside review, part R9).
            plain_sizes_from: Some(1),
            // The published RandomX and the root of a block's transactions
            // from this network's first block, as on the development
            // network, where both have run since it was begun afresh (15
            // December 2026; the third round of outside review, part R13).
            // The RandomX the Go program made can draw a key for which
            // no programs can be made, which would stop the chain for
            // good 101 blocks later, and on other keys shuts outside
            // miners out for 1,920 blocks. Nothing holds this network to
            // the Go program's blocks: it has two rules of its own from
            // block 1 already.
            published_randomx_from: Some(1),
            transactions_root_from: Some(1),
            // Decided 14 December 2026: transfers from an address three
            // keys share are taken from this network's first block on.
            shared_addresses_from: Some(1),
            ..Network::devnet()
        }
    }

    /// The CVN Testnet as the Go program has it: with none of the rules
    /// the Rust program names a height for there. For what is held to the
    /// Go program's answers; no node is started on it.
    pub fn cvn_testnet_as_go() -> Self {
        Network {
            plain_sizes_from: None,
            published_randomx_from: None,
            transactions_root_from: None,
            shared_addresses_from: None,
            // The Go program never named this network's start.
            anchor: Anchor {
                unscheduled: true,
                ..Anchor::default()
            },
            ..Network::cvn_testnet()
        }
    }

    /// The network of this name, as a person or a settings file gives it.
    /// With no name given it is the CVN Testnet.
    pub fn named(name: &str) -> Result<Self, UnknownNetwork> {
        match crate::hash::lowercase_as_go(name.trim()).as_str() {
            "" | "cvn_testnet" | "cvn-testnet" | "cvn testnet" | "cvntestnet" => {
                Ok(Network::cvn_testnet())
            }
            "devnet" => Ok(Network::devnet()),
            "testnet-1" | "testnet1" => Err(UnknownNetwork::Retired),
            _ => Err(UnknownNetwork::NoSuchNetwork(name.to_string())),
        }
    }

    /// The network of this name as the Go program has it: what
    /// [`Network::named`] gives, with the development network as it was
    /// before it was begun afresh and the CVN Testnet without the rules
    /// the Go program has not. For what is held to the Go program's
    /// answers; no node is started with it.
    pub fn named_as_go(name: &str) -> Result<Self, UnknownNetwork> {
        Network::named(name).map(|network| {
            if network == Network::devnet() {
                Network::devnet_as_go()
            } else if network == Network::cvn_testnet() {
                Network::cvn_testnet_as_go()
            } else {
                network
            }
        })
    }

    /// Whether a block at this height may hold a transfer signed by two
    /// of the three keys of a shared address.
    pub fn shared_addresses_at(&self, height: i64) -> bool {
        self.shared_addresses_from
            .is_some_and(|from| height >= from)
    }

    /// Whether a block at this height is refused for a size written as
    /// anything but `0`.
    pub fn sizes_must_be_plain_at(&self, height: i64) -> bool {
        self.plain_sizes_from.is_some_and(|from| height >= from)
    }

    /// Whether the proof of a block at this height is worked out with the
    /// key's programs made as published RandomX makes them.
    pub fn randomx_is_published_at(&self, height: i64) -> bool {
        self.published_randomx_from
            .is_some_and(|from| height >= from)
    }

    /// Whether the digest of a block's transactions at this height is made
    /// from their root.
    pub fn transactions_have_a_root_at(&self, height: i64) -> bool {
        self.transactions_root_from
            .is_some_and(|from| height >= from)
    }

    /// The names `Network::named` knows.
    pub fn known_names() -> [&'static str; 2] {
        ["cvn_testnet", "devnet"]
    }

    /// The stretch of the mining schedule a height belongs to, if the
    /// network has a schedule.
    pub fn pow_era_at(&self, height: i64) -> Option<&PowEra> {
        self.pow_schedule
            .iter()
            .rfind(|era| era.from_height <= height)
    }

    /// The mining algorithm in force at a height.
    pub fn pow_algorithm_at(&self, height: i64) -> PowAlgorithm {
        self.pow_era_at(height)
            .map_or(PowAlgorithm::Sha256, |era| era.algorithm)
    }

    /// The lowest difficulty allowed at a height.
    pub fn min_difficulty_at(&self, height: i64) -> i64 {
        match self.pow_era_at(height) {
            Some(era) if era.min_difficulty > 0 => era.min_difficulty,
            _ => HEARTBEAT_MIN_DIFFICULTY,
        }
    }

    /// The stretch that begins exactly at `height` as a change from another
    /// algorithm, if there is one.
    pub fn pow_era_starting_at(&self, height: i64) -> Option<&PowEra> {
        let era = self.pow_era_at(height)?;
        if era.from_height != height
            || height <= 1
            || self.pow_algorithm_at(height - 1) == era.algorithm
        {
            return None;
        }
        Some(era)
    }
}
