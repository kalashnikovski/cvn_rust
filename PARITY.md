# What the Rust program must match

The Rust program in this folder is a second writing of Covenant Standard (CVN).
The first is the Go program in `E:\cvn_node`. This file says what "the same"
means, where the answers come from, and what has not been checked yet.

The answer files were written by the Go program at commit `beae5f9`. Its
account of the copied development chain (`devnet_chain\state.json`) was
written one commit earlier, at `0958250`. The one commit between the two adds
a test file and changes no rule.

## Where this ends

The Rust program replaces the Go one. Nothing joins the two: no shared
library, no bindings. Until the change-over they run side by side as separate
programs on the development network, and each must accept every block the
other makes. After it, the Go program is kept as it stood, as a record.

During the port nothing is improved. Where the Go program does something
odd, the Rust program does the same odd thing, and the oddity is written down
below. Mending it is a later change, made in one place, on purpose.

## What must be the same to the last character

- The text a block's identifier is the hash of, and the identifier.
- The text a transfer's sender signs, and the transfer's identifier.
- Which messages are read and which are refused before they are read.
- Whether a transfer, a reward or a block is accepted or refused.
- The difficulty the next block needs.
- Every coin, every balance and the vault after every block.
- Which of two blocks for one place is kept, and every coin, every balance
  and the vault after a block is replaced or taken off again.
- How much proven work another node's branch is found to hold.
- A RandomX hash under CVN's two settings.
- The first block of a network, with or without a Bitcoin block behind it.

## What may differ

- What is printed and logged, and how fast anything runs.
- How the database file is laid out. A Rust node downloads the chain itself.
- A wallet's signature. A signature differs every time it is made; only the
  check of one must agree.

Not decided yet: the wording of the reason a transfer or block is refused.
The Go program's wording is in the answer files. Where a wallet or another
node is shown that wording, it will have to match; where only the log shows
it, the kind of refusal is enough. This is settled when the part that shows
it is ported.

## What a node keeps in its file

The file itself may differ: the Go program keeps its chain in a bbolt file,
the Rust program in a redb file, and neither opens the other's. What is kept,
and what the node does when part of it is gone, must be the same.

Kept, each under the block's height written as sixteen digits, and each
written as the Go program writes it (the same JSON, field for field):

- every block;
- every unspent coin, under the name of the transaction that made it and its
  place in that transaction;
- beside each block, the coins it spent as they were, and the coins its sweep
  touched as they were. A block that spent nothing has no record of spending.
  On a network that sweeps, every block above the first has a record of its
  sweep, and an empty one is an empty list;
- the vault after each block and the total of work through each block, each
  written with the block's identifier, so that a figure left over from
  another block at that height is never taken for this one's;
- the height of the newest block.

What must be the same:

- A block is stored whole or not at all, and so is the taking off of blocks:
  one that cannot be undone stops the whole rollback and the chain stays as
  it was.
- A new file is given the network's first block and its coin of nought. A
  file with coins or a height and no blocks is refused.
- A node does not start on a file whose height is missing, is not written as
  a node writes it, is not its last block, or whose newest block cannot be
  read; nor on one whose coins and vault do not add up to what was issued;
  nor on one whose total of work cannot be worked out.
- Before a block is stored, the height the file gives for itself must be
  sound. Before blocks are taken off, it must also be the height the running
  node holds; if they differ nothing is taken off.
- A record of spending must name the coins its block names, all of them, in
  order, and no other. A record of a sweep that says a coin was not kept must
  stand beside a coin whose amount was nought. A coin in a record must have
  an amount that is an amount. Otherwise the record is damage.
- What the node says of a block it could not check because of its own file:
  "this node's own trouble", never "the block breaks a rule". The cases are a
  coin that is there and cannot be read; a record needed to see the coins
  before the newest block; the vault after the parent; a block the
  difficulty rule reads; the RandomX key block. A parent that cannot be read
  leaves the block not judged.
- A total of work is read from its record or added up from every block, and
  is never given with a block left out.

Not kept the same, on purpose:

- When blocks are taken off, the Go program leaves their records of the vault
  and of the total of work in the file (they name the block they were for, so
  nothing reads them wrongly). The Rust program removes them.
- The Go program reads a stored block in two places without asking whether
  the reading failed. A block damaged so that one field holds the wrong kind
  of value is then half read there. The Rust program takes such a block as
  one that cannot be read, everywhere.
- Blocks are taken off only if each one says it is the block of the height
  it is kept under. The Go program goes by the height the block says, and
  on such a file (one made by hand) may refuse or go on depending on what
  else is there.
- A record of total work too large to add the next block's work to (above
  what 128 bits hold) is damage in the Rust program. The Go program adds
  numbers of any size.
- A coin whose name is empty or longer than 32,768 bytes is refused when it
  is to be written. In the Go program that is the database's own doing.
- The Go program rebuilds its coins from its blocks once, on a file that
  holds only the first block (`utxo_reindex_v2`, left from an older version).
  A file with only the first block already has exactly that coin, so the
  Rust program has no such step.

## What a node asks of its router

A public node asks its home router to forward the two ports other nodes
call it on. No other node sees any of this, so nothing here can part two
nodes; what must match is what the router is sent and what the owner reads.

The same as the Go program, character for character:

- the search for a router by UPnP, the two requests made of it, and the
  renewal every twenty minutes, or the retry every thirty;
- that only a device on the home network, serving its own description, is
  believed to be the router;
- that a private node asks nothing, and that `CVN_DISABLE_UPNP` switches the
  asking off;
- the five sentences the owner reads.

Not the same, on purpose, and on Nikola's word:

- When UPnP gives nothing, the Rust program asks the router by PCP and then
  by NAT-PMP. The Go program stops at UPnP. Where UPnP works the two
  programs do the same.
- The sentence the owner reads when nothing is forwarded gives both
  reasons, UPnP's and the fallback's, where the Go program's gives one.

## Odd things the Go program does

Each of these is in the answer files, so the Rust program is held to it.
The first five matter most: Rust's usual way of reading JSON does the
opposite, so the Rust reader of messages has to be written to behave this way.

1. A field's name is matched whatever its capitals: `Version` is read as
   `version`.
2. A field given twice is read twice, in order, into the same place. For a
   number or a text the last value stands. For a list or an object the
   second reading changes only what it mentions: an output given again
   without its recipient keeps the recipient it was first given.
3. A field the program does not know is passed over, whatever it holds, even
   half of a two-part character (a lone surrogate).
4. `null` where a transfer or a block should be is read as an empty one.
5. A transfer's extra data given as a list of numbers is read as bytes.
6. A transfer's size field written `-0`, `0.0` or `1e-400` counts as nought.
7. An amount that is not plain digits does not stop the message being read.
   The amount is marked unusable and the rules then refuse what carries it.
8. An input of a transfer may state no amount and still pass the checks that
   need no coins. It is refused when it meets the coin.
9. `.` typed as an amount is read as nought.
10. The lowest whole number there is, shown as an amount, comes out as
    `--92233720368.-54775808`. No amount in the rules can be that number.
11. The check of a signature by itself takes capital letters, a plus sign and
    extra noughts in front. The transfer format refuses all of those first.
12. Whether a hash meets a difficulty is decided by comparing text. Capital
    letters therefore compare as lower than small ones. No hash the program
    makes has capitals.
13. The node's own RandomX check gives no answer for an empty key or an empty
    input, whatever RandomX itself makes of them.
14. A list given a second time and coming out shorter keeps the items it
    lost out of sight. Given a third time and growing again, it finds them
    as they were, and reads the new values over them.
15. `null` leaves a number, a text or an object as it was, and empties a list.
16. The Kelvin sign is read as the letter `k` in a field's name, and the long
    s as the letter `s`.
17. Bytes that are not valid text become the replacement character, one for
    each byte, and so does half of a two-part character written as an escape.
18. Extra data in base64 must have its padding; line ends in it are passed
    over; bits left over in its last digit are let be.
19. A message may hold things inside things 10,000 deep and no deeper.

20. The store checks less than the verdict does. It does not look at a
    block's date and does not work out the difficulty the block should have.
    A block for the newest block's place that claims twice the difficulty the
    rule gives, and has done that work, is refused by the verdict and would
    be taken by the store, for having more work. A node asks for the verdict
    first, so this never happens in a running node.
21. The newest block offered a second time is judged sound: it is judged for
    its own place, against the coins as they stood before it. It is not
    stored a second time.
22. When another node's branch is measured, white space around the identifier
    a block gives for its parent is passed over. The same block is refused
    when it is judged, because that is not the form of an identifier.
23. Asked to take off every block down to below the first one, the node takes
    nothing off. The first block has no record of a sweep to undo, and a
    rollback is all or nothing.
24. A block of a measured branch whose RandomX key block is at or below the
    block said to be shared is checked with the block the node itself holds
    at that height. Nothing checks there that the node holds the shared
    block; the caller is trusted to have found it.

25. The Go program's RandomX is not quite published RandomX, in one place
    that has never been seen to matter. When it makes the small programs a
    key is turned into (SuperscalarHash), a multiplication by a reciprocal
    draws its divisor again only if the divisor is 1. Published RandomX, as
    its reference program is written, draws again for nought and for every
    power of two. For a key that happens to draw such a divisor the two make
    different programs, and so different hashes for every block under that
    key. About one key in 530,000 would; a network has one key a day. A
    divisor of nought, about one key in 17 million, stops the Go program
    dead (it divides by nought). The Rust engine does as the Go program
    does, and gives an error where the Go program stops. This was found by
    reading both: the Go engine, and the source of RandomX's reference
    program (`src/superscalar.cpp`, which draws again
    `while (isZeroOrPowerOf2(imm32_))`). Published RandomX was not run on
    such a key. One such key was then found by searching four million
    (nine of them draw such a divisor), and is in the answer files: with it
    the Go engine does make a program that multiplies by the reciprocal of
    2, which the reference program, as written, never would.
26. In the same place, published RandomX ends a program when it reaches 512
    instructions. The Go program's count of them is never raised, so that
    limit never applies there. Among the programs of four million keys
    the longest has 494 instructions, so no key that would show this has
    been found.

27. A parent that cannot be read leaves a block "not judged". Every other
    record the check needs and cannot read makes the block this node's own
    damage. Nothing is held against anyone either way; what differs is that
    the node does not say its file is damaged.
28. The verdict tells a coin that cannot be read from a coin that is not
    there. The store, asked next, does not: it refuses a block that spends
    an unreadable coin with "coin does not exist". A node asks for the
    verdict first, so the store's answer is not the one acted on.
29. A coin kept with an amount no coin can have is noted as damage only if
    the block then fails. A block that passes with such a coin in sight is
    judged sound.
30. Whether a second block for the newest place is refused "for the lower
    identifier" or "for this node's own damage", when the newest block's
    records are gone, depends on which identifier is lower: the tie-break
    is asked before any record is read.

Numbers 27 to 30 were found while porting storage, by reading the Go code,
and are kept. Each is held by a translated Go test or one added beside
them, not by an answer file.

Numbers 14 to 19 were found while writing the Rust reader, by asking the Go
program. They are in `transfers.json` and `blocks.json`. Numbers 20 to 24
were found while porting the replacing of blocks, and are in
`replaced_chain.json` and `branch_keys.json`. Numbers 25 and 26 were found
while porting RandomX. Number 25 is in the two RandomX answer files, under
the key found for it. No key is known that shows number 26.

## The answer files

Everything is in `vectors\`. Each file is JSON with four parts: `about` says
in a sentence or two what is in it, `network` and `made_from_commit` say
where it came from, and `answers` holds the cases.

| File | What it holds | Cases |
|---|---|---|
| `amounts.json` | Reading, showing and adding amounts | 91 |
| `addresses.json` | An address from a key, checksums, what counts as an address | 46 |
| `signatures.json` | Signatures checked, and fixed signatures by three test keys | 37 |
| `transfers.json` | Transfers as messages: text signed, identifier, size, verdict | 173 |
| `blocks.json` | Blocks as messages: header text, identifier, shape; reward shapes | 78 |
| `difficulty.json` | Targets, the rule's arithmetic, e to a power in whole numbers | 999 |
| `economics.json` | Reward by height, sweep amounts, a block's accounting, the limits | 58 |
| `proof_of_work.json` | Key heights, the mining blob, RandomX hashes, proofs judged | 56 |
| `bitcoin.json` | Bitcoin targets and headers | 64 |
| `genesis.json` | A network's first block, with and without an anchor | 7 |
| `small_chain.json` | 100 blocks judged and stored, with the state after each, and 31 blocks that must be refused | 131 |
| `anchored_chain.json` | 30 blocks on a network that starts from a Bitcoin block, eleven of them dated before that block's own time | 30 |
| `replaced_chain.json` | Blocks replaced, taken off and put back, and another node's branch measured, with the state after each event; and whether another node's chain is to be preferred | 82 events, 14 comparisons |
| `branch_keys.json` | A chain mined with RandomX on which another branch parts below a key block, with the RandomX hashes the node asks for | 29 events, 29 hashes |
| `randomx_cvn.json` | The RandomX engine stage by stage, with CVN's settings: the memory and programs made from four keys, items of the dataset, nine hashes with the registers after each of their eight programs, the AES routines, and arithmetic in the four rounding modes | 5 keys, 10 hashes, 19,248 sums |
| `randomx_reference.json` | The same with RandomX's published settings; five of its ten hashes are RandomX's official test values | the same |
| `devnet_chain\` | The development network's own blocks, as its node sends them | see below |

A message whose bytes are not valid text cannot be written in a JSON file as
it is. Such a case gives its message as hex, in `wire_hex`, and leaves `wire`
empty.

The three keys in these files are made from phrases written in the Go test
file. Anyone can make them again. They must never hold coins.

### The small chain

One hundred blocks on a small economy, so that what takes years on the real
figures happens within the file: the reward halves twice and ends, coins are
swept and their fifths go to the vault, the vault pays out, late blocks are
given relief and the block after does not inherit it. After every block the
file gives the vault, every balance, the coins the block made, changed or
took away, a digest of all coins, and the difficulty the next block would
need at ten different dates.

The digest of the coins is the SHA-256 of one line for each coin, in the
order of their keys as bytes: `key|amount|recipient|age|held` and a line end.

It is mined with plain SHA-256 in place of RandomX, so that it takes seconds.

### The replaced chain

A script of 82 events on a small economy where the sweep comes every six
blocks, so that nearly every block taken off has a sweep to undo. Each event
is one thing done to the chain, followed by the state it left, written the
same way as for the small chain. There are four kinds of event:

- **A block is offered.** The file gives the node's verdict, what the rules
  for a block's transactions said, and whether the store took the block.
  Blocks are offered for the place after the newest block, for the newest
  block's own place, and for places the node cannot judge them in.
- **Blocks are taken off** down to a height, newest first.
- **Blocks are put back** above a height, as far as they are accepted.
- **Another node's branch is measured**: how much proven work it holds, and
  whether that beats a given figure.

Among the cases: three blocks for one place by three miners who name their
reward alike; a block that takes a place by its lower identifier, and one
that takes it by more work with the higher identifier; a rival that spends
the coin the newest block spent, another that spends a coin the newest block
made, another that spends a coin the newest block's sweep changed, and
another that spends a coin the newest block's sweep took away; five blocks
taken off together, in which a coin is made and spent, and another is swept
and then spent; a switch to another branch that fails at its third block; a
run of blocks put back with a bad one in the middle.

Where the script needs a block that wins or loses by its identifier, it makes
blocks until one comes up that does. The mining is the same every time, so
the file is too.

### The branch with its own key blocks

`branch_keys.json` is a chain of twelve blocks mined with RandomX itself, on
settings where the key changes every four blocks. Another branch parts from
the chain below block 4, which is a key block. The file gives the work the
node finds in that branch in five situations, and every RandomX hash the node
may ask for on the way.

For each block of a measured branch the file holds two hashes: one under the
key block the node holds, one under the key block of the branch. A second
program that has no RandomX of its own answers from this list. Whichever key
it takes it gets an answer, and it is held to the right key by the work that
comes out.

### The RandomX engine, stage by stage

A RandomX hash is long: memory is made from a key, small programs are made
from the key, items of a dataset are worked out from both, and eight larger
programs are run over a scratchpad. A wrong final hash says nothing of where
the fault lies. So `randomx_cvn.json` and `randomx_reference.json` give what
stands after every stage:

- for a key, a digest of all 256 MiB of memory, the eight programs
  instruction by instruction, and eight items of the dataset;
- for a hash, the scratchpad as first filled, then after each of the eight
  programs the registers, the rounding mode, a digest of the scratchpad and
  a digest of the bytes the program was made from, then the hash;
- the three AES routines on fixed bytes;
- sums, differences, products, quotients and square roots in each of the
  four rounding modes, worked out by the Go program with the processor
  itself set to that mode.

The two files are written by a second tool, inside the engine's own folder
(`internal\randomx\answer_key_test.go`), since the first cannot reach the
engine's inner parts. It works each hash out step by step, in one go, and
with the engine's fast form, and stops if the three do not agree.

### The development network's chain

`devnet_chain\` holds the development network's blocks, copied from the node
on this machine by the requests one node makes of another. Each file is one
reply, kept byte for byte. `manifest.json` says how far to read: the newest
100 blocks are left out because they could still be replaced.

`state.json` in the same folder is the Go program's own account of that
chain: it went through every block from the first, judged each against every
rule with RandomX, and wrote down the state at every 500th block and at the
last. This is what the Rust program's first milestone is measured against.

## Making the answer files again

All three commands are run from `E:\cvn_node`. On this machine the three
temporary-folder settings from the Go project's test notes must be in place
first, or Defender stops the test program.

The answer files (about twenty seconds; the last one mines with RandomX and
needs about 256 MB of memory for each key):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run TestWriteTheAnswerKey -count=1 ./node/

The RandomX answers, with CVN's settings and then with the published ones
(about twelve seconds each):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run TestWriteTheRandomXAnswers -count=1 ./internal/randomx/
    go test -tags "answerkey randomx_reference" -run TestWriteTheRandomXAnswers -count=1 ./internal/randomx/

A fresh copy of the chain, into an empty folder:

    python E:/cvn_rust/tools/export_chain.py --out FOLDER --network devnet
        --anchor-height 977797 --anchor-header-file E:/cvn_node/genesis_anchor_devnet.txt

The Go program's account of that copy:

    CVN_COPIED_CHAIN_DIR=FOLDER
    go test -tags answerkey -run TestWriteTheStateOfACopiedChain -count=1 -timeout 90m ./node/

The tool is `node\answer_key_test.go`. It is built only when asked for by
that tag, so no ordinary build or test run includes it. Run twice on the same
code it writes the same files, byte for byte: a change in a file is a change
in what the Go program answers.

## Not in the answer files yet

These are rules or behaviour the Go program has and no answer file tries.
Each needs cases before the part of the Rust program that does it is trusted.

- A block dated more than 120 seconds ahead of the node's clock. It reads the
  clock, so it cannot be a fixed case as the tool stands.
- A block over the size limit. (A block with more fee-paying transfers than
  it may hold is not in the answer files either, but is now tried by the
  tests translated from Go, in `tests\go_sweep\paid_share.rs`.)
- A change of mining algorithm part-way through a chain.
- A branch of more than 20,000 blocks, which is where measuring stops.
- How deep a node lets its own blocks be replaced. The figure is ported;
  the place that asks it is in the part that compares chains with other
  nodes, which is not.
- A node's own file found damaged. No answer file tries it: the Go tool
  would have to damage its database as it goes. It is tried instead by the
  Go program's own tests of a damaged file, translated
  (`crates\cvn-store\tests\go_storage`), and by tests added beside them.
- Which waiting transfers a node keeps and which it puts in a block, and the
  transfers of blocks taken off going back to waiting.
- Following Bitcoin's headers from one block to the next.
- A reward transaction whose fee field is not a number.
- The wallet: recovery words, the saved key, backups.
- Everything between nodes, the HTTP answers, the work server for mining
  software, and the pool.
- Anything that depends on several things happening at once.

## Checked so far

What follows is about the answer files themselves. How the Rust code fares
against them is in `PORTING.md`.

- The answer files were written twice from the same code and came out the
  same, byte for byte, all fourteen of them. Adding the two new ones left
  the twelve earlier ones as they were, to the byte.
- In the replaced chain, the balances and the vault after the last event add
  up to exactly what 27 blocks issued: 1,350 CVN. After blocks were taken
  off and put back, the script checks that the coins are what they were
  before, and stops if they are not.
- The two RandomX files were written twice and came out the same, byte for
  byte. With the published settings, five of the hashes in them are
  RandomX's official test values, to the last digit. With CVN's settings
  three of them are the values the Go program's own tests pin.
- Every event in the two scripts states what it expects (the verdict,
  whether the block is stored, the work found), and the Go tool stops if the
  Go program does otherwise. So each case tries what its note says it tries.
- In the small chain, the balances and the vault after block 100 add up to
  exactly what the schedule issued: 2,625 CVN.
- All 31 blocks that must be refused were refused: 29 as breaking a rule and
  2 as not judged (too little work, and a parent the node does not hold).
- The development network's blocks 0 to 9,231 were copied on 2 December 2026
  and gone through by the Go program from the first block, each judged with
  RandomX: all sound, in 6 minutes 45 seconds. They hold 17 transfers. At
  block 9,231 the balances and the vault add up to exactly what the schedule
  issued: 461,550 CVN. The vault is empty and no coin has been swept, so this
  chain says nothing yet about the vault or the sweep; the small chain does.
