# Roadmap of the Rust program

Last reviewed against the code: 13 December 2026.

This page is about the Rust writing of Covenant Standard (CVN) and nothing else: which parts of the Go program have been written again, which have not, and what stands between this program and taking the Go program's place. What the chain itself is to become is in the Go repository's [ROADMAP.md](https://github.com/kalashnikovski/cvn_node/blob/main/ROADMAP.md), and nothing here changes it.

**The Rust program's newest package is release candidate 17**, of 13 December 2026, a test release and its fourth package (https://github.com/kalashnikovski/cvn_rust/releases). **Since 11 December 2026 the development network is run by this program alone.** It was begun afresh that day from Bitcoin block 979721, with three rules the Go program does not have (section 4), so no Go node and no earlier release can join it. By 12 December its six seeds and its pool all ran release candidate 16 and held the same first block; they still run it, and release candidate 17 changes no rule. The CVN Testnet has not started, and nothing has been decided for it here.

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
- [x] **The pool**, and the command that pays what a block could not (`--pool`, `--pool-pay`, `crates/cvn-pool`), since 12 December 2026. A pool's record of shares is a file of this program's own kind; a Go pool's record is not read.
- [x] **Mining at a pool** (`--pool-mine`), since 12 December 2026.
- [x] **The speed test.** `--randomx-bench` measures the engine built into the program.

Nothing of the Go program is refused as "not ported" any more.

What is ported runs on the development network: on the project's six seeds and its pool server, all on Linux, and on the developer's Windows machine, which mines there and has used the wallet in a window. Nobody outside the project has reported running it. The developer's machine mines at the pool since 12 December 2026: by 13 December the pool had found 721 blocks with its work, each paying the miner's address in the block itself, and none was lost. A reward divided among several miners, and the command that pays what a block could not, have not been seen on a network.

## 2. Not ported

- [ ] **RandomX fast enough to download a long chain.**
  - *Have:* several proofs are worked out side by side, on a machine of one processor too since release candidate 16. The engine a miner hashes with turns RandomX's programs into machine code since 11 December 2026, on Intel and AMD processors.
  - *Have, since release candidate 17:* the proofs of blocks being downloaded are worked out with machine code for the programs that make RandomX's dataset items, on Intel and AMD processors: 54 thousandths of a second a proof on the project's Windows machine, against 131 before. Every proof of the development network's first 514 blocks came out the same both ways. A new block's proof is still worked out the plain way, about a third of a second, on purpose, and only the plain way refuses a block for its proof. `CVN_NO_JIT` switches the machine code off.
  - *Measured on 13 December 2026:* the development network's 2,540 blocks, downloaded by release candidate 17 on the project's Windows machine. Held to one processor, as a seed has, it took 207 seconds with the machine code and 509 without. With all 32 threads it took 47 to 60 seconds either way: there the proofs are not what a download waits for.
  - *Missing:* it has run on Linux in GitHub's tests alone, not on a seed; the chain measured is short; and nothing has been compared with the Go program since early December 2026, when a first download was about three times slower than its.

## 3. Before it takes the Go program's place

- [ ] **Everything in section 2.**
- [x] **Packages people can download.** Since release candidate 14: Windows, and Linux on Intel, AMD and ARM, each with its SHA-256 sums and a signed statement of where it was built. The fast miner is inside the Windows package and the Linux package for Intel and AMD; there is none for ARM. The wallet window is in the Windows package alone and has no installer. The block explorer's page is in every package since release candidate 17.
- [x] **Tests run on GitHub on every change**, on Windows and on Linux (`.github/workflows/tests.yml`).
- [x] **Licence texts in the notices.** [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) names every crate and its licence for a build on Windows and on Linux (Intel, AMD and ARM), and [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) holds the texts. Both are in every package.
- [ ] **A reading from outside.**
  - *Have:* three AI reviewers that wrote none of the code have read it once, and what they found is mended (`PORTING.md`). In December 2026 a second outside AI review read it in five parts; its findings are being mended one at a time, and `PORTING.md` lists which are done.
  - *Missing:* a reading of what has been added since, the machine code of 12 December 2026 among it, which puts `unsafe` code beside the checking of a download's proofs; and a review by an independent person or firm. The Go program has not had the second either.
- [ ] **The change-over.** The seeds, the miners and the testers of the development network move from the Go program to this one. After it, the Go program is kept as it stood, as a record.
  - *Have:* the project's own machines have moved. On 11 and 12 December 2026 the six seeds and the pool server were taken from the Go program to release candidate 16, and the Go services on them were switched off. The network was not carried across: it was begun afresh, and the old chain and its coins were left behind. [RESTART_CHECKLIST.md](RESTART_CHECKLIST.md) records each step. In its first 22 hours the network reached block 1,800 with one miner; the six seeds were read every ten minutes for most of that time and were never more than one block apart, and at block 1,800 all six and the pool held the same block. Two scripts that set up a seed and a pool on a server are in [deploy](deploy/README.md) since 12 December 2026; neither has been run on a server.
  - *Have, since:* the first change of the mining key, at block 2,021 on 13 December 2026, with all six seeds on the same block seventeen blocks later. A miner at the pool, the developer's, and 721 pool blocks by 13 December.
  - *Missing:* anyone outside the project on the new network. A second miner at the pool, and so a reward divided. The seeds and the pool on release candidate 17. The CVN Testnet, which has not started.

## 4. Rules that wait behind a height

Three rules are written that the Go program does not have. Each changes which blocks are valid or what a block's identifier is, so every node of a network must have it from the same height. The development network names height 1 for all three since it was begun afresh on 11 December 2026 with this program alone. The CVN Testnet, which has not started, names its first block for the first of them (a size written plainly, decided 14 December 2026) and none for the other two, and tests hold each. Where none is named, this program judges every block as the Go program does. [UPGRADES.md](UPGRADES.md) says what must happen first.

The boxes stay open. The three rules run on a network for the first time: in the new development network's first day, with one miner, all six seeds held the same blocks and the wallet's balance was the reward times the blocks mined. They have had no review round of their own from outside, no other program checks a block under them, and no block has yet tried to break one on a network.

- [ ] **A transfer's size must be written plainly.** The Go program takes a size written as `-0`, `0.0` or `null` for nought. From the height, a block that carries one is refused.
- [ ] **RandomX programs made as published RandomX makes them.** The Go engine differs from published RandomX for a few rare keys. From the height, a block's proof is worked out the published way.
- [ ] **The root of a block's transactions.** From the height, the header's digest of a block's transactions is made from the root of a tree of them, so that one transaction can be shown to be in a block with nine hashes and not five hundred. This is the first piece of a light client. `PARITY.md` gives its exact form.

## 5. After the change-over

None of these is started, but for the root above.

- [ ] **A light client (SPV).** A wallet that checks its own transfers without holding the chain.
  - *Have:* the root of a block's transactions, behind a height, with the proof that a transaction is under it and the check of such a proof.
  - *Missing:* everything else. A way to send a block's header without its transactions; a node that answers with a proof; a wallet that follows headers, checks their proof of work (RandomX needs 256 MB for that) and checks the proofs it is given. A root cannot show that a coin has not been spent since; a light wallet still asks a node for that, as a light wallet does on Bitcoin.
- [ ] **What was found while porting and set aside**, so that each is mended once and on purpose: a second machine behind one router, compressed messages and a key of a node's own, a node telling other nodes which release it runs (telling its owner of a newer release is done), a countdown to a rule change, and the rest of the list (`/supply` and `/network` on the node are done since 13 December 2026, in no release yet) under "After the change-over, and not before" in `PORTING.md`.
- [ ] **A transfer that needs two signatures.** A transfer has one signature today, and nothing on a network needs two people to sign. Not designed yet.
