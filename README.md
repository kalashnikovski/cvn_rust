# Covenant Standard (CVN) in Rust

This is a second writing of [Covenant Standard](https://github.com/kalashnikovski/cvn_node),
a proof-of-work chain, in Rust. The program people run today is the Go one in
that repository. This one is being made to do exactly what that one does,
part by part, and is not finished.

**It is not a node yet.** There is no program here to run, mine with or hold
coins with. What is here is the rules of the chain, the proof-of-work check,
the chain kept in a file, and the first three parts of networking, each with the
tests that hold it to the Go program.

## Why it can be trusted to match

Two programs that disagree about one block split a chain. So nothing here is
taken on trust:

- The Go program was asked thousands of questions and its answers written
  down (`vectors/`). The Rust code must give the same answers, the odd ones
  included.
- The Go program's own tests are translated one for one where the part they
  test exists here.
- Each part is broken on purpose, many ways, to see that the tests notice.

`PARITY.md` says what must match and what may differ. `PORTING.md` says what
has been ported, what has not, how each part was checked, and what the
checks do not show. Read those two before relying on anything here.

## What is here

| Folder | What it holds |
|---|---|
| `crates/cvn-core` | The rules: what a valid block and a valid transfer are, difficulty, rewards, the vault, the sweep, replacing blocks |
| `crates/cvn-randomx` | RandomX in the form a node checks blocks with. It is right and slow |
| `crates/cvn-store` | A node's chain kept in one file, and what a node does when that file is damaged |
| `crates/cvn-net` | How a node reaches the network. So far: asking the home router to open ports, a message on the wire (writing, signing and reading one, and the limits on what a stranger may send), and what a node remembers of the addresses it deals with (whom it refuses, who has a good record, which nodes it knows of). Nothing opens a connection yet |
| `vectors/` | The Go program's answers, 9,231 blocks of the development network, and copies of two public pages that tests hold the program to |
| `tools/` | The script that copied those blocks from a node |

Still to come: the rest of networking, the miner and the HTTP answers, the
pool, and the wallet.

## Running the tests

With Rust 1.100 or later:

    cargo test

Two tests work out thousands of RandomX hashes and one reads the machine's
own network settings; they run only when asked for, with `-- --ignored`.

## One thing here is not in the Go program

A router that does not answer UPnP is also asked by PCP and by NAT-PMP. The
Go program stops at UPnP. `PORTING.md` says why this one addition was made
and how it is kept apart from the port.

## How it was written

Like the Go program, this code was designed by the maintainer and written
with AI. It has been read once by three AI reviewers that wrote none of it
(`PORTING.md` says what they found and what was done). No independent
person or firm has audited it.

## Licence

MIT, as the Go program is: see `LICENSE`. The RandomX crate is ported from
`go-randomx` and carries that project's licence in its own folder.
