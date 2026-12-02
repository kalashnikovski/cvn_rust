# Translating the Go program's tests

The Go program (`E:\cvn_node\node`) has 629 tests. This says how one of them
is carried over to the Rust rules, so that every translated test is made the
same way. `go_amount\main.rs` is the worked example: read it before writing.

## What a translated test is

It is the same test: the same set-up, the same steps, and every check the Go
test makes. It is not a new test of the same subject.

- **Keep every check.** If the Go test checks five things, the Rust test
  checks five things. Never drop, weaken or widen a check to make a test
  pass. A check that fails is a finding: report it, with the figures.
- **Keep the figures.** Amounts, heights, dates and limits are copied, not
  worked out again.
- **Keep the comments**, in the same plain words. They say why the test
  exists. No em dashes.
- **Name the Go test.** Each test has a line `/// Go: TestName` above it.
- **Name the test as the Go test is named**, in snake_case. A Go name that is
  a sentence stays that sentence: `TestAnUnclaimedFeeGoesToTheVault` becomes
  `an_unclaimed_fee_goes_to_the_vault`.
- **A failing check says what failed**, as the Go message does, with the
  figures in it.

Where a Go test refuses to go on (`t.Fatal`), use `assert!`, `expect` or
`panic!`. Where it notes a failure and goes on (`t.Error`), `assert!` is fine
too: stopping at the first failure loses nothing that matters here.

## What must not be touched

- Nothing under `src\`. The rules are not changed to suit a test.
- `tests\common\mod.rs`, `tests\answer_key.rs`, `tests\chains.rs`, and any
  folder under `tests\` that is not yours.
- Nothing in `E:\cvn_node`. Read it; never write to it.

If a test needs something the Rust code does not have, or has only in
private, **leave that test out and say so in your report**: which test, and
exactly what it needs. Do not write around it, and do not leave a test that
passes by checking less. A helper only your tests need goes in your own file.

## Where things are

| Go | Rust |
|---|---|
| `Params` (the chosen network) | `chain.network()`, or a `Network` from `common::network("devnet")` |
| `onNetwork(t, "devnet")` | `let network = common::network("devnet");` |
| `startTestChain(t, "devnet")` | `let mut chain = common::start_test_chain("devnet");` |
| `startTestChain(t, name, prepare...)`, or settings changed in `Params` after it | `common::start_test_chain_with(name, \|network\| { ... })` |
| `mineTestBlock`, `extendTestChain`, `buildSharedHistory` | methods of the same names on `TestChain` |
| `cvn("12.5")`, `testAddress("a")`, `balanceOf(a)` | `common::cvn`, `common::test_address`, `chain.balance_of(a)` |
| `GenerateKeyPair()` | `common::generate_key_pair()`, a `TestKey` |
| `signedTestTransfer(...)` | `common::signed_test_transfer(&network, &key, source, units)` |
| `time.Now().Unix()` | `chain.now` (a test chain's own clock; set it if the test needs a moment) |
| `GetLatestBlockInternal()` | `chain.tip()` |
| `GetBlockByHeightFromDB(h)` | `chain.chain.block_at(h)`; Go gives an empty block where there is none, Rust gives `None` |
| `judgeBlock(b)`, `ValidateBlockSignatures(b)` | `chain.judge(&b)`, `chain.validates(&b)` |
| `SaveBlockToStorageInternal(b)` | `chain.store(b)`, true if stored |
| `VaultBalanceUnits()` | `chain.vault_units()` |
| `readVaultUnits(dbTx, h, hash)` | `chain.chain.vault_units_after(h)` |
| `SetAsideTotalUnits()` | `chain.chain.set_aside_units()` |
| `chainWorkThrough(h)`, `TotalChainWork()` | `chain.chain.work_through(h)`, `chain.chain.total_work()` |
| a coin read from the database (`GlobalBoltEngine.View`, `utxoBucket`, `json.Unmarshal`) | `chain.chain.coin(key)` |
| every coin | `chain.chain.coins()` |
| `bucketLookup(bucket)` | `\|key: &str\| chain.chain.coin(key).cloned()` |
| `CalculateNextDifficulty(tip, date)` | `chain.chain.next_difficulty(date)` for the newest block |
| `ListSpendableCoins(address)` | `chain.chain.spendable_coins(address, &HashSet::new())` |
| `BuildSignedTransfer(...)`, `signTransfer(...)` | `wallet::build_signed_transfer`, `wallet::sign_transfer`. They take the network and a date; the Go ones read the clock, and any fixed date will do |
| `checkTransferAgainstCoins(tx, lookup, spent)` | `transfer::check_transfer_against_coins(&network, &tx, &lookup, &spent)` |
| `ValidateBlockTransactions(b, lookup, vault)` | `transfer::validate_block_transactions(&network, &b, &lookup, vault)` |
| `heartbeatRetargetAnchored(...)` | `difficulty::retarget_anchored(network.exponential_steps, ...)` |
| `StateMutex.Lock()`, `rollbackChainToHeightLocked(h)`, `StateMutex.Unlock()` | `chain.roll_back_to(h)`: the blocks taken off, oldest first. There is no lock to take |
| `restoreChainLocked(h, blocks)`, and the test helper `putBranchInPlace` | `chain.restore(h, &blocks)` |
| `measureCandidateBranch(serveBlocks(blocks), h, hash, peerTip, toBeat)` | `chain.measure_candidate_branch(&blocks, h, &hash, peer_tip, to_beat)`: the work found and whether it beats `to_beat`. Work is a `u128` where Go has a `*big.Int` |
| `peerChainIsBetter(height, work, ourHeight, ourWork)` | `chain::peer_chain_is_better(height, work, our_height, our_work)`: the other node's work is an `Option<&BigUint>` (`None` for Go's `nil`), ours a `u128` |
| `siblingWins(a, b)` | `block::sibling_wins(&a, &b)` |
| `lookupWithBlockUndone(dbTx, bucket, tip)`, `mustLookupWithBlockUndone` | `\|key: &str\| chain.chain.coin_before_newest(key)`: the coins as they stood before the newest block |
| `ValidateBlockTransactions(rival, lookupWithBlockUndone(...), vaultBefore)` | `chain.chain.check_transactions_in_place_of_newest(&rival)` |
| `loadSweepRecords(dbTx, h)`, `mustLoadSweepRecords` | `chain.chain.sweep_records(h)`: a list of `SweptCoin` with `key`, `before` and `kept` |
| `blockAlreadyStored(dbTx, b)` | `chain.chain.holds(&b)` |
| `candidateBlockProofValid(b)` | `chain.candidate_block_proof_valid(&b)` |
| `BlockProofValid(b, b.Difficulty)`, `blockProofJudged(b, b.Difficulty, "")` | `chain.proof_valid(&b)`, `chain.proof_judged(&b)` |
| `startRandomXChain(t, schedule)` | `start_random_x_chain(schedule, difficulty)` in `go_difficulty\pow.rs`: a chain that works RandomX out for real. A hash takes a fraction of a second, so mine few blocks, at a low difficulty |
| `BuildSignedRenewal(...)`, `BuildSignedCombine(...)` | `wallet::build_signed_renewal`, `wallet::build_signed_combine`. They take the network and a date, like `build_signed_transfer` |

The types: `Transaction`, `Block`, `Input` (Go `UTXOInput`), `Output`
(`UTXOOutput`) are in `wire.rs`, with each field's Go name beside it.
`Coin` (`UTXORecord`) is in `transfer.rs`. `Amount::from_units(n)` is Go's
`UnitsAmount(n)`. The lists in a transaction or a block are a `GoList`: make
one with `GoList::from(vec![...])`, read it as a slice, change an item
through `as_mut_slice()`. For any other function, find the Go name's
counterpart in `src\`; `E:\cvn_rust\PORTING.md` says which Go file went where.

## Things that differ, and what to do

- **Settings changed after a chain is made.** A Rust chain owns its network.
  Give the settings in `start_test_chain_with`. That is the same thing as
  long as the first block does not depend on them (the reward schedule, the
  sweep and the mining schedule do not; the network's name, its first
  block's date and its anchor do). If a test changes one of those part-way,
  report it.
- **One part of a message read or written by itself.** The Rust code reads
  and writes whole transfers and blocks. Put the part inside the smallest
  whole message, as `go_amount\main.rs` does, and say so in a comment.
- **A lookup of coins.** In Go it returns a record and a flag; in Rust an
  `Option<Coin>`.
- **`t.Run` and loops over a map.** Use a plain loop over an array of cases,
  with the case's name in every failure message.
- **A check that something was refused.** Use `.is_err()`. Where the Go test
  also looks at the wording (`strings.Contains(err.Error(), "...")`), look at
  it too: `error.to_string().contains("...")`.
- **Made-up numbers (`math/rand`).** Rust cannot repeat Go's run of numbers.
  Write a small generator in your own file, say in a comment that the
  numbers differ from the Go test's, and keep the Go test's limits. If a
  limit then fails, report it; do not loosen it.

## Not in the Rust code yet

A test that needs any of these is left out and reported: waiting transfers
(the mempool) and filling a block from them; anything to do with a damaged
database or backups, or with writing a record into the database by hand;
the fast RandomX a miner uses; settings read from the environment or a file; the
network, the pool, the miner, the wallet's recovery words. Private in Rust,
and so not reachable from a test: the launch floor, the relief gap, the
schedule drift, a block's difficulty without relief, and the steps between
them in `difficulty.rs`.

One case is allowed to lose checks. A Go test of taking blocks off may also
check that the transfers of the removed blocks go back to waiting (`isWaiting`,
`MempoolMatrix`). Rust has no waiting transfers yet. If that is the only
thing a test needs that Rust lacks, translate the test, leave those checks
out, put a comment where each one stood saying what it checked, and list them
in your report. Every other check stays.

The Go tests wait for a moment, or for work in the background, after taking
blocks off (`time.Sleep`, `backgroundWork.Wait()`, a loop until a deadline).
A Rust chain does nothing in the background: leave the waiting out.

## Running

From `E:\cvn_rust`, in the Bash tool:

    export CARGO_TARGET_DIR="<a folder outside the repository>"
    cargo test --test go_amount

Use your own target's name in place of `go_amount`. Format only your own
files, with `rustfmt --edition 2024 FILE`. Run nothing in `E:\cvn_node`: a
miner is running from that folder.

A hook on this machine refuses the first shell command of a session and the
first creation of a file, and asks for a few facts. State them in a line or
two and send the same call again.

## See each test fail

A test that has only ever passed may be checking nothing. For each test,
change one figure it checks to a wrong one, run it, see that it fails with a
message that says what is wrong, and put the figure back. Say in your report
that you did, and name any test you could not make fail.
