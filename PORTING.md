# What has been ported, and what has not

This is the reviewer's companion to `PARITY.md`. That file says what the Rust
program must match. This one says which parts of the Go program have been
written again in Rust so far, where each went, what was changed on purpose,
and how the result was checked.

It describes the Rust code as of 2 December 2026. The answer files were made
from the Go program at commit `beae5f9`. Storage was written against the Go
program at commit `e451ed9`, which differs from `beae5f9` in tests and
guides only.

## What exists

Four crates.

`crates\cvn-core`: the rules that decide what a valid block and a valid
transfer are. It opens no file and no connection.

`crates\cvn-store`: a node's chain kept in one file. It holds what the rules
read and write, checks the file when a node starts, and checks a copy of a
chain file. It decides nothing about any block: the rules do, reading the
file through it.

`crates\cvn-randomx`: RandomX, the proof-of-work hash, in the form a node
checks blocks with. It is the slow form, with 256 MiB of memory for a key
and about a third of a second for a hash. The fast form a miner uses is not
ported.

`crates\cvn-net`: how a node reaches the network. So far it holds four
parts. One asks the home router to let other nodes in, and is the first
place where the Rust program does something the Go program does not. The
second is a message on the wire: writing and reading one, signing it, and
the limits that keep a stranger from filling a node's memory or its ears.
The third is what a node remembers of the addresses it deals with: whom
it refuses and for how long, who has earned a good record, which nodes it
knows of, and which addresses are its own. The fourth is what nodes say
to each other: who is let in, what is made of each message, how a block
and a transfer are passed on, how an announced block is asked for, and
the questions one node puts to another down an open connection (see
"Networking" below). It lets connections in, serves them and makes calls.
It does not yet open the connections a node keeps to the seeds.

There is no node, no miner, no wallet and no pool yet. Nothing takes blocks
from another node, so nothing yet uses the chain file but its tests.

## Where each part of the Go program went

| Go file | Rust file | How much |
|---|---|---|
| `amount.go` | `amount.rs` | All of it |
| `block_format.go` | `block.rs`, `address.rs`, `transfer.rs` | All of it |
| `crypto_auth.go` | `signature.rs`, `address.rs` | All but making a new random key |
| `tx_rules.go` | `transfer.rs`, `wallet.rs`, `chain.rs` | The rules for a transfer and for a block's transactions; listing an address's coins, and building and signing a transfer; the coins as they stood before the newest block, and undoing a block's coins. Not the waiting transfers, not filling a block, not sending a transfer to a node |
| `combine.go`, `renew.go` | `wallet.rs` | Building one transfer that pays a wallet's coins back to itself as one coin. Not choosing which coins, not fetching them from a node or sending the transfer |
| `blockchain_core.go` | `wire.rs`, `block.rs`, `chain.rs` | The block and transfer types, the identifier, and judging a block, for the place after the newest block or for the newest block's own place. Not taking in blocks from the network |
| `heartbeat_difficulty.go` | `difficulty.rs` | All of the rule. The Go program remembers answers it has worked out; the Rust code works them out afresh each time |
| `chain_work.go` | `block.rs`, `chain.rs` | A block's work and the total; which of two blocks for one place wins; whether another node's chain is to be preferred; measuring another node's branch; taking blocks off and putting them back. Not asking other nodes for their blocks, and not the transfers of removed blocks going back to waiting |
| `vault.go`, `sweep.go` | `economics.rs`, `chain.rs` | The figures, what a stored block does to the coins and the vault, and undoing a block's sweep |
| `chain_params.go` | `network.rs`, `economics.rs` | The settings the rules read, and choosing a network by name. Not ports, seeds, message keys or file names, and not the settings a development network reads from the environment |
| `pow.go` | `pow.rs` | The key height, the mining blob and the check around a RandomX hash. Not RandomX itself, and not mining |
| `genesis.go` | `genesis.rs`, `bitcoin.rs` | The first block and the check of an anchor header. Not finding the header |
| `bitcoin_headers.go` | `bitcoin.rs` | Targets, one header, the next target. Not following a run of headers |
| `decode_limits.go` | `wire.rs` | The limits on a block and a transfer. Not the list of peers |
| `database_core.go` | `chain.rs`, and `lib.rs` of `cvn-store` | Storing a block in one write, on top of the newest block or in its place; opening the file, giving a new one its first block, and the checks a node makes when it starts. Not the running balances a node keeps for its address page, and not passing a stored block on to other nodes |
| `tx_rules.go` (the records) | `records.rs` | The records of the coins each block spent, how they are written, and holding one to its block |
| `own_damage.go` | `chain.rs`, `difficulty.rs` | Telling this node's own damage from a block that breaks a rule, in every place the Go program does, and whether the blocks the difficulty rule reads are there. Not telling the owner, and not waiting before trying again: those are the node's |
| `backup.go` | `check.rs` of `cvn-store`, `records.rs` | The check that a chain file is a whole chain (`checkChainFile`), and holding the coins to what was issued. Not making, keeping or putting back backups |
| `genesis.go` (the stored first block) | `lib.rs` of `cvn-store` | The check that a file's first block is this network's in every part |
| `nat_traversal.go` | `router\mod.rs`, `router\upnp.rs` of `cvn-net` | All of it: finding the router by UPnP, asking it to forward the two ports, renewing, noticing an internet provider's own address translation, and the sentences the owner reads. Two more ways of asking, which the Go program does not have, are beside it (`router\pcp.rs`, `router\natpmp.rs`) |
| `gossip_mesh.go` (the parts headed "A message on the wire" and "Room for large messages", and its allowance of messages) | `wire.rs`, `room.rs` of `cvn-net` | Writing a frame, the three ways of reading one, the guess at what sent four bytes that are not a length, the room large messages share and one address's share of it, and the allowance of messages for each address. Serving a connection is in the row for the rest of the file |
| `security_harness.go` | `wire.rs` of `cvn-net` | Signing a message and checking a signature, with the network's key or the one in `CVN_NETWORK_AUTH_TOKEN` |
| `stratum.go` (`minerAddressKey`) | `room.rs` of `cvn-net` | The name the limits keep for an address. The rest of the file is the work server, not ported |
| `chain_params.go` (the networking settings) | `params.rs` of `cvn-net` | Each network's message key, its two ports and its seeds |
| `peer_standing.go` | `standing.rs`, `places.rs` of `cvn-net` | Points for faults, refusals, good records, who is never refused, the files of refusals and of good records, and places for nodes that connect. Not starting the work that writes the files every five seconds, which is the node's. The connection that makes way is closed where connections are let in (`mesh.rs`) |
| `security_harness.go` (`banPeer`, `peerIsBanned`, `pruneNetworkTables`) | `standing.rs`, `room.rs` of `cvn-net` | Refusing an address, asking whether one is refused, and going through the tables. Not the part of going through them that is about the places blocks are downloaded from, and not `blockCarriesBadWork`, which needs the chain |
| `peer_cache.go` | `known.rs` of `cvn-net` | All of it but starting the work that writes the file every thirty seconds. Whether a node may call an address, and which addresses are its own, are handed in |
| `own_address.go` | `own.rs` of `cvn-net` | All of it. The interfaces are read when the node asks, where the Go program reads them the first time it needs them |
| `decode_limits.go` (the list of peers) | `known.rs`, `hosts.rs` of `cvn-net` | Reading a list of nodes another node sent, and one entry of it |
| `gossip_mesh.go` (`limitKey`), `private_node.go` (`hostOfAddress`) | `hosts.rs` of `cvn-net` | The name an address is kept under, and the host out of an address however it is written. With them, the parts of Go's own library the Go program leans on for addresses and for web addresses. Not `isTrustedAddress` and not whom a private node may call |
| `gossip_mesh.go` (the rest) | `mesh.rs`, `line.rs`, `talk.rs` of `cvn-net` | Letting a connection in and serving it: the order of the checks, the count of large messages without room, the seeds' room for a seed, and what is made of each of the messages. The list of nodes heard from. Passing a block or a transfer on, calling a node up to hand one over, and staying on the call to hand over the blocks below. Asking a node whom it knows, and the round of that every fifteen seconds. Not stopping the program when the port cannot be opened, not counting the large messages that were not kept, and not three of the sentences the owner reads: those are the node's |
| `block_relay.go` | `relay.rs`, `mesh.rs`, `talk.rs` of `cvn-net` | The blocks kept ready to hand over, the open connections a block goes down, the blocks that were announced and asked for, asking the next announcer, the parent of a block that came without it, which block is handed over when asked, the places for blocks kept waiting for a parent, and the queue of transfers that arrive. Not placing a block after its parent (`placeAfterItsParentFrom`): the table says whether a block is kept and until when, and the placing is the node's |
| `chain_ask.go` | `asks.rs`, `talk.rs` of `cvn-net` | All of it: reading a question and answering it, who may be asked down a connection and in what turn, putting a question and taking its answer from the connection it went down, and the three questions as the part that catches up asks them |
| `security_harness.go` (`VerifyIncomingWireBlock`) | `mesh.rs` of `cvn-net` | The first look at a block that came from another node. Not `blockCarriesBadWork`, which needs the chain and is asked of the node |
| `blockchain_core.go` (`processWireBlockFrom`, `placeWireBlock`) | none yet | What becomes of a block once it has passed the first look. Networking hands the block to the node and goes on |
| Go's own JSON reader | `json.rs` | Written by hand, see below |
| `internal\randomx` (the engine) | the crate `cvn-randomx` | The checking form: the memory made from a key, the SuperscalarHash programs, items of the dataset worked out one at a time, the three AES routines, the virtual machine run instruction by instruction, and the four rounding modes. Not the 2 GiB dataset, not programs turned into machine code, not the processor's own AES instructions, not large memory pages |

## The message reader was written by hand

The Go program reads messages with Go's standard JSON reader, which has
habits Rust's usual one does not share (`PARITY.md` lists them). A block read
differently by two programs can split a chain, so `json.rs` is a reader of
its own that follows Go's habits one by one. It is the part of this crate
most worth a second pair of eyes.

Three of those habits were found only by asking the Go program:

- A list given twice in one message is read the second time over the items
  the first reading left. What the second reading does not mention stays.
- A list that comes out shorter on a second reading keeps the items it lost
  out of sight. A third reading that grows again finds them as they were.
- Bytes that are not valid text are replaced one by one, not as a run.

The reader checks the whole message before reading any of it and keeps its
own list of what it is inside of, so a message nested ten thousand deep
cannot exhaust the program's stack.

## Changed on purpose

None of these changes what a block or a transfer is judged to be.

- **The network's settings are passed in.** The Go program keeps the chosen
  network in one shared variable. The Rust rules take it as an argument.
- **A network always has its figures.** The Go program allows a network with
  no reward schedule, for a database opened before any network is chosen.
  The Rust rules do not.
- **RandomX is something the rules are handed.** The rules ask for a hash
  through an interface. The engine is a crate of its own, and the rules do
  not depend on it.
- **The engine's two network settings are given when it is made.** The Go
  engine has CVN's salt and dataset size built in, and RandomX's published
  ones behind a build setting. The Rust engine takes them as a value, so one
  build can be checked against RandomX's official test values and work for
  CVN.
- **The engine asks nothing special of the processor.** The Go engine sets
  the processor's rounding switch, uses its AES instructions, and writes
  machine code as it goes. The Rust engine does none of that: it has no
  `unsafe` code, and rounds in the four modes by working out exactly what
  ordinary rounding left out. That is why it is slow, and why it gives the
  same hashes on any machine. The Go engine has such a path too, for
  machines where it cannot set the switch; the Rust code follows it and
  puts two things in it right (see `src\float.rs`).
- **A key the Go engine would stop dead on gives an error.** See number 25
  in `PARITY.md`.
- **Reasons for refusal are values.** Each rule's refusals are an enum, and
  its text is the Go program's text, letter for letter. The answer files
  compare the text. One text is not: a refused amount is quoted back
  differently when it holds a character that cannot be shown (see "What
  may differ" in `PARITY.md`). A reviewer found it.
- **Arithmetic says what it does on overflow.** Go's whole numbers wrap round
  silently. Rust stops in a test build and wraps in a release build. Where a
  number comes from a block, the Rust code wraps explicitly, as Go does.
- **A wallet's signature is the fixed kind.** Signing the same message twice
  gives the same signature (RFC 6979). The Go wallet's differs every time.
  Both are checked the same way.
- **The rules are written once, for memory and for a file.** The Go program
  has one chain, in its database. The Rust rules read a chain through an
  interface (`Records`, in `records.rs`) and do not ask where the records
  are. The chain in memory and the chain in a file both answer it, so there
  is one copy of every rule, and the tests of one are tests of the other. In
  memory no record is ever missing; the checks of the records run there too
  and never fail.
- **A change is worked out whole before any of it is made.** The Go program
  changes its database step by step inside one write and gives the write up
  if a step fails. The Rust rules first work out everything a stored block
  or a rollback changes (a `Change`: the blocks that go, the block that
  comes, every coin written or removed), reading and writing nothing. Only a
  change that was worked out to the end is made, and in a file it is made
  in one write. So a block refused part-way has written nothing at all.
- **The file is a redb database, not a bbolt one.** Both are single files of
  the same kind (one writer, a write is whole or not at all). redb is
  written in Rust. Neither program opens the other's file. What is kept, and
  how each record is written, is the same (`PARITY.md`, "What a node keeps
  in its file").
- **Taking a block off removes its records of the vault and of total work.**
  The Go program leaves them. They name the block they were written for, so
  it never reads one wrongly; the Rust file simply holds nothing above its
  newest block.
- **A rollback says why it was refused.** The Go function returns the blocks
  it took off, and nothing when it was refused, so its caller cannot tell a
  refusal from "nothing to take off". The Rust one returns the damage.
- **A chain's work is a 128-bit number.** The Go program adds work up in
  numbers of any size. The work of a whole chain fits in 128 bits with room
  to spare. The work another node reports is still read at any size.
- **The first block is never taken off.** Asked to take off every block down
  to below the first, the Go program takes nothing off on a network that
  sweeps, which every network does. On a network that did not sweep it would
  remove the first block too. The Rust chain takes nothing off in both cases.

- **What a node remembers of addresses is one value, not shared
  variables.** The Go program keeps its tables in variables every part
  reads, each behind its own lock. The Rust tables are values the node
  owns, used by one caller at a time, so that a test has its own and
  nothing has to be cleared between tests. How a node shares them between
  its connections is settled with the piece that opens connections.
- **Those tables are told the moment too**, and the moment is counted as
  Go counts one (`moment.rs`), because a number from a file at the far end
  of what a number can be must come out as it does in Go.
- **What the Go program prints is handed back as a value** whose text is
  the Go sentence, for the node to print. So a test reads what would have
  been said.
- **A place is given by whatever names a connection.** The Go function is
  handed the connection, closes the one that makes way, and draws the lot
  itself. The Rust one is handed a name and the lot, and says which
  connection is to be closed.
- **Which of several equal entries gives way when a table is full** is
  the first by name. The Go program lets go of whichever its table gives
  first, which changes from run to run.
- **Points are counted in 64 bits, as in Go**, after a reviewer saw they
  were counted in 32. A node gives one or two points at a time, so
  nothing a node does differed.
- **The allowance of messages is told the time.** The Go program's reads
  the machine's clock. The Rust one is handed the moment, so that a test
  can try a tenth of a second or an hour without waiting. A node hands it
  the clock's time, and nothing a node does differs.
- **Whether an address has a good record is asked through a function.**
  The Go program keeps that in one shared table (`peer_standing.go`, the
  next piece). The share of the room is handed a function that answers the
  question, so it could be ported and tested before that table exists.
- **Sending a frame says whether it went.** The Go function returns
  nothing. Both close the connection after a write that failed.
- **The signature is written out by hand.** HMAC with SHA-256 is twenty
  lines over the hash the rules already use, so no library was added for
  it. It is held to the standard's published test values and to the Go
  program's own signatures.

## Not ported from the files above

Each of these is in a Go file that is otherwise ported, and is still to do.

- The transfers of blocks that are taken off going back to waiting. There
  are no waiting transfers in Rust yet.
- Making a backup of the chain while the node runs, keeping the newest
  seven, and putting one back (`backup.go`).
- Working a chain file out again from its own blocks and comparing
  (`backup_replay.go`, the "full check").
- What a node does after it has found its own file damaged: telling its
  owner once, and waiting ten minutes before it tries the same thing again
  (`own_damage.go`). The verdicts that start it are ported.
- The running balances a node keeps for its address page.
- The limit on how many large blocks are read at once.
- Choosing which of a wallet's coins to combine or renew.

## The tests

There are sixteen tests in `crates\cvn-core\tests\` that put the answer files
to the Rust rules, one more that runs only when asked for, and two small
ones inside `json.rs`. Each lists every answer that differs. Together the
sixteen compare 9,330 answers. The engine has five tests of its own, which
compare 55,872 more, and a search that runs only when asked for.

| Test file | What it goes through | Answers |
|---|---|---|
| `answer_key.rs` | Ten answer files: amounts, addresses, signatures, transfers, blocks, difficulty, rewards, proof of work, Bitcoin, the first block | 3,247 |
| `chains.rs` | The small chain, block by block, with its 31 refused blocks | 2,315 |
| `chains.rs` | The chain that starts from a Bitcoin block | 684 |
| `chains.rs` | The development network's 9,231 blocks, at 19 checkpoints, with the proof of work of 163 of them worked out by the Rust engine | 353 |
| `chains.rs` | The same with the proof of work of every block worked out. It takes about six minutes and runs only when asked for | 353 |
| `chains.rs` | The replaced chain: 82 events, with the state after each, and 14 comparisons of chains | 1,983 |
| `chains.rs` | The branch with its own key blocks: 29 events | 707 |
| `chains.rs` | The 41 RandomX hashes the Go program wrote into two answer files, each worked out again by the Rust engine | 41 |

The test of the branch with its own key blocks answers from the list of
hashes the Go program wrote beside the chain, and gives no answer for a hash
that is not in the list. So it shows that the right key is asked for. That
the hashes in the list are right is what the last test in the table shows.

The quick test of the development chain works out the proof of work for the
first thirty blocks, every 97th, the blocks around each change of key and
the last ten, and takes the rest on trust. The full one is run with:

    cargo test -p cvn-core --test chains -- --ignored

The engine's own tests are in `crates\cvn-randomx\tests\answers.rs`:

| What it goes through | Answers |
|---|---|
| Every stage of ten hashes under five keys, with CVN's settings | 18,310 |
| The same with RandomX's published settings | 18,310 |
| Sums, differences, products, quotients and square roots in the four rounding modes | 19,248 |
| The three AES routines | 4 |
| RandomX's five official test values, from the test suite of its reference program | 5 hashes |

### The tests of the chain file

They are in `crates\cvn-store\tests\`, 53 in all.

| Test file | What it does | Compared |
|---|---|---|
| `beside_memory.rs` | The small chain and its 31 refused blocks, stored in a file and in memory at once | 5,412 |
| `beside_memory.rs` | The chain that starts from a Bitcoin block, the same way | 993 |
| `beside_memory.rs` | The replaced chain: 82 events, with the node stopped and started after every seventh | 3,379 |
| `beside_memory.rs` | The branch with its own key blocks: 29 events | 806 |
| `beside_memory.rs` | The development network's 9,231 blocks, stored in a file in 19 seconds | 253,573 |
| `go_storage\` | 38 tests translated from the Go program and 10 added (see below) | |

`beside_memory.rs` does not read the Go program's answers. It gives the same
events, from the same answer files, to the chain in memory and to a chain in
a file, and holds the two to each other after every event: the verdict,
whether the block was stored and why not, the newest block, every coin, the
vault, the total of work, the next difficulty. The chain in memory is held
to the Go program's answers by the tests above, so the chain in a file is
held to them through it. Now and then the node is stopped and started on
its file (28 times in all), which runs every check a node makes when it
starts, and the whole file is compared, table by table and byte for byte,
with what the chain in memory would write: every block, every record beside
it, and nothing besides. The file is also put through the check of a copy,
which must refuse it while the node holds it and pass it once the node has
stopped.

### The Go program's own tests

The Go program has 644 tests and 5 fuzz functions, by a plain count at
commit `4c47f2e`. (It had 633 tests at `beae5f9`, where the port began.
The 629 written here before came from a script that read one of the two
folders of tests.) **176 of the tests are translated**, and one of the
fuzz functions: 94 in five folders under `crates\cvn-core\tests\`, 38 in
`crates\cvn-store\tests\go_storage\`, 17 and the fuzz function in
`crates\cvn-net\tests\go_wire\`, 19 more in
`crates\cvn-net\tests\go_standing\`, and 8 that hold public pages to the
program (see "The tests of the public pages" below). How a test is carried
over is written in
`tests\TRANSLATING.md`: it is the same test, with every check kept and the
Go program's own failure messages.

| Folder | Go files it comes from | Tests |
|---|---|---|
| `go_amount` | `amount_test.go` | 8 |
| `go_format` | block format, transfer form, addresses, message limits, mining blob, anchors, a copy of a stored block | 18 |
| `go_difficulty` | the difficulty rule, launch rules, key heights, block work, measuring and switching branches, and three that mine real RandomX blocks | 29 |
| `go_rewards` | fees, the vault, network settings, rewards to many addresses, a rival block with a fee | 16 |
| `go_sweep` | the sweep and undoing it, what is set aside, small coins, the paying share of a block, rival blocks at a coin's date, and a long run that checks after every block that no coin was made or lost | 23 |

Three of the 94 came with RandomX: a block without the RandomX work is
refused, a block that reuses another's work under a wider nonce is refused,
and the mining algorithm changes at a chosen height. They mine their blocks
with the Rust engine, at a low difficulty, and take about twenty seconds.

Sixteen came with replacing blocks. The longest of them
(`TestCoinsAreNeverCreatedOrLost`) runs a small economy for eighty blocks
with transfers, sweeps and eight rollbacks, and works out for itself, from
the coins, which coins each sweep had to touch. Its made-up numbers come from
a generator in the test file, since Rust cannot repeat Go's run of numbers;
the limits it must reach are the Go test's.

The 38 that came with storage are the Go program's tests of a node whose
own file is damaged:

| File in `go_storage\` | Go file | Tests |
|---|---|---|
| `missing_records.rs` | `missing_records_test.go` | 10 of 10 |
| `damaged_file.rs` | `damaged_file_test.go` | 22 of 30 |
| `own_damage.rs` | `own_damage_test.go`, `round13_fixes_test.go` | 2 |
| `file_check.rs` | `backup_test.go`, `backup_replay_test.go` | 4 |

A test node there is a chain in a file with a second copy of the chain in
memory beside it (`node.rs`). The copy in memory does the mining, so a sound
block can be made after the file has been damaged. Damage is written
straight into the file's tables, as the Go tests write into the database:
the records are the same JSON under the same names. "Nothing changed" is
asked of every table of the file, where the Go helper compares the coins,
the newest block and the stored height.

Ten of the 38 leave a part of the Go test out, each for the same reason:
the part needs something not ported yet.

- Eight leave out the full check of a file, or a backup made and put back:
  the quick check is made in its place, of the node's own file after the
  node has stopped.
- One leaves out the pass that compares chains with another node.
- One (the difficulty case) carries over the verdict and leaves out what
  the node does next: not shutting the sender out, and waiting before it
  tries again.

The 18 that came with a message on the wire:

| File in `go_wire\` | Go file | Tests |
|---|---|---|
| `frame_room.rs` | `frame_room_test.go` | 10 of 11 |
| `room_share.rs` | `room_share_test.go` | 5 of 5, one in part |
| `fuzz_frame.rs` | `fuzz_frame_test.go` | The fuzz function, as one test |
| `decode_limits.rs` | `decode_limits_test.go` | 1: a frame that never arrives holds little |
| `limiters.rs` | `round13_fixes_test.go` | 1: the table of allowances has a limit |

The one left out of `frame_room.rs` is that a connection whose large
messages keep finding no room is closed. It needs the part that serves a
connection. Three are carried over in part, and each says so where it
stands:

- Where the Go test starts the program's own handler of a connection, the
  Rust test starts a few lines of its own that read frames the same way.
- That a seed draws on the seeds' room is left out: choosing a room for a
  connection comes with serving one. The names of the addresses are kept.
- The table of allowances is tried for messages only. The Go test tries
  the same table as the work server uses it too.

The fuzz function cannot be carried over as it is. Go's fuzzer makes up
bytes, steers by what code they reach, and keeps what failed. The Rust
test runs the same checks on the seven inputs the Go test starts from and
on 30,000 more from a small generator with a fixed starting number. It
finds less than a fuzzer left running would.

The 20 that came with what a node remembers of addresses (one of them,
about the limits on the tables, was already counted with the wire):

| File in `go_standing\` | Go file | Tests |
|---|---|---|
| `peer_standing.rs` | `peer_standing_test.go` | 7 of 11, one in part |
| `own_address.rs` | `own_address_test.go` | 2 of 2, one in part |
| `round12_fixes.rs` | `round12_fixes_test.go` | 2, one in part |
| `round13_fixes.rs` | `round13_fixes_test.go` | 7, four in part |
| `audit_round2.rs` | `audit_round2_test.go` | 1 |
| `peer_rules.rs` | `peer_rules_test.go` | 1, in part |

Four of `peer_standing_test.go` are left out: two build a chain and have
the node place a block, and two serve a real connection. Each test carried
over in part says in its own comment which checks are not made and what
they need. The commonest reasons: placing a block on a chain, serving a
connection, the list of nodes heard from, and what a private node may
call. Two things the Rust code cannot show because of how it is shaped:

- **Two changes to the places at once.** The Go test runs four goroutines
  against the count of places and the list of holders. The Rust places
  are changed by one caller at a time, so the two can never be seen
  apart. What is kept is the comparison after every single change.
- **The lot itself.** The Go test draws the lot 200 times to see that it
  falls on more than one holder. The Rust places are handed the lot, so
  the drawing is the caller's.

The other 468 tests are not translated, for these reasons:

- **452 use a part that is not ported**: the network between nodes, the
  pool, waiting transfers, backups and the full check of a file, the miner,
  recovery words. They were sorted by a script that follows what each test
  calls; the count is the script's, less those translated since.
- **6 are not tests of the rules.** They read an installer script or a
  page of the wallet, or stand in for the fast miner.
- **3 only print a table** and are skipped in the Go program too unless
  asked for.
- **5 are the Go engine's own tests** (`internal\randomx`). The Rust
  engine is held to the same official values and to the Go engine's
  answers stage by stage, by tests written for it (see "RandomX, and how
  it was checked"), so these were not carried over one for one.
- **2 hold `MINING_SOFTWARE.md` to the work server**, which is not ported.

Four fuzz functions are not carried over. Two are about parts that are not
ported (filling a block from waiting transfers, and what is typed as a
gift). Two are about rules that are ported: that a block's accounting
loses no unit, and that a fifth is set aside or the whole coin. Those two
are listed under "Follow-ups".

### The tests of the public pages

The Go project holds two of its public pages to the program by tests, so
that a page cannot say one thing while the program does another. The same
tests now hold the same pages to the Rust program. The pages are copies,
kept in `vectors\pages`, taken from the Go repository at commit `d8f13c2`.
They were taken first at `4c47f2e` and again when both pages were mended
the same night; the tests passed against both.

| Rust test file | Go test file | Tests |
|---|---|---|
| `cvn-core\tests\mining_software_page.rs` | `node\mining_software_page_test.go` | 5 of 7 |
| `cvn-randomx\tests\mining_software_page.rs` | `internal\randomx\mining_software_page_test.go` | 2 of 2 |
| `cvn-net\tests\seed_hosts_page.rs` | `node\seed_hosts_page_test.go` | 1 of 1 |

The Go engine is built with CVN's settings or with RandomX's published
ones, so its test of the page's hashes checks one column in each build.
The Rust engine takes its settings as a value, and its test checks both
columns in one run. The worked job on the page says nonce 51 is the first
that meets the target; the test works out all 51 hashes before it, which
takes about fifteen seconds.

One function was added to the rules for this: the target as a job carries
it, eight bytes, lowest first (`job_target_hex` in `pow.rs`). In the Go
program it is in the work server's file. It is arithmetic on the
difficulty and nothing else, so it was put beside the other target.

Checks left out of translated tests, six in all:

- Four in `TestDevnetIsSeparateFromTheCVNTestnet`: that the two networks
  have different message keys, ports and files, and that the development
  network has no public seeds. The Rust rules hold none of those settings.
  The keys, the ports and the seeds now live in `cvn-net`, and are held
  there: each network's key and ports to the Go program's own
  (`tests\wire.rs`), and the seeds by the test of the seed page. The files
  are still to be checked, in the node.
- Two in `TestRemovingABlockThatSpentTheCoinPutsItsFifthBack`: that the
  payment of a block taken off goes back to waiting, and is no longer
  waiting once the block is put back. There are no waiting transfers in Rust
  yet. A comment stands where each check was.

One check is kept in form and is weaker than in Go. In
`TestCoinsAreNeverCreatedOrLost` the Go test reads the balances and the total
set aside "as the node left them", from figures the node keeps as it goes.
The Rust chain keeps no such figures and counts both afresh from the coins,
so there the check cannot find a figure that was left stale. A reviewer
(review R1) found the same weaker check in three more places, which these
notes had not named: in `tests\go_sweep\held_fifth.rs`, in
`TestRemovingABlockThatSpentTheCoinPutsItsFifthBack` and in `check_place`
(used four times by `TestRivalBlocksAtACoinsDate`), and in
`tests\go_sweep\small_coin_review.rs`, in
`TestRivalBlocksAtTheSecondDateOfASmallCoin`. The reason is the same in
all four, and none can be made as strong as in Go while the chain keeps
no running figure.

The translation was done by helpers working from `TRANSLATING.md`: four for
the first 67, two for the sixteen that came with replacing blocks, and
`go_amount` by the lead as the worked example. Every line they wrote was
read, and the tests that touch the rules most were compared with their Go
originals check by check.

One test file (`go_format\decode_limits.rs`) holds the only `unsafe` code in
the repository: a counter in front of the system's memory allocator, so that
a test can say how much memory a step used, as its Go original does. It is
in the tests only and passes every request on unchanged.

### What translating the tests turned up about the Go tests

Nothing failed: every translated check passed against the Rust rules with
the Go figures unchanged. Three Go tests were found to check less than they
appear to. None of this is a fault in the rules. All three have since been
strengthened (see below).

- `TestMiningBlobLayout` ends by checking that a nonce too wide for four
  bytes is refused. It asks at a difficulty of 1, which is below the lowest
  allowed, so the block is refused for that and the nonce is never looked at.
- `TestAChainWithALateBlockValidates` mines its chain at the lowest
  difficulty there is. Relief for a late block cannot lower it further, so
  the test cannot tell a right gap from a wrong one.
- `TestAScheduledNetworkNamesItsEarliestDate` passes whatever it checks as
  things stand: no network names a Bitcoin height yet.

Two smaller things turned up with the sixteen tests of replacing blocks.
Neither is a fault.

- `TestPeerComparison` never tries two chains with the same work or the
  same height. The answer key now does (`replaced_chain.json`).
- `TestRivalBlocksAtACoinsDate` and
  `TestRivalBlocksAtTheSecondDateOfASmallCoin` make forty blocks at random
  and ask to be run again if none of them fall in a usable order. The odds
  of that are one in thousands of millions. In Rust the test keys are fixed,
  so the same forty blocks come up every time.

### The three weak Go tests, strengthened

On 2 December 2026 the three tests named above were changed in the Go
program, and the same changes made in their Rust translations. The Go
changes are commit `522a9c4` on the branch `network-phase-rest`, not pushed.

- `TestMiningBlobLayout` now asks at the lowest difficulty the height
  allows, so the nonce is what decides. It tells "refused for the nonce"
  from "got past the nonce" by whether the check says it could be worked out
  at all: the widest nonce that fits goes on to look for a key block, and a
  nonce one wider is refused before that.
- A new Go test stands beside it, `TestTheSameWorkUnderAWiderNonceIsRefused`.
  It shows why the limit is there. The mining blob holds four bytes of
  nonce, so a nonce 4,294,967,296 higher gives the same blob and the same
  RandomX hash under another identifier. The test mines a real block with
  RandomX, raises its nonce by that much, and checks that the second block
  is refused everywhere. It was translated once the Rust program had its
  own RandomX.
- `TestAChainWithALateBlockValidates` now starts its chain at a difficulty
  of 4,096 with a lowest of 16, so a late block can be made easier. It
  checks that the block twenty minutes late is at half or less, that the
  block after it is not, that a block 400 seconds late is at half or less of
  what it would have needed on time, and that no block it looks at sits at
  the lowest difficulty.
- `TestAScheduledNetworkNamesItsEarliestDate` still finds nothing wrong
  with the two real networks, since neither names a Bitcoin height yet. It
  now also tries its own check on the launch network's settings with a start
  written in six ways, two right and four wrong, and must find the faults.

Each was seen to fail. The Go rules were broken in a copy of the source, in
a scratch folder, never in the project folder:

| Break | The test as it was | The test now |
|---|---|---|
| A nonce too wide is let through | passes | fails, and the new test shows the block being stored |
| A late block's relief is passed on to the next block | passes | fails |
| A block counts as late only after 450 seconds | passes | fails |
| The launch network names a height and no earliest date | fails | fails |
| The test's own check stops asking for an earliest date | passes | fails |

The same breaks made in the Rust rules make the Rust translations fail, with
the same figures in the messages.

The first row is worth a second look. With the limit on the nonce taken out,
the Go program stored a second block that reused the first block's work.
The limit is in place and works. The test now says what it is for.

## How it was checked

Run from `E:\cvn_rust`. Cargo's build folder was set to the folder Defender
leaves alone, as a precaution; whether Defender would stop the test programs
anywhere else was not tried.

    CARGO_TARGET_DIR=<a folder Defender leaves alone>
    cargo test
    cargo test --release
    cargo clippy --all-targets
    cargo fmt --check

On 2 December 2026:

- `cargo test`: 117 tests pass, and two more run only when asked for (the
  full check of the development chain, and a search for keys). The 117
  are the 18 answer-key tests of the rules, which compare 9,330 answers with
  none differing; the 5 tests of the RandomX engine, which compare 55,872
  with none differing; and the 94 translated from Go.
- `cargo test --release`: the same 117 pass.
- `cargo clippy --all-targets`: no findings.
- `cargo fmt --check`: clean.
- The test that runs when asked for: the proof of work of all 9,231 blocks
  of the development chain was worked out by the Rust engine, and every
  block was judged sound. It was run twice, the second time on the code as
  it now stands, and took 343 and 359 seconds on eight threads.

**Every test passed the first time it was run**, which by itself proves
little. So the code was broken on purpose, one rule at a time, to see the
tests fail. Thirteen breaks were tried:

- Twelve were caught at once: field names matched only exactly; a list
  forgetting the items it lost; difficulty cut down where it should be
  rounded; a plus sign refused in a signature; bad bytes replaced as a run;
  what a sweep sets aside sent straight to the vault; what a miner leaves
  unclaimed lost; relief for a late block inherited; the chain's schedule
  ignored; a transfer allowed to state any fee; a coin given no date; a
  block allowed to share its parent's second.
- One was not: taking dates before a Bitcoin anchor's own time as written.
  No answer file tried that rule, and the development network's own early
  blocks do not happen to. `anchored_chain.json` was added to the answer key
  for it, and the break is now caught.

The translated tests were seen to fail too. Each helper changed one figure
in each of its tests, saw the test fail, and put the figure back; that is
their report for 65 tests, and it was not repeated. For the three tests and
the restored checks added afterwards, four more rules were broken on
purpose (the anchor's work limit, where the schedule is counted from, the
height the rules start at, and how a coin is written for a wallet), and
each break was caught by the test written for it.

### Replacing blocks, broken on purpose

The code for replacing blocks was broken thirty ways, one at a time, and the
tests run after each. The script that does it is not kept in this folder; the
breaks are listed here so that they can be made again.

**Against the two new answer files, 27 of the 30 were caught.** Among them:
a block taken off without its sweep being undone, without its spent coins
put back, or with the coins it made left behind; blocks undone oldest first;
a rival that sees the coins as the newest block left them, in each of three
ways; the tie-break not asked, or asked the wrong way round; the same block
stored twice; the vault of the wrong block used for a rival; putting back
going on past a refused block; a rollback below the first block; a branch
checked with the wrong key block, in each of two ways; as much work as ours
counted as enough; counting past where the other node says its chain ends.

The three that were not caught cannot change an outcome:

- Letting the first block be taken from another node. A block at height
  nought fails the proof check anyway, on every network's settings.
- Holding a stored copy that fails the rules against its sender. A stored
  block cannot fail the rules it was stored under. The Go program has this
  step for two copies of a block arriving at once, which cannot happen here.
- Letting a block two above the newest through to the next check. It is
  refused there instead, for not attaching. Only the reason differs.

**Against the 91 translated Go tests alone, 15 of the 30 were caught.** The
Go tests do not try the edges of measuring a branch, a rollback below the
first block, or equal work. That is what the answer files were written for,
and it is why both kinds of test are kept.

Two cases were added to the Go tool because of this exercise. Taking blocks
off oldest first went unnoticed until the script had a coin made in one
removed block and spent in the next, and a coin swept in one and spent in a
later one. Storing a block below the newest went unnoticed until the script
offered one that was sound in its day and had never been stored.

### Storage, and how it was checked

On 2 December 2026:

- The rules were first reshaped to read a chain through its records, with
  no file yet. Every one of the 117 tests from before passed unchanged.
- The chain in a file was then held beside the chain in memory through the
  five chains of the answer files: 264,163 things compared, none differ.
  The node was stopped and started 28 times in between.
- 38 Go tests of a damaged file were translated. All pass, and none had to
  be changed to pass: where a translated test failed at first, the fault
  was in a check added on top of the Go test, not in the Rust code.
- A helper wrote 23 of the translations. Every line of them was read, and
  the longest were compared with the Go originals line by line. Three were
  seen to fail with the damage left out.

Whole workspace afterwards, in the test build and in the release build: 174
tests pass, 2 more run only when asked for; `cargo clippy --all-targets` has
nothing to say; `cargo fmt --check` is clean.

### Storage, broken on purpose

41 faults were put into the storage code, one at a time, each followed by
the storage tests (`break_storage.py`, kept outside the repository). A fault
here is a check taken out or a record not written: a record of spending not
held to its block, a missing sweep record taken for "nothing", a coin that
cannot be read held against the block, the coins not added up at start, the
height not moved in the file, and so on.

- **29 were caught at once.** 26 by tests translated from Go; one only by
  the comparison with the chain in memory (records of spending left behind
  by blocks taken off); and two only by the two tests added to
  `file_check.rs`, named at the end of this part.
- **7 were not caught, and showed gaps that the Go tests have too.** Tests
  were added for them (the first four tests of `beyond_go.rs`), and all 7
  are caught now:
  - The only damaged sweep record the Go tests try has an amount that is
    not a number. That one record fails two checks at once, so either check
    could be taken out unseen. The new tests damage a record three ways
    that each fail one check only.
  - A sweep record that cannot be read at all was never tried.
  - A coin that is due at a sweep, has an amount that is not a number and
    has something set aside is stopped by one check only; the Go tests' coin
    has nothing set aside and is stopped by two.
  - A record of the vault that names another block was never tried, nor a
    block judged or stored when the vault after its parent is missing.
- **4 cannot be caught**, because a second check behind the first always
  refuses the same thing. The Go program has the same doubled checks: a
  height not written as a node writes it also fails to be the name of the
  last block; a newest block that cannot be read stops a store three ways.
  They are left as the Go program has them.
- **1 is not tried**: keeping a write that failed half-way. Nothing is
  written before a change has been worked out whole, so a refused block
  writes nothing at all; what is left is the disk failing in the middle of
  the one write, which these tests cannot make happen. The database library
  is trusted there.

Two more tests were added to `file_check.rs` because no translated test
tried them: a vault figure altered at a block in the middle of a file, and
a block that names the wrong parent with its identifier put right.

### Storage, read by a reviewer

The finished code was read once by a second model, side by side with the Go
code, function by function, with this question: where would the Rust program
accept, refuse, store, take off or blame differently from the Go program, on
a sound file or a damaged one? It was not an outside review.

It found **no difference on a sound file**. It walked the cases where a
block replaces the newest block (the same reward name in both, a coin both
spend, a coin the old block's sweep changed or removed) and found the Rust
way of working a change out apart gives what the Go program's write gives.

On a file damaged by hand it found these, all checked against the code and
all acted on:

- **Three sums that could stop the program in a test build**, where the Go
  program wraps round silently: what a coin gives when spent, on a coin
  with an impossible figure set aside; one added to the height a stored
  block says it has; and a total of work at the top of what 128 bits hold.
  The first two now wrap as Go does. The third is refused as this node's
  own damage, since a 128-bit total cannot do what Go's does there.
- **A rollback that could remove the wrong records** when a block is kept
  under one height and says it is the block of another. The Rust code went
  by the place, the Go code goes by what the block says, and on such a file
  they parted. A block is now taken off only if it says it is the block of
  its place.
- **Putting blocks back stopped at a refused rollback**, where the Go
  program goes on and offers the blocks. It goes on now.
- **Two sentences said a check is made that neither program makes** (that
  every write holds the node's height against the file's; only taking
  blocks off does). Corrected, in `PARITY.md` and in the code's comment.
- **A coin with an empty name** would be written by the Rust file, where
  the Go program's database refuses it. It is refused now.

Each of the first four has a test in `beyond_go.rs`, and each test was seen
to fail with its fix taken out.

Two findings are recorded and not acted on:

- A reason given by the store ("this node's own damage" or not) is narrower
  than the Go program's rule, which treats any refusal after a sound
  verdict as the node's own trouble. Nothing but tests reads it yet. The
  node, when it is ported, must take blame from the verdict alone; the
  code's comment now says so.
- The check of a copy would probably refuse a file left behind by a node
  that was killed, which the node itself would mend and start on. It was
  not tried. It matters when backups are ported.

### RandomX, and how it was checked

The engine was ported from the Go program's own (`internal\randomx`), which
is a copy of the Go library `go-randomx` 4.7.0. It carries that library's
licence notice, in `crates\cvn-randomx\LICENSE`.

It was held to four things, from the surest down:

- **RandomX's official test values.** With the published settings the
  engine gives the five hashes in the test suite of RandomX's reference
  program. They came out right the first time the engine ran.
- **The Go engine, stage by stage.** 36,620 answers across both settings,
  none differing: the memory, the programs, items of the dataset, and the
  registers after every program of every hash.
- **The processor itself, for the arithmetic.** 19,248 sums worked out by
  the Go program with the processor set to each rounding mode. This is
  where the first version was wrong: a sum of exactly nought, rounding
  down, must be minus nought, and it gave plus nought. A program meets
  that case when it takes one number from an equal one: by a rough count,
  about once in fifty thousand hashes. A node with that fault would have
  refused a good block now and then. Every stage-by-stage hash passed with
  the fault in place. Only the table of sums showed it.
- **Real blocks.** The proof of work of all 9,231 blocks of the development
  chain, and the 41 hashes the Go program wrote into the answer files.

It was then broken on purpose 21 ways, one at a time. Twenty were caught:
the memory made in two passes, or mixed with one rotation changed, or
looking back at the wrong block; an AES routine encrypting where it should
decrypt, or leaving out its last rounds; the generator reading too little of
a key; the modelled processor trying its ports in another order, or letting
one multiplication follow another; a signed product taken as unsigned; an
item looking in the memory by the wrong register; the dataset taken to be
its published size; a branch's constant with one bit wrong; the rounding
mode set back before every program; registers not mixed at the end of a
run; a store's condition off by one; each of three faults in the
arithmetic; the published salt in place of CVN's; and a reciprocal's
divisor drawn again as published RandomX draws it, where the Go engine
does not.

That last one was not caught at first: no key in the answer files drew such
a divisor. So four million keys were searched, nine were found that do, and
one was added to the Go tool. With it the break is caught, and number 25 in
`PARITY.md` stands on a test and not only on reading.

One was not caught, and cannot be: the generator reading 64 bytes of a key
where it should read 60. The last four of the 64 are written over at once,
so nothing changes.

## Networking

Networking is the largest part of the Go program still to port: about 6,900
lines in twelve files, against about 2,600 for everything storage needed.
It is being ported in pieces, each checked before the next is begun.

| Piece | Go files | Lines | State |
|---|---|---|---|
| Asking the router to open ports | `nat_traversal.go` | 346 | Ported, with a fallback added |
| A message on the wire: frames, the message key, the room large messages share, the allowance of messages | `gossip_mesh.go` (part), `security_harness.go` | about 500 | Ported |
| What a node remembers of the addresses it deals with: points, refusals, who delivered a block | `peer_standing.go`, `peer_cache.go`, `own_address.go`, and the list of peers in `decode_limits.go` | about 1,100 | Ported |
| How a block and a transfer travel, and questions down an open connection | `block_relay.go`, `chain_ask.go`, `gossip_mesh.go` (rest) | about 2,100 | Ported |
| Private and public nodes, and the outbound relay | `private_node.go`, `relay_uplink.go` | about 870 | Next |
| Catching up with the network, and checking downloaded blocks on several cores | `sync_pass.go`, `proof_ahead.go` | about 1,600 | Not begun |
| What a node answers over HTTP | `http_api.go` | 363 | With the miner and the HTTP API, the part after this one |
| Where Bitcoin's headers come from | `bitcoin_peers.go` | 497 | Not begun |

What the pieces after the first must match is harder than anything so far:
a Rust node has to talk to Go nodes on the same network, message for
message, since the Go program is what runs today. That is written down in
`PARITY.md` when the piece that speaks is ported.

### What waits until the Go program is frozen

The roadmap of the Go program lists four more things as missing from its
networking. Each changes what nodes say to each other or how they treat
each other, so each would have to go into both programs at once or into
neither. Nikola decided on 3 December 2026 that they wait until the Go
program is frozen, and are then built in the Rust program alone:

- a second machine behind one router (a node's address would have to
  carry a port);
- compressed messages, and a key of a node's own in place of the one key
  every node shares;
- a refusal that grows longer for an address that keeps coming back;
- a place for a node nobody has yet had a block from.

Until then networking is ported as the Go program has it, so that a Rust
node and a Go node can talk to each other.

### A message on the wire: what was ported

Everything a node needs to write a message and to take one off a
connection, and nothing that says what a message means. It is in three
files of `cvn-net`: `wire.rs`, `room.rs` and `params.rs`.

- **A frame**: four bytes of length, 32 bytes of signature, the payload.
  Written in one piece, refused over 2 MiB in both directions.
- **The signature**, with the network's key or the one the owner set.
- **Reading**, three ways as in Go: whatever the size, an answer that is
  always short, and a message from a stranger that must find room.
- **The room large messages share**, the share one address may hold of it,
  and the half kept for addresses that have delivered blocks.
- **The allowance of messages** for each address, and the limit on how
  many addresses are remembered.
- **Each network's settings for all this**: its key, its two ports and its
  seeds.

Reading and writing work on anything that can be read or written, one
call at a time, and wait until the bytes are there. Whether a node gives
each connection a thread of its own, as the Go program gives each a
goroutine, or uses a library for many connections at once, is not decided
here. It is decided with the piece that opens connections, and nothing in
these three files has to change either way.

Not ported with it, because each belongs to serving a connection: counting
the large messages of one connection that found no room and closing it
after eight; choosing the seeds' room for a seed; and holding a message
that is not signed, or is over the allowance, against its sender.

### A message on the wire, and how it was checked

- **709 answers of the Go program, none differing.** A Go tool
  (`node\answer_key_wire_test.go`, built only when asked for) wrote down
  what the Go program itself does: 20 frames as bytes, 9 signatures
  judged, what its reader makes of 74 streams under its three ways of
  reading, 24 guesses at what sent four bytes, 64 steps of taking and
  giving room with the counts after each, the names of 25 addresses, and
  both networks' keys, ports and limits. Seven tests put the same
  questions to the Rust code (`tests\wire.rs`).
- **18 of the Go program's own tests, translated** (`tests\go_wire`), with
  the checks kept. They were written by a helper from the Go originals;
  every line was then read against the Go file it came from.
- **Nine tests written for this**, where the Go program has none or reads
  the clock: the allowance refilling to the tenth of a second, the table
  of addresses at its limit, an awaited answer let past the newcomers'
  half, the key an owner set, and a connection closed after a write that
  failed. Their figures were worked out by hand from the Go code.
- **The signature is held three ways**: to the standard's published test
  values, to the Go program's frames, and to the Go program's verdicts on
  signatures that are short, long or wrong in one bit.
- **80 faults were put in on purpose**, one at a time. 75 were caught at
  once. Five showed gaps, and each was closed: two by asking the Go
  program more questions (a large message that finds no room and then
  ends; four bytes that begin like SSH and are not), and three by tests
  written for it (the key an owner set; a connection left open after a
  failed write; the refill a node really uses, which no test had tried
  with the node's own figures). After the reviewer's pass the code was
  mended in two places, three faults were added for those places, and
  the whole set was run again: 83 faults, all 83 caught.

### A message on the wire, read by a reviewer

One reviewer read the three files beside the Go originals, function by
function, without running anything. It was asked for inputs on which the
two programs answer differently, for anything a stranger could make the
Rust code stop on, and for memory a stranger could make a node hold.

- **Found and mended: a key that is not valid text.** An owner may give a
  node another message key in a setting. The Go program takes whatever
  bytes the setting holds. The Rust code passed over a value that is not
  valid text and signed with the network's own key, so the two would not
  have read each other. It now takes the bytes. On Linux those are the
  bytes as they are; on Windows a value that is not valid text comes to
  the same bytes in both programs by Go's own source, which was read for
  this. The Windows case is tried by a test here. The Linux case is in
  the test file and was not run, since this machine is Windows.
- **Found beside it, and mended: counts that pass the largest number.**
  The counts of room are 64-bit numbers. In the Go program they wrap
  round. In the Rust test build the same sum stopped the program, and in
  the release build it wrapped. No message can cause it, since a node
  takes room 32 KiB at a time. The Rust counts now wrap in every build.
  The Go program was asked what it does (seven steps in `wire.json`), and
  the Rust test was seen to fail on them before the mend.
- **Noted and left:** the Go program sets a time by which a write must be
  done, and that time stays on the connection. The Rust code sets how long
  one write may take. For a frame the two are the same. A later write
  that is not a frame would differ, and there is none.
- **Nothing else found.** The reviewer compared reading, writing, the
  guess, the signature, the room, the share, the allowance, the table and
  the name of an address line by line. It said it did not compare the two
  programs' readers of IPv6 addresses on every odd placing of `::`.

### What a node remembers of addresses: what was ported

Six files of `cvn-net`. None of it is a rule of the chain: it decides whom
a node listens to, never which block is valid.

- **`standing.rs`**: points for what no honest node sends, refusals for
  five and for ten minutes, good records for a day, the seeds and the
  owner's own nodes that are never refused, what the owner is told, and
  the two files that carry refusals and good records over a restart.
- **`places.rs`**: the 600 places for nodes that connect, and who is given
  another's place when all are taken.
- **`known.rs`**: the nodes this node has reached, kept in a file; whom it
  asks for blocks and whom it calls first; and reading a list of nodes
  another node sent.
- **`own.rs`**: which addresses are this machine's own.
- **`hosts.rs`**: reading and writing addresses the way the Go program
  does. The Go program leans on Go's own library for this. So the parts of
  that library it uses are followed here, by hand: parting a host from its
  port, writing an IPv6 address the short way, and reading a web address.
- **`moment.rs`**: a moment counted as Go counts one.

The files a node keeps are written byte for byte as the Go program writes
them, so that either program can read what the other wrote.

Not ported with it: the work that writes the files every few seconds,
reading the owner's list of nodes from `miner_config.json`, the list of
nodes heard from, whom a private node may call, and holding a block with
false proof of work against its sender. Each needs a connection, the
chain or the node's settings, and comes with the piece that has them.

### What a node remembers of addresses, and how it was checked

- **4,023 answers of the Go program, none differing.** A Go tool
  (`node\answer_key_standing_test.go`, built only when asked for) wrote
  down what the Go program itself does: the names of 66 hosts, 158
  addresses read four ways each, 28 lists of nodes, eleven runs of faults,
  refusals and good records step by step with the tables and every
  sentence after each step, 23 files of refusals, 11 of good records and
  8 of known nodes as read and as written again, three runs of taking and
  giving places, six cases of a node's own addresses with 49 questions
  each, and the figures. Twelve tests put the same questions to the Rust
  code (`tests\standing.rs`).
- **The Go program reads its own clock**, so it cannot be asked anything
  at an exact moment. Its answers are about moments "so many seconds from
  now", five seconds clear of every limit. What happens exactly at each
  limit is tried by ten tests written for it
  (`tests\standing_at_the_limits.rs`), to the nanosecond, with every
  figure worked out by hand from the Go code named beside it.
- **20 of the Go program's own tests, translated** (`tests\go_standing`)
  by a helper. Every line was then read against the Go file it came from.
  The helper also changed one figure in each test to see it fail.
- **200 faults were put in on purpose**, one at a time. 192 were caught at
  once. Six showed gaps, and each was closed: five by asking the Go
  program more (shared addresses other than the first range, a carriage
  return in the middle of an address, control characters in a web
  address, a bracket late in a host, whether the list is still marked
  after it is written) and one by a test written for it. All six are
  caught now. **Two cannot be seen from outside**: a block or a transfer
  that came from nobody is stopped by one check, and if that check is
  taken away the next function stops it the same way.
- **Seven odd things the Go program does were found and kept** (numbers
  35 to 41 in `PARITY.md`). One of them is a fault in the Go program worth
  mending there: a node the owner named by name, not by number, is not
  kept from being refused.

### What a node remembers of addresses, read by a reviewer

One reviewer read the six files beside the Go originals and beside the
source of Go's own library (version 1.27.4, which the Go program is built
with), function by function, without running anything.

- **No difference found.** It compared the counting of moments, the
  reading and writing of addresses and of web addresses, every function
  of standing, the three files, the places, the known nodes and the own
  addresses.
- **Acted on:** points were counted in 32 bits where Go counts in 64. They
  are 64 now.
- **Noted and left:** reading the file of refusals asks "is this one never
  refused?" for each entry, where Go works the list out once. The answers
  are the same unless the owner's list changes in that instant. And a web
  address with an escape that is not valid text comes out with a mark in
  place of the bytes Go keeps; such a host names no address either way.
- **Left to the node:** saying "so many addresses are still shut out"
  after the file is read is the starting node's to do. The sentence is
  here; the saying is not.
- **Not compared by it:** what the library that lists this machine's
  network interfaces gives against what Go's gives, and the two programs'
  readers of addresses on a large body of made-up text.

### The router: what was ported and what was added

The Go program asks a home router one way, UPnP. The roadmap of the Go
program lists as missing: "No NAT-PMP/PCP fallback for routers without
UPnP." On Nikola's word that fallback was built with this piece.

- **Ported:** UPnP, as `nat_traversal.go` has it. The search, the reading
  of the router's description, the two requests and the sentences the owner
  reads are the Go program's, character for character.
- **Added, and not in the Go program:** when UPnP gives nothing, the router
  is asked by PCP (RFC 6887) and, if it does not speak that, by NAT-PMP
  (RFC 6886). Both were written from the two standards, whose message
  layouts were read again for this and are quoted in the tests.

Where UPnP works nothing is different from the Go program: the other two
ways are not tried at all. This is the first improvement made during the
port, against the rule "nothing is improved while porting". It was kept
apart so that it cannot blur the port: it is in files of its own, runs only
after the ported path has failed, and has no part in what nodes say to each
other.

Choices made in the added part, each of which could have gone another way:

- **A node is called on fixed ports, so another outside port is no use.**
  A router that offers some other outside port, because another machine
  behind it holds the one asked for, is thanked and the mapping given back.
  This is the roadmap's other missing item for routers ("only one machine
  per router can hold the ports"). It cannot be mended here: a node's
  address would have to carry a port, which changes what nodes say to each
  other.
- **A request is sent four times, not nine.** The standards say nine tries,
  each waiting twice as long, over two minutes in all. A node that is
  starting sends four, which takes under four seconds of silence, and asks
  again every thirty minutes anyway.
- **A mapping is asked for an hour and renewed every twenty minutes**, as
  with UPnP, or after half the time the router granted if that is sooner.
- **Only the router is believed.** An answer from any other address is
  passed over, and so is a PCP answer that does not repeat the random
  number the request carried.
- **`CVN_DISABLE_UPNP` switches all three off.** The name is the Go
  program's and is kept.

Three small libraries came with this crate: an HTTP client (`ureq`, with
none of its optional parts), an XML reader (`quick-xml`) and a reader of
the system's default gateway (`netdev`). A fourth for web addresses was
tried and dropped, because it brought 46 others with it; the few lines that
work out where a router's service lives are written by hand and tested.

### The router, and how it was checked

- **34 tests**, 9 inside the source files and 25 against pretend routers:
  a few sockets on this machine that answer as a real router would in one
  way each. It grants, refuses, wants a mapping without an expiry, will not
  say its address, sits behind an internet provider's own translation,
  offers another port, speaks only NAT-PMP, passes PCP over in silence,
  grants for a short time, or says nothing.
- **What the node sends by UPnP is held to the Go program's text**, copied
  from `nat_traversal.go` into the tests: the four searches, the first
  line and the body of both requests, and the five sentences the owner
  reads. The headers of the requests are not the Go program's: see "The
  first round of outside review". The Go program has no
  tests of this file, so there was nothing to translate.
- **What it sends by PCP and NAT-PMP is held to the standards**: the tests
  write out every byte of each request by hand from the standards'
  drawings.
- **24 faults were put in on purpose.** 22 were caught at once. Two showed
  weak tests of mine (a pretend router that could not be reached at its
  second address; a refusal too short to reach the check), which were
  strengthened, and then caught the other two.
- One test reads this machine's own address and its router's from the
  system and sends nothing. It runs only when asked for, and passed here.

Whole workspace afterwards, in the test build and the release build: 208
tests pass, 3 more run only when asked for; lint and format are clean.

After a message on the wire and the tests of the public pages, run once more
after the last fault was taken out again: 252 tests
pass in both builds, 3 more run only when asked for; `cargo clippy
--all-targets` has nothing to say; `cargo fmt --check` is clean.

After what a node remembers of addresses, run once more after the last
fault was taken out again: 301 tests pass in both builds, 3 more run only
when asked for; lint and format are clean.

After how a block and a transfer travel, run once more after the last
fault was taken out again and the reviewer's two findings were mended:
434 tests pass in both builds, 3 more run only when asked for; lint and
format are clean.

### How a block and a transfer travel: what was ported

Six more files of `cvn-net`. None of it is a rule of the chain. All of it
is what a Go node sees of a Rust node, so the words and the order of the
checks are the Go program's.

- **`talk.rs`**: the names of the eleven messages, the hello and its
  marks, the words a node says it understands, and the announcement of a
  block as it is written and read.
- **`line.rs`**: one open connection. Two senders never mix their
  messages.
- **`relay.rs`**: the tables of how a block travels. The 32 blocks kept
  ready to hand over, the open connections a block goes down, the 256
  blocks that were announced and are being asked for, who is asked next
  and when, the parent to ask for, and the places for blocks that wait
  for a parent.
- **`asks.rs`**: questions down an open connection. Reading and answering
  the three questions, who may be asked and in what turn, and taking an
  answer only from the connection the question went down.
- **`chain.rs`**: the few questions networking asks of the rest of the
  node. Nothing in `cvn-net` reads a chain file or judges a block.
- **`mesh.rs`**: the connections themselves. Who is let in, what is made
  of each message, where a block or a transfer is sent on, the call that
  hands one over, and how other nodes are found.

**Every connection has a thread of its own**, as each has a goroutine of
its own in the Go program. Nothing here is asynchronous, and no library
was added for it. A node has at most 600 connections let in, and a thread
that waits on a connection costs little.

**The tables are handed the moment.** The Go program keeps them as shared
variables and reads the clock inside them. Here each is one value a node
owns, and whoever calls says what moment it is. So every limit of time
can be tried at its very edge, which the Go program's own tests cannot
do. The connections wait in real time, as in the Go program.

**The rest of the node is asked through one small list of questions**
(`Node` in `chain.rs`): the newest block and the block at a height,
whether the node is changing its chain, whether a block carries false
work, what becomes of a block or a transfer that arrived, whether the
node is private and whom it may call, its hello, and the list it passes
on. The tests answer them from a list of made-up blocks. The node that
answers them in earnest is not written yet.

Not ported with it: placing a block that arrived, the rules of a private
node, the connections a node opens and keeps to the seeds, and catching
up. Three sentences the Go program tells its owner are left to the node
with them: that a block was announced and is asked for, that a large
message was not kept (with a count the Rust code does not keep), and
that nothing was heard from a node for 90 seconds.

### How a block and a transfer travel, and how it was checked

- **9,448 answers of the Go program about its tables, none differing.** A
  Go tool (`node\answer_key_relay_test.go`, built only when asked for)
  wrote down what the Go program does: the 22 figures and the words, what
  it makes of 30 announcements and 27 messages, its answers to 56
  questions about a chain of six blocks, which block it hands over for
  20 requests, what it holds of announced blocks after each of 877
  events in nine runs, which open connections a block goes down, who may
  be asked down a connection after each event of three runs, and what it
  makes of 70 answers that come back. Seven tests put the same to the
  Rust tables (`tests\relay.rs`).
- **863 answers of the Go program on real connections, none differing.**
  A second tool (`node\answer_key_mesh_test.go`) held 17 conversations
  with a Go node on this machine, made 11 calls with a block or a
  transfer, and said 13 hellos, and wrote down every message that came
  back and what the node held afterwards. One test holds the same
  conversations with the Rust code (`tests\mesh.rs`). It waits in real
  time, as the Go program did, and takes about a minute.
- **The first run of that test found one difference, and it was in the
  Rust code**: a hello from this machine itself was kept as a node heard
  from. The Go program answers it and keeps nothing. Mended.
- **The Go program reads its own clock**, so its answers keep clear of
  every limit of time. What happens exactly at each limit is tried by 39
  tests written for it (`tests\relay_at_the_limits.rs`), to the
  nanosecond, with every figure worked out by hand from the Go code named
  beside it. Twenty-three more do the same for the connections
  (`tests\mesh_by_hand.rs`): two connections from one address and no
  third, fifty messages at once, eight nodes called up, seventeen blocks
  on one call, sixteen of a list greeted, 200 nodes heard from, 90
  seconds.
- **43 of the Go program's own tests, translated** (`tests\go_relay`) by
  a helper, from twelve Go test files: 33 in full and 10 in part. Each
  test that is in part says which checks it leaves out and why; every one
  of those is a check on a part of the node that is not ported. Five
  tests are left out for the same reason and are named in
  `tests\go_relay\main.rs`. Every line was read, and three were held
  against the Go test check for check.
- **Two Go tests of sending are not translated because tests written for
  the wire already try the same thing**: a message over the limit is not
  sent, and a connection whose write fails is closed (`tests\wire.rs`).
- **142 faults were put in on purpose**, one at a time, in `relay.rs`,
  `asks.rs`, `talk.rs` and `mesh.rs`. 124 were caught at once, 28 of them
  only by the conversations with the Go program. In none of the other 18
  did the Rust code differ from the Go code; what was missing was a test.
- **Sixteen showed gaps in the tests, and each was closed** by a test
  worked out by hand from the Go code, fifteen tests in all. In the
  tables: another node asked though the block is held by now, the first
  block told of as the newest, what was noted of a closed connection, a
  lost answer told as a closed connection, a source noted as chosen
  before it is one, an answer about a chain of exactly 4,096 bytes, and a
  513th block taken from one answer. On connections: the first block and
  a block of the wrong shape passing the first look, an address that is
  shut out let in at the door, "task" taken for "ask", the sender of a
  new block not becoming one to ask, a seed not asked before the others,
  a node that is shut out called up, and one asked whom it knows. All
  sixteen are caught now.
- **One of the sixteen was a weak test of mine.** It was to show that a
  node that is shut out is not called up. That node came ninth in the
  draw, after the eight that are called, so the test never reached it.
  It now names the exact eight.
- **One fault sent a test round and round for ever** in place of failing
  it: the next announcer asked a nanosecond late. The test that plays the
  Go program's events back now fails when it is told to wait at the very
  moment its wait is over.
- **On the two networks there are, the first block is turned away twice
  over** by the first look: by its height, and by the check of work,
  which no block at height nought passes. The height alone is tried on a
  made-up network that mines with RandomX from the first block on.
- **Two cannot be seen from outside.** Once a copy of a block has come,
  nobody is left waiting to be asked for it, so the check that a copy has
  come can never decide whether the next is asked. And a sender that did
  not say it answers questions is stopped by a second check behind the
  first. The Go code has both pairs of checks too.

### How a block and a transfer travel, read by a reviewer

One reviewer read the six files beside the Go originals, function by
function, without running anything: every figure, every comparison at a
limit, the order of the checks on a connection, every branch of following
an announced block, all of the questions down a connection, the sending
and the calls, and the locks.

- **No difference in the words, the figures or the comparisons.**
- **Acted on, the one finding that mattered: a message sent a byte at a
  time was waited on far too long.** The Go program sets one moment by
  which a whole message must have come. The Rust code gave each read the
  full time afresh. A far end could keep a call that should last four
  seconds open for hours, a node asked for its list could hold a thread
  for hours with a new one started every fifteen seconds, and a stranger
  could hold its share of the room for large messages by sending slowly.
  Every read is now given what is left until the one moment
  (`ReadUntil` in `wire.rs`), in all four places that read. Three tests
  were written for it, by hand from the Go code: a call with a block, the
  list a hello is answered with, and a connection another node opened,
  which takes the thirty seconds it is about. All three fail on the code
  as it was.
- **Acted on: a call to a name tried only the first address the name
  stands for.** It tries each now, as Go's library does. One test, which
  fails on the code as it was. The seeds are named by number, so this
  touched only a node its owner names by name.
- **Noted in `PARITY.md` as not the same:** the allowance of messages is
  looked up for each message where the Go program looks it up once for a
  connection, and a caller from an IPv6 link-local address loses the
  name of its network interface.
- **Noted and left:**
  - What a connection held is given back by plain code after its loop,
    where the Go program uses a `defer`. If the thread that serves a
    connection came to a sudden end, the place and the count for its
    address would stay taken. Nothing in the six files can bring that
    about from a message; the rest of the node, which is not written, is
    asked from that thread. A Go program in the same case stops
    altogether. It is in the follow-ups.
  - The handle of a closed connection is freed only when the last table
    that names it lets go, at most 256 blocks with 16 announcers each.
    The far end sees the same either way.
  - What the owner is to be told is kept in a list until the node takes
    it, and the list has no limit. The node that takes it is not written
    yet.
  - Looking a name up before a call has no time limit of its own.
- **Four odd things the Go program does, found by reading and kept**
  (numbers 48 to 51 in `PARITY.md`).
- **Not compared by it:** the files reviewed with earlier pieces beyond
  following a call into them, the tests and the answer files, and
  whether a read that ran out of time on Windows leaves a connection fit
  for the write that follows. The last is tried by a translated Go test,
  which sends the whole block to a node that said nothing for a second.

## The first round of outside review

On 3 December 2026 three reviews were started, each by Claude Fable 5.2 in
a session that wrote none of the code, with both repositories and a shell
(what each was asked is not in this repository yet). They reviewed cvn_rust at `ebced2e` against
cvn_node at `9d14634`. These are reviews by an AI. None is an audit by an
independent person or firm.

**R2, RandomX.** No key, input, program or sum on which the two engines
differ: 22,156 hashes under 1,040 keys, 8,388,608 programs, 209,715,200
sums in four rounding modes, 24,000 chosen programs run in the virtual
machine. Published RandomX was built and run for the first time. Three
findings, all about these notes:

| | What it said | What was done |
|---|---|---|
| 1 | The Go generator leaves published RandomX in two more places than the notes list | True by its reading; no key reaches either. Written down as numbers 44 and 45 in `PARITY.md` |
| 2 | The engine's arithmetic differs from the processor for numbers no program can hold, and the notes do not say where the line is | True. The line is now in "What the checks do not show" |
| 3 | `PARITY.md` names one Go commit for the answer files and the RandomX files name another | True. Corrected |

**R3, the chain file and networking.** No difference in 3,082,710 streams
of frames, 1,388,118 steps of the room, 1,000,000 names of addresses,
6,432 signatures, 999,488 of 1,000,000 records, and 1,078 of 1,080 answers
about 120 damaged files. A node killed 200 times in mid-write started
again every time. Eight findings, all low, none touching the chain:

| | What it said | What was done |
|---|---|---|
| 1 | The headers of the two UPnP requests are not the Go program's | True. Left as it is, on Nikola's word (3 December 2026): it need not match the Go program to the letter as long as it works. The notes say what is and is not the same |
| 2 | The two programs do not accept the same router descriptions | True. Left as it is, with the first, on the same word |
| 3 | On Windows one large datagram from anybody ended the asking by PCP and NAT-PMP | True. Mended: a datagram is read whole, whatever its size. A test failed before the mend |
| 4 | A record of total work below nought, or too large for 128 bits, is read by Go and taken for missing by Rust, and the notes said otherwise | True. The code is left as it is, which gives the true total; the notes are corrected and two cases added to a test |
| 5 | A router's refusal with no words was told to the owner as "HTTP 500" | True. Mended: it is told with no words, as the Go program tells it. A test failed before the mend |
| 6 | By PCP and NAT-PMP a grant for no time, and any outside address, were believed | True. Mended: a grant for no time is a refusal, an address that can be nobody's is not taken, and a PCP answer too short to carry the random number is passed over. Three tests failed before the mend. This part is not in the Go program |
| 7 | A frame was allowed five seconds for each write, where Go allows five for the whole frame | Not shown by the reviewer; true by reading. Mended: five seconds in all. A test with its own clock holds it |
| 8 | These notes named a Go test file that is not there | True. Corrected |

It also saw two things both programs do alike, now numbers 42 and 43 in
`PARITY.md`.

**R1, the rules.** No message, amount, signature, address, difficulty or
run of events on a chain on which the two programs differ, but for the
one kind of number in finding 1: 3,200,000 made-up messages and 12,926
made by hand; 232 made-up scripts of events on a chain (83,016 events,
1,997,636 answers, in each build); 328,450 typed amounts; 248,030
signatures; 495,378 steps of the difficulty rule; 82,326 first blocks.
Five findings, one medium and four low:

| | What it said | What was done |
|---|---|---|
| 1 | A size field written as a very long number is read differently, so one program takes a block or transfer the other refuses (68 of the 12,926 messages made by hand) | True, and the one finding of the round that touches the chain. The cause is in Go's own reading of numbers: an exponent is counted only up to 10,000 (number 46 in `PARITY.md`). Mended: the Rust reader counts an exponent as Go does. The Go program was asked 205 such numbers (`long_numbers.json`); 24 differed before the mend, none after. A second such habit was found after this one (see "The mends, read by a reviewer") |
| 2 | A refused amount is quoted back differently when it holds a character that cannot be shown | True. Both refuse the amount; only the sentence differs. Left as it is and written down under "What may differ" in `PARITY.md`, and the claim in these notes corrected |
| 3 | A Bitcoin header with a capital letter from outside the English alphabet is counted differently ("this has 161" for Go's 159) | True. Mended: text is put in small letters one letter at a time, as Go does it, in the three places the rules do so. A test failed before the mend. Twenty letters still differ, for another reason (see "The mends, read by a reviewer") |
| 4 | Two checks in translated tests are weaker than in Go, and these notes did not say so | True. The first cannot be made stronger and is now named in all four places it stands ("Checks left out of translated tests"). The second is mended: the amount is written with the program's own writer, as the Go test does |
| 5 | Four limits had no test at the very figure, so a rule off by one would have passed every test | True; the rules themselves were right. Four tests added (`tests\at_the_limits`): a block dated 120 and 121 seconds ahead of the clock, a block of 500 and of 501 transactions, a reward output of exactly the smallest coin and of one unit less, a transfer whose size is -1. Each failed when its rule was put off by one |

It also read four sums that would stop a test build where Go wraps
round, none of which a block or a transfer can reach. All four now wrap
as Go does (`subsidy_units`, `miner_allowance_units`, `next_sweep_height`,
and the newest height plus one in `plan_store`; the bytes of paying
transfers are added with a sum that wraps where it stopped at the top).

R1 also put 107 small faults into the rules, one at a time, and ran the
tests of the rules after each. It had tried 49 when its findings were
first gone through, and finished the rest later the same day. Of the
107, the tests caught 71. Of the 36 they did not catch:

- **Twelve were real gaps.** With the fault in, every test passed, and
  the Rust program would have read, accepted or written something the Go
  program does not. None was a fault in the rules as they stood. All
  twelve are closed, each by a test that was then seen to fail with the
  reviewer's own fault put in: four in `tests\at_the_limits` (a block
  dated 120 and 121 seconds ahead, 500 and 501 transactions, a reward
  output of the smallest coin, a size below nought); seven in
  `tests\edges.rs`, held to what the Go program answered when asked
  (`vectors\edges.json`: a list given again after an empty one, a byte
  that is not a letter inside a text, the two line-ending characters
  written out again, a character in two halves that do not go together,
  one list item more than a message of its length may hold, one more
  than a block of the largest size can hold, and a signature whose key
  has a number written below nought); and one in `tests\chains.rs` (a
  branch that parts from the chain exactly at a RandomX key block).
- **Twenty-four cannot show on a sound chain**, by the reviewer's own
  account and by reading: a second check behind the broken one refuses
  the same thing, as in the Go program, or the line is reached only on a
  damaged file or on settings no network has. These have no test, and a
  fault in one of those lines would still go unnoticed.

What R1 did not look at, in its own words:
the wallet was read in part and run against nothing; 64 of the 94
translated tests were counted and not read; nothing ran on Linux. It
saw, and did not show, that Go sorts a wallet's coins with a sort that
does not keep equal coins in order and Rust with one that does, so the
two wallets may spend equal coins in another order. No node is touched
by that. It is to be settled when the wallet is ported (follow-up 10).

### The mends, read by a reviewer

Everything changed after the three reviews was read once more, by a
fourth session of the same model that wrote none of it, beside the Go
code and Go's own library. It ran small Go programs and no Rust tests.
Seven findings:

| | What it said | What was done |
|---|---|---|
| 1 | Medium, and touches the chain: a whole number of more than 800 digits beside a half-way mark is still read differently. Go's library drops the size of such a number; the mend for R1's finding did not reach it | True, shown by the Go program itself. Now number 47 in `PARITY.md`. Mended: the Rust reader follows Go's reader step by step (`float_as_go_reads_it` in `json.rs`). The Go program was asked 655 more numbers; 333 of the 860 differed before the mend, none after. Ten faults were then put into the new reader on purpose: eight were caught, and two cannot change an answer (the two figures at which Go answers without working the number out) |
| 2 | Low: text put in small letters still differs from Go for twenty letters, because Go's library follows Unicode 17 and Rust's Unicode 18 | True. Both refuse such a header; only the sentence differs. Left, and written down under "What may differ" in `PARITY.md` |
| 3 | Low: the check of a chain file takes the claimed reward from the allowance with a plain difference, which stops a test build where Go wraps round | True by reading. Only a damaged record of the vault on made-up settings gets there. Mended to wrap as Go does. No test: nothing in the tests makes such a file |
| 4 | Low, in the part that is not in the Go program: by PCP and NAT-PMP some wrong answers were still believed (an address of 0.x.x.x, 240.x.x.x or 169.254.x.x; an answer from another port of the router's address; a PCP answer longer than 1,100 bytes or of an odd length), and a mapping the router granted was not given back when its address was refused | True. Mended, each with a test that failed first. Left as it is: a grant of under 30 seconds is asked again only after 30 seconds; and a router that refuses with fewer bytes than the standard asks is taken for one that does not answer |
| 5 | Low: the test of "five seconds for a whole frame" used a writer of its own and would pass if a real frame paid no heed to the time left | True. A test now fills a real connection whose other end reads nothing; with that fault put in it failed (5.0 seconds where 0.4 were allowed). It also noted that two senders on one connection could mix their frames: nothing sends yet, and it comes with the piece that does |
| 6 | Breaks the new tests would miss: five numbers could go missing from the answer file unseen; the smallest coin was read from the settings and held to no figure; the size test tried no size smaller than a half | True. The count is now exact (860), the figure is held (10,000), and the size test tries the smallest sizes there are and the three that are not numbers |
| 7 | Five statements in these notes and in comments that were not true of the code | True. Corrected |

What was mended after this pass has itself been read by nobody else. On the finished code 316 tests pass in both builds and 3 more run only when asked for; `cargo clippy --all-targets` has nothing to say and `cargo fmt --check` is clean.

## What the checks do not show

- **No real router was asked for anything.** Every router in the tests is a
  pretend one on this machine. Asking a real router to open ports changes
  that router's settings, and was not done without its owner's word.
  Routers differ in small ways the standards allow, and some break the
  standards; only real ones show that.
- **Finding the router's address was seen on this machine only** (Windows).
  It is the library's doing on Linux and macOS and was not run there.

- **Nothing uses what a node remembers of addresses yet.** The tables are
  right by the Go program's answers, and no connection asks them
  anything. Whether a node asks them at the right moments comes with the
  pieces that serve connections.
- **The machine's own interfaces were read on this machine only**
  (Windows). Which addresses the library gives on Linux, and whether it
  lists the same ones Go lists, was not compared.
- **Reading a web address follows Go 1.27.4.** If the Go program is built
  with another version of Go, what it does with an odd web address may
  change, and the Rust code will not follow by itself. Only addresses the
  owner types are read this way.
- **The exact limits rest on reading the Go code**, not on asking the Go
  program, which cannot be asked at an exact moment.

- **No Rust node has spoken to a Go node.** Nothing opens a connection
  yet. What is shown is that the Rust code writes the bytes the Go program
  writes and reads streams the way the Go program reads them, one side at
  a time, through answers the Go program wrote into a file. Two programs
  on one wire comes with the piece that opens connections.
- **Nothing here was tried from several threads at once**, beyond one
  translated test in which eight connections send large messages together.
  The room is behind a lock and the table of allowances is used by one
  caller at a time; how a node shares that table is the node's to settle.
- **Go's fuzzer was not matched.** Its fuzz function for frames is carried
  over as 30,000 fixed made-up inputs. Nobody has run the two readers side
  by side on millions.
- **The key an owner sets is tried by starting the test program a second
  time.** On a machine whose security software stops a test program from
  starting a copy of itself, that one test fails for that reason and no
  other.

- **The engine is slow.** About a third of a second for a hash on this
  machine, with a miner running beside it, against about 40 milliseconds for
  the Go engine with its machine code. That is enough to follow a chain with
  a block every 45 seconds. It is not enough to download a long chain in
  good time: a year of blocks would take days. Making it fast is a piece of
  work of its own.
- **One oddity of the Go engine is shown by no test** (number 26 in
  `PARITY.md`: a program is never stopped at 512 instructions). The Rust
  engine was written to do the same, by reading. Among four million keys no
  program was longer than 494.
- **Published RandomX was run by a reviewer, not by the mining software.**
  The reference program gives other hashes than the Go and Rust engines
  for the key of number 25, as the reading said it would. Nobody has yet
  put that key to the mining software CVN's miners use, which is built
  from the reference program.
- **The engine's arithmetic is right for the numbers a program can hold,
  and not for all numbers.** A reviewer set it beside the processor on
  any numbers at all: sums always agree; products, quotients and roots
  differ for operands below nought and for numbers near the smallest
  there are. Those are taken only of registers that stay above nought and
  never fall below 2^-511, and the arithmetic is exact down to about
  2^-970, so no hash is touched. It was run down to 2^-287; below that it
  rests on reasoning.
- **The arithmetic was tried on 19,248 sums**, and in the 9,231 real blocks
  and the hashes of the answer files. The first version got one case wrong
  that only the table of sums showed (a sum of exactly nought, rounding
  down), so a case nobody thought of may still be there.
- **Replacing blocks was tried on small chains only**: one of 27 blocks,
  one of 12, and the translated tests' chains of up to 80. The development
  network's own chain was not rolled back or switched. A branch longer than
  the 20,000 blocks at which measuring stops was not tried.
- **No power cut was tried.** That a write is whole or not at all rests on
  the database library (redb 5.0.0). Its own tests cover that; none of ours
  kills the program in the middle of a write.
- **A file can pass the check of a copy and still stop a node.** A
  reviewer changed bytes of the file itself, not its records: 15 of 600
  such copies passed the check and then stopped the node with a panic on
  starting (the Go program: 41 of 600). The check is of records.
- **The database library can stop the program on a file altered by hand.**
  Its notes say a plain open of such a file may stop with a panic, where an
  open that first checks every page would refuse it. That check reads the
  whole file at every start, so it is not switched on. The damage our tests
  make is to records, through the library, and never to its pages.
- **Reading is slow.** Every block the rules ask for is read from the file
  and taken apart afresh, a whole block where the difficulty rule wants
  five figures. The Go program does the same and remembers some answers.
  The development chain's 9,231 blocks were stored in 19 seconds with every
  proof taken on trust, so this is not what holds a download up; RandomX
  is.
- **The development chain was not rolled back in a file.** Replacing and
  taking off were tried in a file on the same small chains as in memory.
- **What a node does after finding its own damage is not ported**: telling
  its owner, and waiting ten minutes. The verdicts are, and are tested.
- **Nothing here happens at once.** The Go program takes a lock around a
  rollback and writes a block in one database step. The Rust chain is used
  by one caller at a time and has no lock to get wrong yet. That question
  comes back with the node.
- **The development chain says little about transfers.** It holds 17. Its
  vault is empty and none of its coins has been swept. The small chain is
  what tries those rules.
- **The message reader is held, in this repository, to about 250 messages
  and 860 long numbers.** A reviewer (review R1) ran the two readers side
  by side on 3,200,000 made-up messages and found one habit nobody had
  thought of, now mended. That run is in the reviewer's findings and is
  not a test here: a later change to the reader is held only by the
  cases in the answer files. That run did not find the second habit
  (number 47), which needs a number of more than 800 digits beside a
  half-way mark; a reading of Go's library found it. A third habit of
  that library, if there is one, would be found the same way and not by
  the tests here.
- **How a number and a small letter are read follows one version of Go's
  library, 1.27.4.** The Rust code does by hand what that version does.
  If the Go program is built with a later Go that reads numbers
  otherwise, the two programs differ again and the answer files must be
  written again to show it.
- The breaks are a sample: thirteen for the rules, thirty for replacing
  blocks, forty-one for storage, twenty-four for the router,
  eighty-three for a message on the wire and two hundred for what a node
  remembers of addresses. A rule none of them touched may still be
  one no test would catch.
- A reviewer put 107 more faults into the rules. The tests caught 71.
  The twelve that were real gaps are closed. The other 24 are in lines
  where a second check refuses the same thing, or that only a damaged
  file reaches, and no test guards those lines.
- The reviews so far are three, and one of the mends made after them,
  each by an AI in one sitting (see "The first round of outside
  review"). No person or firm has read this code. The review of the
  mends found a fault the first three had missed, so more may be left.

## Odd things kept

They are listed in `PARITY.md` under "Odd things the Go program does". One
more turned up while reading the Go code and is kept: a reward transaction
whose fee field holds something that is not a number passes the check of its
shape, because an amount that cannot be read counts as nought there. No
answer file tries it yet.

## Follow-ups

In the order they are meant to be done.

1. Networking between nodes, begun on 3 December 2026 with the router (see
   "Networking" for the pieces and their order). A message on the wire,
   what a node remembers of addresses, and how a block and a transfer
   travel are done. The next piece is private and public nodes and the
   connections a node keeps open to the seeds. With the later pieces
   come the things storage left for the node: telling the owner of a
   damaged file and waiting before trying again, the pass that compares
   chains, and the transfers of removed blocks going back to waiting.
   Backups and the full check of a chain file (`backup.go`,
   `backup_replay.go`) are commands of the node and come with it too. Eight
   Go tests of a damaged file, and most of two more Go files, wait for
   them.
2. Make the RandomX engine fast enough to download a long chain. It is right
   and slow as it stands.
3. Number 25 in `PARITY.md` is settled as far as the reference program
   goes: a reviewer ran it, and it differs from the Go program for such a
   key. What is left is Nikola's to decide, and is about the Go program:
   whether to leave it (miners using published mining software would find
   nothing for a day, about once in 530,000 keys), or to bring the Go
   engine into line with published RandomX, which is a change of rule.
4. Run the Go and Rust message readers side by side on made-up messages.
   Done once, by review R1. Not kept as a test here.
5. An outside review of both crates, as the Go rules have had. A first
   round was held on 3 December 2026. Another is due once the mends from
   it and the next pieces of networking are in.
6. Carry over the two Go fuzz functions about rules that are ported: a
   block's accounting loses no unit, and a fifth is set aside or the whole
   coin.
7. When the work server is ported, translate the two Go tests that hold
   `MINING_SOFTWARE.md` to it, and hold what the page says in words
   (`PARITY.md`, "What the public pages promise").

8. A fault of the Go program, found while porting, for Nikola to decide
   where it is mended: a node the owner named by name, and not by number,
   is not kept from being refused (number 37 in `PARITY.md`). The seeds
   are written as numbers and are not touched by it.

9. Two things a reviewer saw in the Go program, which change no hash:
   after a hash made with machine code the Go engine leaves the processor
   thread set to take the tiniest numbers for nought; and a divisor of
   nought, about one key in 17 million, stops the Go program dead.

10. From review R1: when the wallet is ported, settle the order in which
    a wallet lists coins of equal amount, which the two programs may
    sort differently.

11. From the review of how a block and a transfer travel, to be done when
    the node that answers networking's questions is written: give back
    what a connection held even if the thread that serves it comes to a
    sudden end; put a limit on the list of what the owner is to be told;
    and say the three sentences the Go program tells its owner that are
    not said yet (a block announced and asked for, a large message not
    kept, nothing heard from a node for 90 seconds).

### After the change-over, and not before

None of these is a rule of the chain, and none is done while porting. The
first four change what nodes say to each other, and wait on Nikola's
decision of 3 December 2026 (see "What waits until the Go program is
frozen"). The other nine were found while the public pages were written,
and handed to this port in a note so that each is mended once, on purpose.

1. A second machine behind one router. 
2. Compressed messages, and a key of a node's own.
3. A refusal that grows longer for an address that keeps coming back.
4. A place for a node nobody has yet had a block from.
5. **The work server sends Monero's name for the algorithm**, `rx/0`.
   CVN's hashes are not Monero's. Recommended in the note: send a name of
   CVN's own, such as `rx/cvn`, and have the CVN edition of XMRig accept
   both. The page tells authors not to go by the name. send name of CVN's own - rx/cvn
6. **"Two seeds settle a private node" counts machines, not who runs
   them.** Once two outside people each host a seed, those two together
   could settle a new private node onto a chain of their own. Nikola
   decided on 2 December 2026 that only one outside host is taken until
   the rule counts hosts. It wants a review round.
7. **`/supply` and `/network` on the node**, which trackers and exchanges
   ask for. Circulating supply is what was issued less the vault; network
   speed is worked out from the last 120 blocks. The explorer answers both
   today.
8. A node does not tell its owner that a newer release exists, and does
   not tell other nodes which release it runs.
9. A release that carries a rule change does not count down to its height.
10. A node left behind by a rule change is told only in part: not which
    release to install, and nothing when a change only forbids something.
11. A node that does not mine never drops a waiting transfer for its age.
    Whether to drop by age everywhere is a question, not a decision.
12. Nothing signs a transfer unattended, so an exchange has only an
    example script. A small signing program is wanted.
13. A pool's figures under the names trackers read (`/pool/stats.json`).

Decisions of Nikola's that touch the program's words and guides, to be
used when the Rust program comes to say them: exchanges are advised to
wait 100 blocks; `/peers` stays public and lists only seeds; the ticker
stays CVN; the seeds are six rented servers; and the statement "From the
maintainer" is the one in the Go README as changed on 3 December 2026.

Done since this list was first written, all on 2 December 2026: a block for
the newest block's own place and taking blocks off again; the three weak Go
tests strengthened; RandomX in its checking form; and storage.
