# What the Rust program must match

The Rust program in this folder is a second writing of Covenant Standard (CVN).
The first is the Go program in `E:\cvn_node`. This file says what "the same"
means, where the answers come from, and what has not been checked yet.

The answer files were written by the Go program at commit `beae5f9`, but
for the two RandomX files (`acfea4c`), `wire.json` (`d8f13c2`), and
`standing.json`, `long_numbers.json` and `edges.json` (`9d14634`), which
were written later. No program code
changed in the Go repository between any of those commits. Its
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
- How a refused amount is quoted back to the person who typed it, when it
  holds a character that cannot be shown and is not a plain control
  character: a wide space, a space of no width, a no-break space and
  their like. The Go program writes such a character as an escape
  (`"1\u30002" is not a number`). The Rust program writes the
  character itself. Both refuse the amount. To follow Go to the letter
  the Rust program would have to carry Go's own table of which characters
  can be shown. Found by a reviewer (review R1), in 16,683 of 328,450
  made-up amounts.
- The sentence that refuses a Bitcoin header for its length or its
  characters, when the header holds one of twenty letters. A header is
  put in small letters before it is counted. Which letters have a small
  form is a table in each language's library. Go 1.27.4 follows Unicode
  17 and Rust 1.100 follows Unicode 18, which gave twenty more letters a
  small form (U+A7DD, U+A7E2, U+AB6C, U+AB6D and sixteen from U+1DF40 to
  U+1DF7E). For a header with one of them the Go program says "this
  contains other characters" and the Rust program "this has 159". Both
  refuse the header: none of the twenty becomes a hex digit. The
  difference moves when either library moves to another year of Unicode;
  nothing in this repository says which Rust is to build it. Found by a
  reviewer of the mends.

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
- A record of total work that fits in 128 bits and is too large to add
  the next block's work to is damage in the Rust program. The Go program
  adds numbers of any size.
- A record of total work below nought, or one that needs more than 128
  bits, is read by the Go program as it stands, and the Go program then
  builds on that figure. The Rust program cannot hold either. It takes the
  record for missing and adds the blocks up again, which gives the true
  total. Such a record is in a file only if somebody wrote it there. (A
  reviewer found that these notes said "damage" for this case too, which
  the code did not do.)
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

- the search for a router by UPnP; of each of the two requests made of it
  the first line, the whole body, and the values of `Content-Type` and
  `SOAPAction`; and the renewal every twenty minutes, or the retry every
  thirty;
- that only a device on the home network, serving its own description, is
  believed to be the router;
- that a private node asks nothing, and that `CVN_DISABLE_UPNP` switches the
  asking off;
- the five sentences the owner reads.

Not the same, found by a reviewer, and left so on Nikola's word. Both
come from the Rust program speaking HTTP and reading XML with other
libraries than Go's own. He decided on 3 December 2026 that they need
not be made the same, as long as the asking works as intended: once the
port is done the Go program is frozen and the Rust program is the one
that runs. What "works as intended" rests on so far is pretend routers
on one machine. No real router has been asked by the Rust program yet.

- **How the two requests are dressed.** The Go program writes the names of
  the HTTP headers with capitals (`Host`, `Content-Length`, `Soapaction`),
  in its own order, with `User-Agent: Go-http-client/1.1` and
  `Accept-Encoding: gzip`. The Rust program writes them in small letters,
  in another order, with another `User-Agent`, with `accept: */*` and
  without `Accept-Encoding`. A router that keeps to the standard for HTTP
  sees no difference. Whether any router in use does not keep to it is not
  known: no real router was asked.
- **Which descriptions of a router are read.** Of 30,000 made-up
  descriptions about half are read alike. The cases a real router could
  meet: a description that says it is written in an encoding other than
  UTF-8 is refused whole by the Go program and read by the Rust program;
  and a control address with a space or a letter outside plain ASCII in it
  is escaped by the Go program and sent as written, or not at all, by the
  Rust program.

Not the same, on purpose, and on Nikola's word:

- When UPnP gives nothing, the Rust program asks the router by PCP and then
  by NAT-PMP. The Go program stops at UPnP. Where UPnP works the two
  programs do the same.
- The sentence the owner reads when nothing is forwarded gives both
  reasons, UPnP's and the fallback's, where the Go program's gives one.

## What a message on the wire must match

This is the first part where a difference would part two nodes at once: a
Rust node and a Go node on one network read each other's messages. A frame
the other cannot read is dropped, and counted against whoever sent it.

The same as the Go program, byte for byte:

- **The frame.** Four bytes of length, highest first; 32 bytes of
  signature; the payload. A payload of more than 2,097,152 bytes is not
  written and not read.
- **The signature.** HMAC with SHA-256 over the payload alone, with the
  network's message key: one for the development network and one for the
  CVN Testnet, both written in the program. The setting
  `CVN_NETWORK_AUTH_TOKEN` gives a node another key, as in the Go program:
  whatever bytes the setting holds, valid text or not.
- **The two ports of each network**: 28080 and 28081 on the development
  network, 18080 and 18081 on the CVN Testnet.

The same as the Go program, answer for answer:

- **What reading says when a stream ends or lies.** "EOF" where a message
  would begin, "unexpected EOF" inside one, a refusal that names the length
  when the first four bytes state more than the limit, and a guess at what
  sent them (a web request, a TLS handshake, an SSH client).
- **Room for large messages.** A message of 16,384 bytes or less takes no
  room. A larger one takes room as its bytes arrive, 32 KiB at a time, and
  gives it all back if it is cut short or finds no more. A message that
  finds no room is taken off the connection and not kept, and the message
  after it is read as usual.
- **How the room is shared out.** 16 MiB for everyone but the seeds, of
  which one address holds at most 2 MiB and addresses without a good
  record hold at most 8 MiB between them; 16 MiB for the seeds; 64 KiB for
  an answer that is always short.
- **The name the limits keep for an address.** An IPv4 address is itself.
  An IPv6 address is its first 64 bits, written with `/64` after it.
- **The allowance of messages.** Fifty at once for one address, twenty
  more each second, at most 16,384 addresses remembered, and one shared
  allowance for every address that comes when the table is full.

May differ: how the program waits for bytes. The Go program has a
goroutine for each connection. The Rust code reads from anything that can
be read, and the piece that opens connections gives each connection a
thread of its own (see "What nodes say to each other must match").

## What a node remembers of addresses must match

None of this is a rule of the chain. It decides whom a node listens to,
never which block is valid. Two nodes that differ here still agree about
every block. But a network where some nodes shut out an address and others
do not, or count one machine as two, behaves in ways nobody planned, and
the files a node keeps are read again by whichever program runs next. So it
is held to the Go program all the same.

The same as the Go program, answer for answer:

- **The name an address is kept under**, and the one way an address is
  written: an IPv4 address as itself however it was read, an IPv6 address
  in the short form, small letters, with square brackets before a port.
- **Which entries of another node's list are acted on**: only those on the
  network's own port, never the address that means none or one that many
  machines share, and a name only if it is a seed's.
- **Points, refusals and good records**: one point for a malformed
  message, two for a transfer that is not sound in itself, refused for
  five minutes at ten; refused for ten minutes for a block that breaks a
  rule; a good record for a day; at most 4,096 refusals, 4,096 good
  records and 8,192 counts of points, and which one gives way when a table
  is full.
- **Who is never refused**: the seeds and the nodes the owner named, and
  what the owner is told instead, at most once in ten minutes.
- **The three files**, byte for byte as they are written, and entry by
  entry as they are read: `peers_<network>.json`, and beside it the files
  ending `_refused.json` and `_good.json`. A file written by one program
  is read by the other.
- **Places for nodes that connect**: 600 of them, who is given another's
  place and who makes way, and no more than once in two minutes.
- **Which addresses are a node's own.**
- **Every sentence the owner reads**, to the character.

Not the same, and why:

- **The moment is handed in.** The Go program reads the machine's clock,
  and between two readings it goes by a clock that never runs backwards.
  The Rust code is told what moment it is. The two differ only while the
  machine's clock is being set.
- **Which of several refusals that end at the very same moment gives way**
  when the table is full. The Go program lets go of whichever its table
  gives first, which changes from run to run. The Rust code lets go of the
  one whose name comes first. The same holds for good records of the very
  same age.
- **Reading a web address follows Go 1.27.4**, the version the Go program
  is built with. Go's own reading of web addresses has changed between
  versions (which hosts may stand in square brackets, how many colons a
  host may have). The Rust code follows what the program does as it is
  built today. Only addresses the owner types are read this way.

Not here yet: starting the work that writes the files every few seconds,
and reading the owner's own list of nodes from `miner_config.json`.

## What nodes say to each other must match

This is where a Rust node and a Go node meet. Each reads what the other
says, answers it, and decides from it whom to ask for a block. None of it
is a rule of the chain: it decides how a block reaches a node, never
whether the block is valid. But a node that answers a word differently is
not understood, and one that asks or waits differently makes the network
behave in ways nobody planned.

The same as the Go program, to the byte:

- **The names of the eleven messages**: `PEER_PING:`, `PEER_LIST:`,
  `TX_BROADCAST:`, `BLOCK_BROADCAST:`, `BLOCK_ANNOUNCE:`, `BLOCK_REQUEST:`,
  `RELAY_FEATURES:`, `RELAY_SUBSCRIBE:`, `RELAY_ACK:`, `CHAIN_ASK:` and
  `CHAIN_ANSWER:`.
- **The hello**, `PEER_PING:DISCOVERY_REQUEST`, with `:PRIVATE` at its end
  from a node that asks not to be listed, and the mark `do-not-list` that
  begins such a node's own list.
- **What a node says it understands**: `announce` and `ask`, each read as
  a whole word between commas.
- **The announcement of a block and the request for one**: the height and
  the identifier, written as the Go program writes them. One is acted on
  only if the height is above nought and the identifier is 64 small hex
  digits.
- **The three questions down a connection and their answers**: how high a
  chain is and how much work it holds, which block is held at a height
  (or `none`), and the blocks from a height on; `busy` from a node that
  is changing its chain or has two such answers in hand already.
- **A message is bytes.** It may hold anything, text or not, and nothing
  is turned into text before it is read.

The same as the Go program, answer for answer:

- **Who is let in.** Not an address that is shut out. Two connections
  from one address and no third. A seed always; everyone else into one of
  the 600 places.
- **What is made of each message on a connection another node opened**,
  in the Go program's order: a first four bytes that are no length (a
  point, and the connection closed), a message not signed for this
  network (the same), an address shut out since the connection opened
  (heard no further), an empty message (passed over), the allowance of
  messages, with one of their own for transfers, and then the message
  itself.
- **A whole message must have come by one moment**: thirty seconds on a
  connection another node opened, the wait for the message to begin
  included; one second for the word that a node called up understands
  announcements; four seconds for the list a hello is answered with; and
  the moment a call is kept until. A far end that sends a byte now and
  then gains no time by it.
- **Eight large messages in a row that found no room close a connection**,
  and the count starts again at every message that came whole.
- **How a block is passed on.** Once. Down every open connection, except
  that two connections with one address whose far end gave the same name
  on both are one node, which is sent it once. Nothing is sent to an
  address that is shut out. A block of more than 16,384
  bytes is announced to the nodes that understand announcements and sent
  whole to the others. Eight nodes with no open connection are called up
  afresh; one that says within a second that it understands is sent the
  announcement, one that says nothing is sent the block.
- **How an announced block is asked for.** The first to announce it is
  asked at once. If it has not come after four seconds the next is asked,
  a seed or an address with a good record before the others. Sixteen
  announcers are remembered for one block, one address counts once
  however many connections it has, and a block is followed for thirty
  seconds. 256 blocks are followed at once, of which one address may have
  begun eight that have not come, and who gives way when the table is
  full.
- **A block that comes without the block it stands on.** Its parent is
  asked for down the same connection, when the block is from two to
  seventeen above this node's newest. Two such blocks are kept for one
  parent and 64 in all, until eight seconds after the parent was asked
  for.
- **Which block a node hands over when asked.** One of the 32 it passed
  on last, or one of the newest hundred of its own chain, by height and
  identifier together. Never the first block, and none of its chain while
  it is changing its chain.
- **A call made to hand over a block.** It is kept for four seconds, or
  twelve after an announcement. Each request that is answered earns four
  seconds more, nothing else earns any, seventeen blocks at most are
  handed over, none twice, and a request that is not answered ends the
  call. A call with a transfer ends at once.
- **Questions down a connection.** Answered only down a connection the
  node opened itself. A question of more than 64 bytes, or with a number
  of more than twenty digits, is not read. An answer full of blocks holds
  at most 512 blocks and about 512 KiB, and always at least one block.
  Two such answers may be in hand at once, and down one connection they
  are a quarter of a second apart.
- **Who may be asked down a connection.** A node that said it answers and
  sent a block this node did not hold, but not a seed. Eight are
  remembered, they take turns, and one that does not answer within four
  seconds is asked no more.
- **The nodes heard from.** 200 at most, a seed never gives way, and one
  not heard from for 90 seconds is forgotten. Every fifteen seconds the
  seeds and the remembered nodes are asked whom they know, and sixteen of
  each list are greeted.
- **Transfers that arrive** wait in a queue of 1,024 for two checkers,
  away from the connection they came on. One that finds the queue full
  is let go.

Not the same, and why:

- **The moment is handed in** to the tables, where the Go program reads
  the clock. The connections themselves wait in real time in both.
- **Which of two gives way when both are of the very same moment**: two
  blocks that came at one moment in a full table, two nodes heard from at
  one moment on a full list. The Go program lets go of whichever its
  table gives first, which changes from run to run. The Rust code lets go
  of the one whose name comes first.
- **A thread for each connection**, where the Go program has a goroutine.
  What goes down the connection, and in what order, is the same.
- **Which eight nodes are called up afresh** is drawn at random in both
  programs, so no two runs of either agree.
- **The count of large messages not kept** since the node started, which
  the Go program tells its owner, is not kept.
- **The allowance of messages is looked up for each message**, by the
  name of the address. The Go program looks it up once, when the
  connection opens, and keeps what it found. The two agree unless the
  table of 16,384 addresses is full: a connection that opened while it
  was full shares one allowance with every other latecomer for as long
  as it lasts in the Go program, and only until there is room in the
  Rust code. And two connections from one address always share one
  allowance here, where in the Go program the second may be given a
  fresh one after the table was gone through.
- **A node on the same local network that calls from an IPv6 link-local
  address** (one beginning `fe80`) is known in the Go program by that
  address with the name of the network interface after it, so each such
  node has limits of its own. The Rust code knows it by the address
  alone, so all such nodes on one network share one set of limits. No
  node on the internet calls from such an address.
- **A call to a name that stands for several addresses** tries each in
  turn in both programs. The Go program's library shares the time out
  among them; the Rust code gives each what is left.

Not here yet: what a node does with a block or a transfer once it has
passed the first look, the rules of a private node, the connections a
node opens and keeps to the seeds, and catching up with the network. The
code asks the rest of the node for each of these through one small list
of questions, and each comes with its own piece. Three sentences the Go
program tells its owner are with them: that a block was announced and is
asked for, that a large message was not kept, and that nothing was heard
from a node for 90 seconds.

## What the public pages promise

The Go project publishes pages that state, as fact, what the program does.
People outside write programs from them. The Rust program must do what the
pages say, or the pages must change with it. A copy of each page that is
held by a test is kept in `vectors\pages`, as it stood in the Go repository
at commit `d8f13c2` (3 December 2026); when a page changes there, it is
copied again. They were first copied at `4c47f2e`, and copied again the
same night when both pages were mended after two reviewers had read them.

No program code changed in the Go repository between the commit the answer
files were made at (`beae5f9`) and that one: only tests, pages and scripts
for rig systems. So the answer files are still right.

What follows was drawn up from a note written for this port while those
pages were made, and checked against the pages and the Go code. The note
itself is not published.

**`MINING_SOFTWARE.md`**, for authors of mining software. Held now, by
seven tests translated from the Go program's own
(`cvn-core\tests\mining_software_page.rs`,
`cvn-randomx\tests\mining_software_page.rs`):

- the block whose identifier is the key, at eight heights, on both
  networks; a key every 1,920 blocks, trailing by 100;
- the 43 bytes that are hashed: `0x01`, six bytes of nought, the 32-byte
  identifier, and the nonce lowest byte first at byte 39;
- the target in both forms: 64 hex digits of (2^256 - 1) divided by the
  difficulty, and a job's 8 bytes, lowest first, of (2^64 - 1) divided by
  the difficulty;
- four hashes of blobs under two keys, each with its work value;
- one job worked from start to finish: at difficulty 100, nonce 51 is the
  first that meets the target and nonce 0 does not;
- five hashes of the engine under CVN's settings and the same five under
  RandomX's published settings, and the settings themselves.

Still to be held, when the work server is ported:

- the job a miner is sent, field by field: `blob`, `job_id`, `target`,
  `algo`, `height`, `seed_hash` and no others, with `"algo":"rx/0"`,
  `"extensions":["algo"]` and `"status":"OK"`;
- the work ports, 18083 on the CVN Testnet and 28083 on the development
  network;
- the limits the page states in words: new work at least every 15 seconds,
  the last eight jobs kept, lines of at most 16 KB, ten minutes of silence,
  thirty answers without the work, and the text `low difficulty share`.

The page also says these in words, and no test holds them in either
program. A miner written from the page breaks if the Rust work server
differs in any of them:

- a node that mines for itself hands out work on `127.0.0.1`, unless it
  is started with `--mining-listen ADDRESS`;
- a miner on another machine, at a pool or at such a node, is held to 32
  connections for one internet address and 2,000 in all, and an address
  that sends 100 answers without the work within ten minutes is refused
  for ten minutes;
- the login is the address, with anything after a `.` or a `+` dropped; a
  login that is not an address closes the connection; one connection mines
  for one address; a miner has 30 seconds to log in;
- a node that is catching up with the network, or whose newest block is
  dated ahead of its clock, sends no work, and answers a login with
  `the node is not ready to hand out work yet` and closes the connection;
- `getjob` asked more than once a second is given the last job again;
- the nonce handed in is 8 hex digits in the order they sit in the blob,
  and `result` is not read;
- the answers `unknown or expired job`, `malformed nonce`, `stale job: ...`
  and `block rejected`; `keepalived` is answered with
  `{"status":"KEEPALIVED"}`;
- the further answers `log in with a CVN wallet address: ...`,
  `this connection is already logged in as ...`, `log in first`,
  `no work available` and `unknown method`;
- on a pool: `stale job: the pool is waiting for the network`,
  `stale job: the pool's division has changed`, `duplicate share`,
  `malformed job`, `the pool could not check this share` and
  `the pool could not record this share`; an answer to work the chain has
  left behind is told so before its hash is checked, where a node that
  mines for itself checks the hash first; and `OK` goes to every share
  that meets the miner's own target, one that would have been a block and
  was then refused included.

The packages for rig systems (`deploy\rigs` in the Go repository) start
the CVN edition of XMRig against the work server exactly as that page
describes it, often with a worker's name after a dot in the address.

**`SEED_HOSTS.md`**. Its table must list exactly the seeds the program
has, each with a place and who runs it. Held now, by the Go program's test
translated (`cvn-net\tests\seed_hosts_page.rs`): the Rust program's list is
the page's six, and the development network has none of its own.
The page also states what a seed is trusted with, read from the code and
held by no test in either program. Each comes with a part of networking
that is not ported yet, and must be the same there:

- a seed is never refused by other nodes;
- a private node connects to the seeds and is passed on to nobody, so a
  seed sees its address; it also sends the blocks it finds up to the
  seeds, so a seed can tell which address a block came from;
- a private node's first download is settled once two different seeds hold
  its chain, counted by machine;
- a public node's is settled once one node that is not a seed holds the
  same chain; a private node whose owner names another node with
  `--connect` is settled by that node or by two seeds, whichever answers
  first;
- if no seed answers for a minute and a half, a private node connects to
  the public nodes it knows of as well.

**`EXCHANGE_GUIDE.md`** states, among much else, two things that look like
faults and are how the Go program behaves, so they are kept:

- the limit of 100 blocks on replacing a node's own blocks does not at
  first cover blocks the node downloaded when it started;
- a node that does not mine never drops a waiting transfer for its age.

**`UPGRADES.md`** says of the program as it is: a node does not say which
release it runs and does not learn what others run; a release does not
count down to a rule's height; a node left behind by a rule change is told
only in part. When a seed sends it a block it reads as breaking a rule, it
says that it and the network may be reading the rules differently
(`sayTrustedNodeDisagrees` in `peer_standing.go`). It does not name the
release to install, and says nothing when a change only forbids something.
The page also says, from the limit of 100 blocks and not from a trial,
that a node which went on for more than 100 blocks under an old rule will
usually not come back by itself, and that its log says so.

**The explorer** is a separate Rust program that repeats the node's
reward, vault and sweep rules. It asks a node for `/tip`, `/blockhash`,
`/blocks/batch`, `/block` and `/addresses`. The Rust node must answer
those in the same shapes.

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
    `while (isZeroOrPowerOf2(imm32_))`). One such key was then found by
    searching four million (nine of them draw such a divisor), and is in
    the answer files: with it the Go engine does make a program that
    multiplies by the reciprocal of 2, which the reference program, as
    written, never would. **A reviewer has since run published RandomX
    itself** (review R2, 3 December 2026): for that key it gives other
    hashes than the Go and Rust engines do, and over 1,048,576 keys it made
    other programs for exactly the two that draw a power of two. What this
    means for a network: when a key block's identifier happens to be such a
    key, every node checks work with one hash and mining software built
    from published RandomX works with another, so miners using it find
    nothing a node accepts until the key changes, 1,920 blocks later. A
    miner cannot choose the key cheaply, since each try at an identifier
    costs the work of a block.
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

31. A stream that ends straight after the four bytes of a length is called
    the end ("EOF"), as if no message had begun. One that ends inside the
    length, the signature or the payload is called cut short ("unexpected
    EOF"). So is a large message of which nothing arrives. But a large
    message that found no room, and ends before the rest of it has been
    taken off the connection, is called the end again.
32. The name the limits keep for an address is worked out only for an
    address Go's own reader accepts. One written with a zone after it
    (`fe80::1%eth0`) or with a nought in front of a number (`192.168.01.1`)
    is kept as it is written. A neighbour on the same local network who
    calls over IPv6 can come with such a zone, and is then counted under
    its whole address and not its first 64 bits. Nodes that call across
    the internet come without one.
33. An address that takes nothing from the shared room is written into the
    table of addresses all the same, with nought beside it, and stays
    there until that address next gives something back. A connection
    never takes nothing, so this has not been seen to happen in a node.

34. The counts of room are 64-bit numbers that wrap round. A count taken
    past the largest of them comes out far below nought, and room is then
    given as if the room were empty. Nothing a node reads comes near: it
    takes room 32 KiB at a time, and no message is over 2 MiB.

35. A moment in one of a node's files that is too large a number to count
    from the year 1 wraps round into the far past. A refusal ending at
    9,223,371,974,719,179,007 seconds is cut down to ten minutes like any
    other dated far ahead; one ending a second later is passed over as
    long ended. Such a number is in a file only if somebody wrote it
    there.
36. Reading the file of refusals counts every entry it accepts, also a
    second entry for the same address and one that changes nothing because
    the address is already refused for longer. So "so many addresses are
    still shut out" can say more than there are.
37. A node the owner named by name, and not by number, is not kept from
    being refused. Refusals go by the number of an address, and the list
    of who is never refused then holds the name, which no number matches.
    The seeds are written as numbers, so they are not touched by this.
    Found while porting; it is the Go program's to mend, and kept here.
38. Asking remembered nodes for blocks leaves out a host that is already
    on the list, by looking for `//host:` in each listed address. An IPv6
    host stands in square brackets there, so it is never found and is
    asked again. And a node remembered under two ports is asked twice.
39. When the file of known nodes names one node more than once, written
    different ways, the last entry in the file is the one kept, also when
    it is the older.
40. An entry of another node's list that names this machine's own loopback
    address is acted on, though the same address is never remembered as a
    known node. And a zone written after an IPv4 address in its IPv6 form
    is dropped, where a zone after any other IPv6 address refuses the
    entry.
41. The names `0.0.0.0`, `127.0.0.1` and `::/64` count as names the limits
    keep, so the file of refusals can refuse them.

42. By UPnP both programs believe any device with a home address that
    answers the search and serves its own description, and then send their
    requests wherever that description says, on any machine. So anybody on
    the home network can pass for the router.
43. By UPnP whatever stands between the tags of the router's answer is
    taken for the node's outside address without a look at it, and shown
    to the owner. (By PCP and NAT-PMP, which only the Rust program has, an
    address that can be nobody's is not taken.)
44. In making the small programs a key is turned into, published RandomX
    stops a program when an operation cannot be scheduled the second time
    it is tried. The Go generator has no such check and keeps the
    instruction. By a reviewer's reading of all three; among 8,388,608
    programs none reached it.
45. In the same place, when 256 instructions in a row have been thrown
    away, published RandomX drops the instruction in hand. The Go
    generator keeps it for the next group. By the same reading; the
    longest run of throw-aways seen was 3.
46. The exponent of a number is counted digit by digit only until the
    count has reached 10,000. Digits of it after that are dropped. So an
    exponent of five digits is counted whole, and one of six digits is
    cut to its first five (noughts in front of an exponent do not
    count as digits of it). A number written with a hundred thousand
    digits, and an exponent to match, is then read as another number.
    The number one, written as nought, a point, 99,999 noughts, a one
    and `e100000`, is read as nought, and the Go program takes a
    transfer that gives it as its size. A number as good as nought,
    written as a one, 99,600 noughts and `e-100000`, is refused as too
    large, and the message with it. This is the reading of numbers in
    Go's own library (`strconv.ParseFloat`; in Go 1.27.4 the code is in
    `internal/strconv/atof.go`). It is in `long_numbers.json`.
47. A whole number of more than 800 digits that lies beside a half-way
    mark is read as a number many times ten smaller. Go's library looks
    first at a number's first 19 digits. If the number they make and the
    number one above it come to the same answer, that is the answer, and
    it is the right one. If they do not, because the number lies beside
    the mark half-way between two numbers the machine can hold, the
    library reads the text again into a store of 800 digits, and takes
    the point to stand after the last digit it stored, however many
    digits came before the point. So the half-way mark just above 0.92,
    written as a whole number of 5,000 digits with `e-5000` after it, is
    read as nought, and the Go program takes a transfer that gives it as
    its size. With 801 digits before the point the answer is ten times
    too small (0.092), with 1,000 it is 10^200 times too small. A number
    of any length that
    does not lie beside such a mark, and any number with 800 digits or
    fewer before its point, is read rightly. In the same library, and
    in `long_numbers.json`.

48. A source that is asked how high its chain is, and whose answer is
    lost on the way or is the word `busy`, is forgotten as a source. For
    the other two questions the same two answers count as no answer and
    nothing is forgotten. The answer to the first question is read as a
    record, and neither word is one.
49. An announcer that is pushed off a full list of sixteen by a seed or
    an address with a good record is never put back on it, however often
    it announces the block again down the same connection. It is still
    noted as having announced, so its later announcements match nothing.
50. A node holds an announced block if the block of its own chain at the
    announced height has the announced identifier. A block it holds,
    announced with the right identifier and another height, counts as
    not held once it is no longer among the 32 passed on last, and is
    asked for again.
51. On one call seventeen blocks are handed over, not sixteen: the count
    is compared with "at most 16" before each block and not after.

Numbers 48 to 51 were found by the reviewer of how a block and a transfer
travel, by reading. The Rust program does as the Go program does in all
four. Number 51 is held by a test worked out by hand. The other three
have no test of their own: the code is the Go program's, line for line,
and no test would fail if one of them were mended by mistake.

Numbers 42 to 47 were found by reviewers (reviews R1, R2 and R3, and
the review of the mends). The Rust program does as the Go program does
in all six. For numbers 46 and 47 it did not until each was found: it
read such numbers truly, and so took a transfer the Go program refuses
and refused one it takes. Both rest on the Go library of the version the
Go program is built with. A later Go that read numbers otherwise would
change which transfers are valid.

Numbers 35 to 41 were found while porting what a node remembers of
addresses, by asking the Go program, and are in `standing.json`; number 37
was found by reading and follows from the answers there.

Numbers 27 to 30 were found while porting storage, by reading the Go code,
and are kept. Each is held by a translated Go test or one added beside
them, not by an answer file. Numbers 31 to 34 were found while porting a
message on the wire, by asking the Go program, and are in `wire.json`.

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
| `wire.json` | A message between nodes: the two networks' keys and ports, the limits, frames as they are written, signatures checked, what the reader makes of 74 streams, guesses at what sent four bytes, five scripts of taking and giving room, and the names of 25 addresses | 709 answers |
| `standing.json` | What a node remembers of the addresses it deals with: names of addresses, addresses with a port, lists of nodes, who is never refused, runs of faults, refusals and good records, the three files, known nodes, a node's own addresses, and places for nodes that connect | 4,023 answers |
| `relay.json` | How a block travels and how one node asks another about its chain: the figures and the words, announcements and messages as they are read, answers to questions about a chain of six blocks, which block is handed over, what is held of announced blocks after each of 877 events, which open connections a block goes down, who may be asked down a connection, and what is made of answers that come back | 9,448 answers |
| `mesh.json` | Whole conversations with a Go node on real connections: what it answers to each message down a connection another node opened and what it holds afterwards, what it says when it calls with a block or a transfer and how long it keeps the call, and what it makes of the list a hello is answered with | 17 conversations, 11 calls, 13 hellos; 863 answers |
| `long_numbers.json` | Numbers with a fraction or an exponent written at great length, each as the size of a transfer in a message that holds nothing else: whether the message is read, and the number bit for bit. Exponents round every figure at which a reader stops counting, and numbers at, just above and just below twelve half-way marks, written with 700 to 5,000 digits | 860 numbers |
| `edges.json` | Edges of the reader of messages and of the signature check that no test tried until a reviewer put faults into the Rust rules and found them unnoticed: a list given again after an empty one, bytes that are not letters inside a text, a character written in two halves that do not go together, one list item more than a message of its length or a block of the largest size may hold, and a signature whose key has a number written below nought | 45 messages, 13 signatures |
| `pages\` | Copies of two public pages of the Go project, which tests hold the program to | 2 pages |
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

The answers about a message on the wire (a few seconds):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteTheWireAnswers$' -count=1 ./node/

That tool is `node\answer_key_wire_test.go`, built only when asked for by
the same tag.

The answers about what a node remembers of addresses (a second or two):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteTheStandingAnswers$' -count=1 ./node/

That tool is `node\answer_key_standing_test.go`. The Go program reads the
clock while it answers, so the tool gives every moment as so many seconds
from "now" and rounds what comes back to the second. Run twice it writes
the same file, byte for byte.

The answers about how a block travels (about 35 seconds), and then the
whole conversations (about a minute and a half, since the Go program
waits in real time):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteTheRelayAnswers$' -count=1 ./node/
    go test -tags answerkey -run 'TestWriteTheMeshAnswers$' -count=1 ./node/

Those tools are `node\answer_key_relay_test.go` and
`node\answer_key_mesh_test.go`. Each is run by itself, as written here.
Run in one go with another tool, the made-up blocks of the second get
other names, because the Go test helpers number the rewards they make
from the start of the program. The answers are then as true, but the
file is not the same file.

The answers about numbers written at great length (a second or two):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteTheLongNumberAnswers$' -count=1 ./node/

That tool is `node\answer_key_numbers_test.go`.

The answers about edges no test tried (under a second):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteTheEdgeAnswers$' -count=1 ./node/

That tool is `node\answer_key_edges_test.go`.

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
  clock, so it cannot be a fixed case as the tool stands. The Rust rule is
  handed the time, and a test holds it at 120 seconds and at 121
  (`tests\at_the_limits`).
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
- What a node does between nodes beyond what `relay.json` and
  `mesh.json` hold: the connections it opens and keeps to the seeds, the
  rules of a private node, and catching up with the network.
- What happens exactly at a limit of time (a refusal at the moment it
  ends, a good record a day old to the second). The Go program reads its
  own clock and cannot be asked. These are tried by tests worked out by
  hand from the Go code. Also the HTTP answers, the work
  server for mining software, and the pool.
- A connection closed after eight large messages in a row found no room.
  No answer file tries it. It is tried by two of the Go program's own
  tests, translated (`crates\cvn-net\tests\go_relay`).
- Anything that depends on several things happening at once.

## Checked so far

What follows is about the answer files themselves. How the Rust code fares
against them is in `PORTING.md`.

- The answer files were written twice from the same code and came out the
  same, byte for byte, all fourteen of them. Adding the two new ones left
  the twelve earlier ones as they were, to the byte.
- `wire.json` was written twice from the same code, at the Go commit
  `d8f13c2`, and came out the same, byte for byte. It was first written at
  `4c47f2e`. Eight cases were added after faults put into the Rust code on
  purpose went unseen, and a script of counts that wrap after a reviewer's
  pass; every earlier answer is in the new file unchanged.
- `standing.json` was written twice from the same code, at the Go commit
  `9d14634`, and came out the same, byte for byte, each of the five times
  cases were added to it.
- `relay.json` and `mesh.json` were each written three times from the
  same code, at the Go commit `9d14634`, each tool run by itself, and
  came out the same, byte for byte. At first a few outcomes in
  `relay.json` changed from run to run. The tool now gives each event a
  fixed moment, and they no longer do.
- `long_numbers.json` was written twice from the same code, at the Go
  commit `9d14634`, and came out the same, byte for byte, both times
  cases were added to it: 205 numbers after review R1, 860 after the
  review of the mends.
- `edges.json` was written twice from the same code, at the Go commit
  `9d14634`, and came out the same, byte for byte.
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
