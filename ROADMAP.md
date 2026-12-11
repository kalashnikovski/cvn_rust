# Roadmap of the Rust program

Last reviewed against the code: 10 December 2026.

This page is about the Rust writing of Covenant Standard (CVN) and nothing else: which parts of the Go program have been written again, which have not, and what stands between this program and taking the Go program's place. What the chain itself is to become is in the Go repository's [ROADMAP.md](https://github.com/kalashnikovski/cvn_node/blob/main/ROADMAP.md), and nothing here changes it.

**The Rust program's first package is release candidate 14**, a test release (https://github.com/kalashnikovski/cvn_rust/releases). The program most people run, and the seeds run, is the Go one.

A box is ticked when the part is written and has the tests that hold it to the Go program: the Go program's recorded answers, its own tests translated, and faults put in on purpose to see that the tests notice. A tick does not mean the part has been used by anyone but the developer. [PORTING.md](PORTING.md) says for each part how it was checked and what the checks do not show.

## 1. Ported

- [x] **The rules.** What a valid block and a valid transfer are, difficulty, rewards, the vault, the sweep of long-unmoved coins, and replacing blocks (`crates/cvn-core`). Held to 9,231 blocks of the development network and to the Go program's answers case by case.
- [x] **RandomX, in the form a node checks blocks with** (`crates/cvn-randomx`), and, since 10 December 2026, the whole dataset the built-in miner hashes over, as the Go program's does.
- [x] **The chain file** and what a node does when that file is damaged (`crates/cvn-store`).
- [x] **Networking** (`crates/cvn-net`): the router, messages on the wire and their limits, what a node remembers of addresses, what nodes say to each other, private and public nodes, catching up, and where Bitcoin's headers come from.
- [x] **The node** (`crates/cvn-node`): the chain it keeps, the transfers kept waiting, what it answers over HTTP, backups, and its start.
- [x] **The built-in miner, and the work server** that a miner of another make connects to.
- [x] **The fast miner.** The program starts the CVN edition of XMRig by itself when it is unpacked beside the program, as the Go program does (since 7 December 2026).
- [x] **The text wallet**, inside the node's program (`--wallet`).
- [x] **The wallet in a window**, a program of its own built with Tauri (`wallet-window`).

What is ported has run on the development network, on the developer's machine. Nobody else has reported running it.

## 2. Not ported

The program refuses each of these in one sentence and does nothing else.

- [ ] **The pool**, and the command that pays what a block could not.
- [ ] **Mining at a pool.**
- [x] **The speed test.** `--randomx-bench` measures the engine built into the program.
- [ ] **RandomX fast enough to download a long chain.** Partly done: several proofs are worked out side by side, and a first download checks them about 1.8 times as fast as it did. The Go engine is still several times faster.

## 3. Before it takes the Go program's place

- [ ] **Everything in section 2.**
- [x] **Packages people can download.** Since release candidate 14: Windows, and Linux on Intel, AMD and ARM, each with its SHA-256 sums and a signed statement of where it was built. The wallet window is in the Windows package alone and has no installer.
- [x] **Tests run on GitHub on every change**, on Windows and on Linux (`.github/workflows/tests.yml`).
- [ ] **Licence texts in the notices.** [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) names every crate and its licence for a Windows build. Before a program is published it must carry the texts, and the crates of a Linux build.
- [ ] **A reading from outside.**
  - *Have:* three AI reviewers that wrote none of the code have read it once, and what they found is mended (`PORTING.md`). In December 2026 a second outside AI review read it in five parts; its findings are being mended one at a time, and `PORTING.md` lists which are done.
  - *Missing:* a reading of what has been added since, and a review by an independent person or firm. The Go program has not had the second either.
- [ ] **The change-over.** The seeds, the miners and the testers of the development network move from the Go program to this one. Until then the two run side by side, and each must take every block the other makes. After it, the Go program is kept as it stood, as a record.

## 4. Rules that wait behind a height

Three rules are written that the Go program does not have. Each changes which blocks are valid or what a block's identifier is, so every node of a network must have it from the same height. The development network names height 1 for all three since it was begun afresh in December 2026 with this program alone. The CVN Testnet names none, and a test holds both. Where none is named, this program judges every block as the Go program does. [UPGRADES.md](UPGRADES.md) says what must happen first.

- [ ] **A transfer's size must be written plainly.** The Go program takes a size written as `-0`, `0.0` or `null` for nought. From the height, a block that carries one is refused.
- [ ] **RandomX programs made as published RandomX makes them.** The Go engine differs from published RandomX for a few rare keys. From the height, a block's proof is worked out the published way.
- [ ] **The root of a block's transactions.** From the height, the header's digest of a block's transactions is made from the root of a tree of them, so that one transaction can be shown to be in a block with nine hashes and not five hundred. This is the first piece of a light client. `PARITY.md` gives its exact form.

## 5. After the change-over

None of these is started, but for the root above.

- [ ] **A light client (SPV).** A wallet that checks its own transfers without holding the chain.
  - *Have:* the root of a block's transactions, behind a height, with the proof that a transaction is under it and the check of such a proof.
  - *Missing:* everything else. A way to send a block's header without its transactions; a node that answers with a proof; a wallet that follows headers, checks their proof of work (RandomX needs 256 MB for that) and checks the proofs it is given. A root cannot show that a coin has not been spent since; a light wallet still asks a node for that, as a light wallet does on Bitcoin.
- [ ] **What was found while porting and set aside**, so that each is mended once and on purpose: a second machine behind one router, compressed messages and a key of a node's own, the node telling its owner of a newer release, a countdown to a rule change, and the rest of the list under "After the change-over, and not before" in `PORTING.md`.
