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
library, no bindings. Where a network names no height for the rules the Go
program does not have, each must accept every block the other makes. Until
11 December 2026 they ran side by side that way on the development network.
Since then that network is run by the Rust program alone, with those rules
from its first mined block, and no Go node follows it. After the
change-over, the Go program is kept as it stood, as a record.

During the port nothing is improved. Where the Go program does something
odd, the Rust program does the same odd thing, and the oddity is written down
below. Mending it is a later change, made in one place, on purpose. On 5
December 2026 most of them were mended in the Rust program, which is the
change; "Odd things the Go program does" says which.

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
  difficulty rule reads; the RandomX key block. A parent that is not held
  leaves the block not judged; a parent that is there and cannot be read is
  this node's own damage (number 27, mended on 5 December 2026).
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
  believed to be the router (since 5 December 2026 the Rust program goes
  further, and believes only an answer from the router's own address when
  it knows it, and follows no description that points at another machine:
  number 42);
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
- **What a node says it understands**: `announce` and `ask`. `ask` is
  read as a whole word between commas. `announce` is looked for anywhere
  in the message (number 52 of the odd things below).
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
- **A call to a name that stands for several addresses.** The Go
  program's library counts the looking up of the name in the time a call
  may take, shares the time out among the addresses, and when a name has
  addresses of both kinds starts on the second kind a third of a second
  after the first. The Rust code looks the name up with no limit of its
  own and then tries each address in turn with what time is left. The
  seeds and every address another node sends are numbers, so only a node
  its owner named by name is touched.
- **No connection is kept alive by the system.** The Go program's library
  has the system send a keep-alive every fifteen seconds on an idle
  connection. Both programs give up a silent connection themselves, after
  30 or 45 seconds, and say hello every fifteen, so nothing rests on it.

Not here yet: what a node does with a block or a transfer once it has
passed the first look, and catching up with the network. The code asks
the rest of the node for each of these through one small list of
questions, and each comes with its own piece. (The rules of a private
node and the connections a node keeps came with the piece after this
one, and are in the next section.) Three sentences the Go
program tells its owner are with them: that a block was announced and is
asked for, that a large message was not kept, and that nothing was heard
from a node for 90 seconds.

## What a private and a public node do must match

A node is private or public, decided when it starts. A private node keeps
its address to the seeds; a public node lets others connect and is passed
on. And every node keeps a few connections open to the seeds and to public
nodes, which is how a node behind a home router is sent blocks at all.
None of this is a rule of the chain. But it decides who learns a miner's
address, and whether a block a miner finds reaches the network.

The same as the Go program, to the character:

- **What a node says of itself when it starts**, in its three forms, and
  the refusal when both `--public` and `--private` are given.
- **What a private node tells its owner** when its seeds go quiet and when
  one answers again.
- **What a node tells its owner about its connections**: that a feed of
  blocks is open (the first as news, the others as a note), that one has
  closed, and that a node asked to be pushed blocks.

The same as the Go program, answer for answer:

- **Which of the two a node is.** Private unless started with `--public`.
  A node that serves the network, a seed or a pool, is public unless
  started with `--private`.
- **What a private node does.** Its hello carries the mark. The list it
  gives is the mark and then the seeds. It does not ask its router for
  anything. It calls the seeds and the nodes its owner named, and no
  other, until no seed has answered for ninety seconds; then it calls the
  nodes it knows of as well. On a network with no seeds, where its owner
  named nobody, it calls whom it knows.
- **Whom a node trusts**: a seed at the network's two ports, and a node
  its owner named, at those ports by its host or at any other port as the
  owner wrote it.
- **The list a public node passes on**: the seeds, then the nodes it has
  heard from that answered a call of its own in the last thirty minutes,
  in the order of their names, 200 at most.
- **Whom a public node calls back** to see whether it accepts
  connections: not a seed, not itself, not a program on the same machine;
  one address once in ten minutes, the many IPv6 addresses of one owner
  as one; not within ten minutes of an answer; eight calls at once; 400
  calls and 400 answers remembered.
- **Whom a node keeps a connection open to**: the seeds, the nodes it
  remembers, the nodes it has heard from, and for ten minutes the nodes
  another node's list named, 200 at most. Eight connections at once. Not
  to itself, not to a node it may not call, not to one that is shut out.
- **How long a node that could not be called is left alone**: two
  minutes, or twenty seconds for a seed or a node the owner named. Only a
  far end that never sent a message signed for the network counts as one
  that could not be called. A node that sent a block with false work is
  left alone for the ten minutes it is shut out.
- **What a node says when it opens a connection**: that it wants blocks
  pushed down it, with the name it made up for itself; what it
  understands; and its hello. Then a hello every fifteen seconds.
- **What is made of each message on such a connection**, with what
  differs from a connection another node opened: a whole message has 45
  seconds to come; questions about the chain are answered here and
  nowhere else; the newest block is told to a far end that says it
  understands announcements, once; large messages that find no room never
  end the connection; and the four things in numbers 54 and 55 of the odd
  things below (which the Rust program no longer does since 5 December
  2026).
- **A private node that called a stranger while its seeds were quiet**
  hangs up within fifteen seconds of a seed answering again.
- **A far end that turns out to be this node itself** is noted, and not
  called again.

Not the same, and why:

- **The moment is handed in** to the tables, as in the pieces before. For
  who answered a call and who was called back, a node hands in the
  machine's clock, where the Go program goes by a clock that never runs
  backwards. The two differ only while the machine's clock is being set:
  set back an hour, nobody is called back for an hour; set forward half
  an hour, every node must answer a call again before it is passed on.
- **In which order the nodes named in other nodes' lists are called**
  when there are more than there are free connections. The Go program
  takes them as its table gives them, which changes from run to run. The
  Rust code takes them in the order of their names.
- **A read that is waiting when this end closes a connection** ends
  within a tenth of a second (measured on this machine: 33 thousandths).
  In the Go program it ends at once.

Not here yet: reading the owner's own list of nodes from
`miner_config.json`. The list is handed to this code, and whoever starts
the node reads the file. Starting the node as private or public, and the
work that looks every twenty seconds whether the seeds are quiet, are the
node's as well; what each decides is here.

## Whom a node catches up from must match

A node compares its chain with another node's and follows the other if it
proves more work. Before anything is changed, the node decides whom to
ask, and asks. That part is here; the pass that changes the chain is the
part after it. None of this is a rule of the chain. But the questions go
to Go nodes and their answers are read here, and whom a node will not ask
is what keeps one lying node from holding it.

The same as the Go program, to the byte:

- **The three requests**: `/tip`, with `/block` for an older node;
  `/blockhash?height=N`, with the blocks themselves for an older node;
  and `/blocks/batch?start=N`. One stroke at the end of a node's address
  is taken off first.
- **What the owner is told when a source is set aside.**

The same as the Go program, answer for answer:

- **What is made of an answer.** The first record of it is read and what
  follows is not looked at; the word `null` is a record with nothing in
  it; names are read whatever their capitals. Two megabytes are read of
  an answer about a chain, 4,096 bytes of an answer about one block, and
  24 megabytes of an answer full of blocks, of which 512 blocks are
  taken. Work is a whole number above nought of at most eighty
  characters.
- **Which answers send a node to the older way of asking**: "not found",
  and for one block's identifier also a request that failed. Any other
  answer than "done" is no answer.
- **Sources set aside**: for ten minutes after a pass in which a source
  did not deliver the better chain it claimed. One that sent no blocks is
  let off once in ten minutes.
- **Sources remembered for delivering**: eight, for a day.
- **The order in which nodes are asked**: the nodes the owner named and
  the seeds; then those that delivered before and those remembered from
  earlier runs; then those heard from in the last thirty seconds, the
  ones that answered a call first, sixteen at most; then each node that
  can be asked down an open connection, by itself. A later kind is asked
  only when no node of an earlier kind claims a better chain. A private
  node asks only whom it may call, and nobody asks a node that is shut
  out; the first kind is asked whatever.
- **Which node is chosen**: the one claiming the most work; among those
  claiming the very same work, the one that answered soonest; a node that
  does not say its work, by its height, and never over one that did.
- **Where two chains part**: found by halving, each height asked a second
  time before a node counts as silent.
- **How much of its own chain a node may replace**: 100 blocks, not
  counting the blocks of a first download that nobody but the seeds has
  yet vouched for.
- **When a pass may be started** for a block that fits nowhere: once in
  thirty seconds; and for a block dropped while a pass ran: at once, and
  then three seconds apart.
- **The blocks a node sends in one answer**: up to 512, stopping once
  they add up to four megabytes by the rules' measure.

Not the same, and why:

- **The moment is handed in**, as in the pieces before, and so is how
  long each node took to answer.
- **In which order nodes of one kind are asked**, where the Go program
  takes them as its tables give them. It changes which is asked first; it
  does not change which is chosen, unless two claim the very same work
  and answer in the very same time. One kind is not left to that: of the
  nodes that have merely been heard from, only sixteen are asked in a
  pass, and which sixteen is drawn afresh each time, as the Go program's
  table gives them in an order that changes with every reading.
- **An answer that sends the node elsewhere is not followed.** The Go
  program's library follows such an answer, up to ten times. No Go node
  sends one. The Rust code takes it for no answer.
- **The machine's settings for a web proxy are not used.** The Go
  program's library uses them for these requests. A node talks to other
  nodes over connections no web proxy carries, so a node that needs one
  cannot run in either program.
- **An answer sent in pieces whose last piece is cut short** is taken by
  the Rust code's library and refused by the Go program's. Only a broken
  node sends one.

The pass itself, the download when a node starts, settling a first
download, and working proofs out on several cores are in the next
section.

## What a pass does must match

A pass compares this node's chain with the chain of the node it chose,
and follows the other if it proves more work. It is the one part of a
node that takes the node's own blocks off. None of it is a rule of the
chain: every block a pass adds is judged by the rules, exactly as a block
from a neighbour is. But a pass decides which chain a node is on and whom
it stops asking, so a Rust node and a Go node must come out of the same
pass the same.

The same as the Go program, to the byte:

- **What the owner is told**: every sentence of a pass, of a download
  and of a node whose own file is in the way, in the order they are
  said. Four kinds of sentence are left out of this, under "not the
  same" below.

The same as the Go program, answer for answer:

- **Where a pass ends**: the node's newest block and the work its chain
  holds.
- **What it asks, and how often**: each other node was asked for its
  height, for an identifier and for blocks as many times by the Rust
  node as by the Go node, in every case played.
- **How far back it looks**: no further than the node may replace its
  own blocks. A branch that parts further back is not followed; a node
  that shares no block at all is on another chain.
- **What it compares against**: the node's newest block as it was when
  the comparing began. If a block arrived meanwhile the chains are
  compared again, three times at most.
- **When the node's own blocks come off**: only when the other branch
  has shown more work than they hold, and only if the newest block is
  still the one measured against. They come off all of them or none.
  If the node ends the pass with less work than it began with, they are
  put back.
- **How blocks are taken**: one answer at a time, up to the height the
  source claimed. A block of another height than the next is passed
  over, and so is a block the node already holds. An answer with no
  blocks is asked for once more if the source still claims the block.
  A block that fails the check ends the pass; the sound ones before it
  stay.
- **What becomes of the source.** If the chain holds more work at the
  end than at the start, the source is remembered for delivering. If
  not, it is set aside for ten minutes, unless the pass ended without a
  verdict (the source stopped answering while chains were compared; the
  newest block moved; the trouble was in this node's own file; a block
  was dated from 121 to 240 seconds ahead of this node's clock), or it
  gave no answer down its own connection, or it sent no blocks and is
  let off, once.
- **When the node stands still**: only once blocks are about to come
  off or go on. Comparing and measuring disturb nothing.
- **A block that arrives meanwhile**: placed if the chain is not being
  changed, dropped and remembered if it is. If it is one of the blocks
  on their way the pass goes on; if it is not, the pass ends and nobody
  is blamed.
- **A node whose own file is in the way**: it keeps its chain, blames
  nobody, says so once in ten minutes for each kind of trouble, and
  waits ten minutes before it tries the same thing again: on the same
  newest block, or back to the same block or below.
- **The download when a node starts**: passes for as long as a seed or
  a node the owner named claims better and each pass gains; then three
  more at most for the other nodes. It is settled by a node that is not
  a seed and holds the same block two below the newest; for a private
  node by two seeds; and at once when nothing came and nothing was
  replaced. Until then the height it began from is kept in the file.

Worked out by hand from the Go code, not asked of the Go program:

- **The limits of time**: ten minutes to the nanosecond; a block dated
  121 and 240 seconds ahead, and 120 and 241; the five minutes a pass
  may take.
- **One pass at a time**, and what becomes of a request for a pass
  while one runs.
- **The look for a node that is ahead**: three blocks, or more work at
  no greater height.
- **Proofs worked out ahead**: four to a core, the proofs under one key
  together, nothing unless the first block follows the newest and
  carries the difficulty required, nothing more after a group in which
  a proof fell short; and 4,096 answers kept for repeat checks.

Not the same, and why:

- **The moment is handed in**, as in the pieces before. A node has one
  clock, and a test can set it.
- **Four kinds of sentence.** The reason a file gives for not being
  readable is each program's own wording, so three sentences agree up
  to that reason and no further. And the sentence for a block that was
  not stored ("STORAGE REFUSAL") is worded by the Rust store; the Go
  program prints its own and does not log it.
- **A pass that comes to a sudden end gives back what it holds**: "a
  pass is running" and "the chain is being changed". In the Go program
  a sudden end stops the whole program. In the Rust program the thread
  ends, and without this no pass would ever run again and the miner
  would never start again.
- **The newest block is read once** at the start of each round of
  asking for blocks, where the Go program reads it twice in a row. A
  block that arrived between the two readings would have the Go program
  check blocks against a parent it no longer holds on top, and blame
  the source.
- **While another branch is measured**, the Rust node reads its own
  file as it stood when the measuring began. The Go program reads it
  afresh for each key it needs. They differ only if the chain changes
  meanwhile, and then the pass ends without a verdict in both.
- **A pass that is to follow in three seconds** waits on a thread of
  its own, where the Go program sets a timer.
- **Single proofs.** The Go program works out one proof at a time for
  the whole node. The Rust engine can be asked by several threads at
  once. Which proofs are worked out, and what is kept, is the same.
- **What the owner is told is kept until something shows it**, 1,024
  sentences at most, the oldest let go first. The Go program writes each
  line out at once and keeps none.
- **A file that cannot be read at all** when another branch is to be
  measured: the Rust node asks the other node for nothing, the Go node
  asks for the first answer and then finds it cannot go on. Both keep
  their chain and set the source aside.
- **In which order sources of one kind are remembered**, as in the
  section before.

Not here yet: what the rest of the node does when blocks come off or
go on (waiting transfers, balances, passing a block on). The pass hands
that over through two calls, which nothing yet takes: of blocks taken
off on a thread of its own, as the Go program does it, and of a block
stored at once. Nor what becomes of a block that arrives from another
node, beyond placing it on the newest block.

## What a node keeps waiting must match

A transfer waits in a node from the moment the node takes it until a
block carries it. Which transfers a node lets in decides what it passes
on to other nodes, and the words it refuses one with are what a wallet
shows. Which of them a miner puts in a block is the miner's own choice,
and cannot be seen from the block; it is ported as it is all the same,
so that a Rust miner fills a block as a Go miner does.

One thing here is a rule of the chain, and was ported with the rules:
the transfers that pay a fee may take at most four fifths of a block.

The same as the Go program, to the byte:

- **The words a transfer is refused with.**

The same as the Go program, answer for answer:

- **Which transfer is let in**: one that could be mined on the chain as
  it stands, is not held already, and is no larger than the room a block
  has for transfers.
- **Putting a waiting transfer aside for one that pays more**: a
  transfer that spends a coin some waiting transfers spend takes the
  place of all of them, if its fee is more than theirs added together.
- **Which transfers count as settled**: those that pay no fee and spend
  only coins at least a day of blocks old, on a network that sweeps.
- **Who makes way in a full table.** One that has waited too long goes
  first. A transfer without a fee that spends young coins never pushes
  anything out and is the first to go. A fifth of the table is kept for
  settled ones: while they hold less, one of them takes the place of the
  cheapest paying transfer; while they hold more, a paying transfer takes
  the place of the newest of them. Otherwise a paying transfer takes the
  place of a cheaper one, the later of two that pay the same.
- **What a miner takes**: four fifths of the places and bytes for the
  highest fees; a fifth for settled transfers without a fee, longest
  waiting first; what either leaves goes to the other as far as the rule
  allows; and whatever is still free takes transfers of young coins.
  Two transfers that spend one coin never go in together. On a network
  that does not sweep it is the highest fee first.
- **What is dropped on the way**: a transfer that has waited two hours,
  or is no longer valid.
- **One choice for a newest block**, used again for five seconds.
- **A stored block takes its transfers out, and the transfers of blocks
  taken off go back**, as far as they are still let in.
- **One look at the coins.** Every coin a transfer names is read from
  the file as it stood at one moment, and so is every coin of every
  waiting transfer when a miner asks. A block stored meanwhile is seen
  whole or not at all.
- **Which height the next block is taken to have**: one above the newest
  block as it is read, and 1 if the newest block cannot be read.
- **A file whose coins cannot be looked at**: a transfer is refused with
  "coin database missing", and a miner is given nothing while nothing is
  dropped.

Worked out by hand from the Go code, not asked of the Go program: two
hours to the nanosecond; a fifth of the table rounded down; two that
arrived at the very same moment; five seconds to the nanosecond; a
transfer exactly as large as a block's room.

Not the same, and why:

- **The moment is handed in**, and the coins are asked for through a
  function.
- **Which of several transfers that have waited too long makes way**:
  the Go program takes whichever its table gives first, the Rust code the
  one whose identifier comes first. One goes for each transfer that
  arrives, so in the end all of them go in both.
- **Listing the waiting transfers**: the Rust table can list them, in
  the order of their identifiers, for its tests. No part of the Go
  program lists them.
- **"node is not ready" is never said.** The Go program refuses a
  transfer with those words while its file is not open. A Rust node has
  its file open before anything can hand it a transfer.
- **The moment a transfer arrived is read before the table is locked**,
  where the Go program reads it under the lock. Two transfers that reach
  two threads within microseconds may be noted in the other order than
  they were let in. Which of them counts as having waited longer is as
  much chance in the Go program.
- **If the machine will not start one more thread**, the transfers of
  blocks taken off are put back at once by the thread that took the
  blocks off. The Go program's goroutine cannot be refused.

## What a node answers over HTTP must match

Other nodes ask a node for its blocks over HTTP when they catch up.
Wallets ask it for an address's coins and hand it transfers. The block
explorer, exchanges and anyone with a browser read its pages. All of them
were written against the Go program, and none of them is asked to change
when the node behind an address becomes a Rust node. So here the measure
is not "an answer a careful client would accept" but the Go program's own
answer.

The same as the Go program, to the byte:

- **Every page of the first set** (`/`, `/index.html`, `/addresses`,
  `/peers`, `/blocks/batch`, `/tip`, `/blockhash`, `/block`,
  `/transaction`, `/utxos`, `/audit`, and `/pool.json` and `/pool` as a
  node that runs no pool answers them) and the one page of the second
  (`/status`): the status, every header a page sets, and the body. That
  includes the names in an answer and their order, the newline that ends
  it, how an amount in CVN is written (0.00000101, and 9.9e-7 below a
  millionth), `null` for no blocks, an empty value for
  `Access-Control-Allow-Origin` where the Go program sends one, and the
  words of every refusal. (Numbers 70, 71, 73, 74 and 75 of the odd things
  below are mended in the Rust program since 5 December 2026, and its
  pages answer otherwise in those places.)
- **Which page a path leads to.** A path is matched part by part with
  its escapes undone, so `/t%69p` is `/tip` and `/blocks%2Fbatch` is no
  page. A path that is not tidy (`//tip`, `/./tip`, `/a/../tip`) is sent
  on with status 307 to the tidy one, with the question after it as it
  came, and for GET with the small page the Go library writes.
- **How a question is read**: the first value given for a name; a pair
  with a `;` in it or with something that is no escape passed over; `+`
  for a space; a height or a start that is digits with a sign before
  them if any, and nothing else.
- **What the web server itself answers**, before any page is asked: 400
  for a request it cannot read, with the Go library's words where it
  adds some (a missing or malformed `Host`, a header name with a space),
  431 for lines of more than 69,632 bytes before a body, 501 for a body
  sent in a way it does not know, 505 for a version it does not speak,
  417 for something expected that it does not do, and nothing at all for
  a caller that sent nothing, or that sent fewer than four bytes of a
  second request and stopped.
- **When a connection is kept and when it ends**: by the version the
  caller speaks and what it says in `Connection`; after a body that was
  larger than a page would read, or of which a quarter of a megabyte or
  more was left unread; after a body in pieces that was not as pieces
  are written; and after a caller that asked whether to go on and was
  not told to.
- **How an answer is sent**: its first line, the headers in the order of
  their names and then `Date`, `Content-Length`, `Connection` and
  `Transfer-Encoding`; with its length if it is no longer than 2,048
  bytes and in one piece otherwise; without a body for HEAD; and
  `100 Continue` before a body is read from a caller that asked.

Worked out by hand from the Go code, not asked of the Go program: the ten
coin lists a caller may have at once and the one every two seconds after;
the four lists made at once; the ten seconds between two fresh counts of
the balances made for a caller; the 4,096 heights of races remembered;
and the limits of time on a connection (ten seconds for the lines of a
request, thirty for all of it, two minutes for an answer, two minutes
idle).

Not the same, and why:

- **The date in an answer** is the moment it was given.
- **So many connections are served at once, and one more is hung up
  on** (1,024 unless a node is told otherwise). The Go program has no
  such limit. A connection costs it a few kilobytes and costs the Rust
  program a thread, so without a limit a stranger could tie up far more
  of a Rust node for the same effort. One address may hold 32 of them
  (an IPv6 address is counted under its first 64 bits), and 64 are kept
  for this machine's own callers, who are not held to the 32. A caller
  for whom there is no place is hung up on at once with nothing said.
  (Until the second outside review a caller past the limit waited to be
  let in, and while it waited nobody else was let in either: one caller
  holding 1,024 idle connections locked everyone out, the owner's own
  wallet too.)
- **So many pages of blocks are held at once** (`/blocks/batch`: 32 in
  all, 4 for one address, this machine's own callers not held to the
  4). The Rust program makes a page whole, up to four megabytes, and
  holds it until its caller has taken it, which may be two minutes; the
  Go program writes a page out as it makes it and holds none. Past the
  limit a caller is told 429 (its address holds four) or 503 (all are
  taken), as JSON, in the form of the refusals of `/utxos`. A node that
  is catching up takes any answer but the page as no answer from that
  source. The Go program never gives these two answers on this page.
- **The lines before a body are counted from the first byte of the
  request.** The Go library counts what it reads from the connection
  while it reads them, so a second request that was already read off the
  connection with the first may be a little longer than 69,632 bytes
  there. Nobody sends such a request.
- **After every refusal the server waits up to half a second for the
  caller to hang up**, and only then hangs up. The Go library does so
  only after a request that was too large. A caller that is refused
  while it is still sending is therefore more likely to read why. No
  byte that is sent differs.
- **An answer is handed to the system 64 KiB at a time**, so that the
  time allowed for it is looked at again between the pieces.
- **The allowances of coin lists are kept in a table of their own**,
  with room for 16,384 callers. The Go program keeps them in the same
  table as the allowances of messages between nodes, with room for
  16,384 in all.
- **How long a caller's allowance has had to fill again** is measured by
  the node's clock, which a test can set.
- **Where the program's own folder is** cannot be hidden from the Rust
  program in a test, so "the explorer page is nowhere and the folder is
  not known" is not tried.
- **Two coins of one amount from one transfer, in a list of more than
  twelve coins.** Both programs list an address's coins largest first
  and, of two of one amount, by the name of their transfer. Two outputs
  of one transfer that pay one address the same amount are left to the
  sort itself. The Rust sort always keeps them in the order they were
  read in; Go's keeps it for up to twelve coins and promises nothing
  beyond. A wallet that spends both then names them in another order,
  which gives its transfer another name and changes nothing else
  (follow-up 10 in `PORTING.md`).
- **Not there yet**: the pages of a node that runs a pool, and the
  miner's address on the small page of a node that mines (the page is
  there; nothing sets the address yet).

## How Bitcoin's headers are followed must match

A network that is to start from a Bitcoin block of a named height waits
until Bitcoin reaches that height, and every node must then take the same
block for it. A node works the height of a header out for itself, by
following Bitcoin's headers from one that is fixed in the program. Two
nodes that followed them differently could start two networks.

The same as the Go program, answer for answer:

- **Which starting block is taken**, and the words one is refused with.
- **Which headers are taken**: each must name the one before it, state
  the target Bitcoin's rules give at its height, carry the work it
  states, be dated later than the middle one of the eleven before it,
  and not be dated more than two hours ahead of the node's clock. The
  words a header is refused with are the Go program's.
- **What becomes of a run of headers**: those that belong elsewhere at
  its beginning are passed over, those held already are not looked at
  again, checking stops at the first that fails and the ones before it
  are used, and one header of the wrong length refuses the whole run.
- **Which of two branches is kept**: the one with more work from where
  they part, and the one held if they have the same.
- **Which blocks are named when more are asked for**: the newest ten, and
  then every second, fourth, eighth and so on back to the starting
  block.

Not the same, and why:

- **The moment is handed in**, and so are Bitcoin's figures (2,016
  blocks, two weeks, the easiest target), which the Go program keeps in
  variables that its tests change.

Asking computers on the Bitcoin network and block explorers for the
headers, and waiting for the block a network starts from, are the next
section.

## How Bitcoin's headers are fetched, and the wait for the anchor, must match

Following Bitcoin's headers needs the headers. A node asks computers on
the Bitcoin network for them, and public block explorers when those bring
nothing new. None of them is believed: what they send goes through the
checks of the section before. So a difference here cannot make a node take
a wrong block. It can make one node wait where another starts, and a
network is meant to start on every node within seconds.

The same as the Go program, answer for answer:

- **What is said to a computer on the Bitcoin network**, byte for byte
  but for the moment and the dice in the greeting: the greeting, its
  acknowledgement, the question for headers with the blocks it names, and
  the answer to a ping.
- **What is made of what comes back**: a message with another network's
  mark, one larger than a megabyte, or one whose sum does not fit is the
  end of that computer. The greeting must be done within twenty
  messages, and the headers must come within fifty. A reply of more than
  2,000 headers, or of fewer bytes than its count needs, cannot be read.
- **A follower's round**: three connections are kept, and twice as many
  addresses are tried as are missing. The names are looked up at most
  once a minute. A computer whose headers fail a check is not asked
  again. The explorers are asked only when the Bitcoin network brought
  nothing new, a page of ten blocks at a time, at most sixty pages in a
  round, and one page lower once when a page does not join what the node
  holds. Who is said to have been reached is the same in every case tried.
- **How a text from an explorer is read**: blank space at both ends is
  taken off as Go takes it off, a height is a whole number as Go reads
  one, a page of blocks is read with the Go reader's habits (see
  "What must be the same to the last character"), and a block whose
  hashes cannot be read is left out without spoiling the page.
- **One block asked of several explorers**: a header is taken when two
  give it and no other header has two, and as soon as the explorers still
  to answer could not change that.
- **Settling the anchor before a node starts**: the header released with
  the program, then `--genesis-anchor`, then the anchor file, and the
  words each refusal is given in.
- **The wait**: what a waiting node tells its owner, word for word, and
  when; when it starts; what it writes into the anchor file; that a node
  which has itself seen Bitcoin short of the height takes only a block
  dated within three hours of its clock; and when it looks often.
- **The watch afterwards**: an anchor is settled six blocks deep, and the
  words a node warns in when Bitcoin has replaced the block it started
  from, or when seeds hold another first block.

Not the same, and why:

- **What the Go program keeps in variables is handed in**: where
  computers are found, which explorers there are and how one is asked,
  Bitcoin's figures and starting block, the clock, the folder of the
  anchor file, and how long each thing is waited for.
- **What the owner is told is handed to the caller** and not printed. The
  time of day the Go program writes before some lines is the caller's to
  write.
- **Blocks of one height in one page.** The Go program sorts a page by
  height in a way that does not promise to keep blocks of one height in
  the order they came, once a page holds more than twelve blocks. The
  Rust code keeps them in the order they came. No honest explorer sends
  two blocks of one height in a page, and whichever comes first, both are
  checked like any other header.
- **The order by dice.** Which explorers are asked first, and which
  three computers are kept when more answer, is by chance in both
  programs.
- **The real fetch from an explorer** is not the Go library's. Both ask
  over `https://` and hold the explorer's certificate to the list of
  authorities the system keeps; neither asks whether a certificate has
  been withdrawn. Both read `HTTP_PROXY`, `HTTPS_PROXY` and `NO_PROXY`
  by the same rule (608 answers of Go's own client, none differing), a
  SOCKS proxy included, and neither asks this machine through a proxy.
  Both follow an answer that sends them elsewhere nine times and no
  further. Where they differ: the Rust program names itself otherwise to
  the explorer, does not ask for a compressed answer, speaks HTTP/1.1
  where Go may speak HTTP/2, takes no answer at all when a proxy is named
  that it cannot use, and on Windows holds a certificate to the system's
  list with its own check, where Go asks Windows to check it. A plain
  `http://` address is asked through a web proxy by a tunnel where Go
  asks the proxy for the page; no explorer is such an address.
- **Looking the names up**: the Go program gives each name five seconds;
  the Rust code gives all of them five seconds together. They are looked
  up at the same moment, so it comes to the same. One thing does not: a
  look-up that is never answered is not stopped when its time is over,
  and stays behind until the system gives up on it.
- **A network's name in capitals** in the first lines a waiting node
  shows is made with Rust's own table of letters. The names are the
  program's own and are plain letters.

## What a miner decides must match

None of this is a rule of the chain: a block built another way is as good
if it keeps the rules. But a miner that dates its blocks otherwise, or
holds back at other moments, does not earn what the Go miner earns on the
same machine, and the choices were made on purpose (one closes a way of
taking about one part in a hundred more than one's share). So the Rust
miner chooses as the Go miner does.

The same as the Go program, answer for answer:

- **What a block holds**: the reward transaction first, with the name
  the Go program gives it, then the waiting transfers a miner is given.
  The reward pays the new coins, the vault's payout and all the fees to
  the miner, or as a pool divides them; an amount too small to be a coin
  is not paid at all.
- **The date a miner gives its block**: its clock, or a second after the
  block before; and the moment a halving for a late block begins, when
  dating the block ahead by no more than a miner will go reaches that
  moment and the true time does not.
- **When a miner waits for its clock**: when its block would be dated
  more than 110 seconds ahead.
- **When a miner holds back**, and the words the owner is told it in:
  never in the first twenty blocks of a chain; behind a node that says
  it is ahead, for two minutes at one height and no longer; with nobody
  answering, for two minutes.
- **What a miner shows of itself** in its window: mining, catching up
  with how far it has got, or waiting and why.
- **The worker**: each worker's nonces begin a hundred million apart; a
  block is given up when the newest block changes, which is looked at at
  every hash under SHA-256 and at every fourth under RandomX; a block is
  rebuilt after a hundred thousand tries, and under RandomX after ten
  seconds; and of several workers that find a block at one height, one
  stores it.

Not the same, and why:

- **Asking the other nodes how far they are is handed in.** The Go
  program asks the seeds over the network from inside the check.
- **A worker can be told to stop.** The Go program's run until it ends.
- ~~A worker is not tied to one processor thread.~~ It is since 11
  December 2026, as in the Go program (`RandomX::settle_worker`;
  `CVN_NO_PINNING` turns it off).
- **The RandomX engine is handed in.** The checking engine of
  `cvn-randomx` is right and slow: a miner that is to earn anything needs
  the fast form, which a miner's engine has since 10 and 11 December
  2026 (the whole dataset, and on x86-64 programs made into the
  processor's own code as in the Go engine).
- **No place in the memory a miner's programs are run in can be both
  written and run** (11 December 2026). The Go engine's can. The memory
  is seen at two places, one to write at and one to run at; where a
  system will not give that, it is changed over around every program,
  which costs about a fifth of the hashes with every thread of a large
  machine mining (`PORTING.md`, "Made faster", step 4).
- **The processor's setting for floats is put back after every program**
  a miner runs as machine code. The Go engine leaves it changed until
  the hash is done.
- **`CVN_NO_JIT`** (any value) has the miner carry its programs out one
  instruction at a time, and since 13 December 2026 has the node work
  out a download's proofs the plain way too (number 164). The Go program
  has no such setting. A machine
  that gives no memory to run programs in is told so in one line, which
  the Go program does not have: "⚙️ [RANDOMX] This machine gave no memory to run mining programs in as its processor's own code, so the miner carries them out an instruction at a time, which is several times slower. The node itself is not affected."
- **The built-in miner was to stay the slow, safe one, and did not.**
  Nikola's decision of 6 December 2026 kept it without `unsafe` code
  and without machine code; at his word on 10 and 11 December it was
  given both (`PORTING.md`, follow-up 31 and "Made faster"). On his
  machine it now does about 15,400 hashes a second with 32 threads,
  where the Go program's own miner does about 13,800. What a node
  checks blocks with is as it was.
- **On Linux this is built and tested, and nobody has mined with it.**
  GitHub's x86-64 Ubuntu machine builds a miner's fast form and passes
  every test since 11 December 2026 (commit `2895026`); no speed was
  measured there and no node was run mining (`PORTING.md`, "Linux,
  since 11 December 2026").
- **A worker whose node cannot read its own chain file waits.** The Go
  worker goes on with whatever difficulty it comes to, and its block is
  refused when it is checked.
- **What the Go program prints is handed to the caller.** The line for
  the miner's window names the speed of mining, which is the window's
  to add.

## What the work server says must match

Mining software made by others talks to a node through the work server.
It is written to the Go server's habits, so a Rust node must answer as
the Go node does, or that software will not work with it.

The same as the Go program, answer for answer:

- **Every line the server sends**: the answer to a login, to a request
  for work, to a nonce and to a keep-alive, work pushed without being
  asked, and each refusal in the Go program's words. The names in each
  answer come in the order of the alphabet, as Go writes them.
- **A request's number is sent back as it came**, without blank space,
  and with the characters a web page could misread written as escapes.
- **What ends a connection**: a line that is no JSON or is too long (more
  than 16,383 bytes), a method that is not a text, a login that names no
  address, a nonce before a login, no login within thirty seconds,
  nothing said for ten minutes, and thirty nonces without the work.
- **The numbers of jobs and of sessions**, which come from one counter.
- **When work is built afresh**: at a login, when asked and the last was
  built a second or more ago, when the newest block changes, and every
  fifteen seconds. Eight jobs are remembered for a miner.
- **The limits** for miners that are not on the node's own machine: 32
  connections from one address and 2,000 in all, and an address refused
  for ten minutes after a hundred answers without the work in ten
  minutes.

Not the same, and why:

- **What a pool adds is not there yet.**
- **The words of the system when the port cannot be opened** are Rust's
  where the Go program shows Go's.
- **Listening on `::`, on an empty host or on a name** follows the system
  and not Go's library: on Windows `--mining-listen ::` takes callers
  over IPv6 only, where the Go node takes IPv4 callers too; an empty
  host is not "every address"; and a name may be taken to its IPv6
  address first. `0.0.0.0` and an address written out are the same in
  both.
- **The zone of an address good on one link only** is written as the
  link's number where the Go program writes its name. It is only the
  name the limits keep for such an address. (Since 5 December 2026, number
  32, the Rust work server keeps no zone: a link-local address is counted
  whole and every other IPv6 address by its first 64 bits.)
- **What the owner is told is handed to the caller.**

## What a node makes of what another node sends must match

A block or a transfer that another node sends has passed networking's
first look. What the node then does with it decides which block every
node ends up on when two are found at once, and who is shut out for what
they sent.

The same as the Go program, answer for answer:

- **A block on the newest block** is checked in full and stored. Its
  sender has a good record for a day if it was placed, and is refused if
  the block breaks a rule; a block dated ahead of this node's clock, or
  one this node could not check because of its own file, is held against
  nobody. A seed, or a node the owner named, is never refused: the owner
  is told instead.
- **A rival of the newest block**, at the same height on the same parent.
  More work wins, then the lower identifier. One that loses is dropped
  and the height counted as a race. One that wins is checked in full and
  stored in the newest block's place, the height is counted, and the
  owner is told of the switch.
- **A block that fits nowhere**: at the newest height on another parent,
  one above the newest on another parent, or two or more above. A pass is
  asked for, at most once in thirty seconds. A block below the newest,
  the newest block itself, and a block at height nought or below are
  left alone.
- **While a pass is changing the chain** nothing is placed. The block is
  noted as missed, and the pass that follows fetches it.
- **A block that overtook its parent** is kept, if the parent was asked
  for a moment ago: two for one parent and 64 in all, for at most eight
  seconds from when the parent was asked for, and placed in the ordinary
  way when the parent is held or the wait is over.
- **Whether a block carries bad work**, which networking asks before it
  lets a block in: only for a block on the newest block or beside it,
  only when the difficulty asked of it can be said for certain, and never
  while the chain is being changed. A proof that could not be checked is
  not a false proof.
- **A transfer** is checked in full. One that is taken is passed on. One
  that is refused is held against its sender only if it is not sound in
  itself; "already known" is held against nobody.
- **A block that was stored is passed on** by the store, unless the chain
  is being changed or the block holds no transaction.
- **The sentences** the owner is told of a race, of a switch, and of a
  block that was asked for after an announcement.

Not the same, and why:

- **The lines the Go program prints when the rules refuse a block**
  ("CONSENSUS REJECTION") are not said by the Rust code. What is printed
  may differ.
- **A machine that will not start one more thread.** The Rust code then
  does the work at once on the thread that asked, which the Go program
  never has to: the wait for a parent then holds that thread for up to
  eight seconds.
- **On networks where relief is not inherited**, the Go program remembers
  difficulties it has worked out and the Rust code works them out afresh
  (see the row of `heartbeat_difficulty.go` in `PORTING.md`). On a node
  whose file has lost a block in a run of late blocks the Go program can
  therefore still say a proof is false where the Rust code holds nothing
  against anyone.

## What the wallet makes of a key must match

A key written as words by one program must be read back by the other, and
what one wallet takes as a key the other must take.

The same as the Go program, answer for answer:

- **A key as 24 words and the words as a key**, with the word list and
  the check of Bitcoin's BIP39; capitals and extra blank space do not
  matter; and the words each refusal is given in.
- **A key written short**, with an odd number of digits, in capitals or
  with blank space round it.
- **What a person may type** where a wallet asks for a key: the words,
  the key, or the password of a saved key; with a key saved, anything
  but the words is tried as the password first, and only a text of 56
  to 64 hex digits is then taken as a key.
- **A key at or above the order of the curve** has the public key of the
  number it leaves when divided by the order. (It cannot sign.)
- **The file of a saved key**: its fields, how it is written to the
  byte, and what is refused before the lock is tried (another method,
  rounds below 1 or above fifty million, hex that is no hex, a nonce
  that is not twelve bytes).
- **A password or a key typed in bytes that are no text** (a terminal
  that does not write UTF-8, or a pipe). The Go wallet takes the bytes
  as they were typed and takes blank space off both ends by its own
  rule, which leaves a byte that is no text where it stands. The Rust
  wallet does the same, byte for byte, so a key saved by one under such
  a password is opened by the other, and two such passwords that differ
  in one byte are two passwords in both. Found by a reviewer on 5
  December 2026, when the Rust wallet still read what was typed as text
  and made every such byte the same character.

Not the same, and why:

- **A lock that cannot be made at all.** The Go program then says what
  Go's library says. The Rust code says "the key could not be locked"
  when saving and "that is not the password" when opening, since a lock
  answers only yes or no. In the Go program this happens only where Go's
  library is set to refuse the lock outright (`GODEBUG=fips140=only`),
  which the Rust lock has no like of. Found by a reviewer.

- **More than one saved key.** Added on 6 December 2026, on Nikola's
  word: a person who mined to more than one address may save the key of
  each, and may still type a key or its words as before. In the Go
  program `wallet_key.json` holds one key, and a key saved where one is
  saved already takes its place. In the Rust program:
  - A key saved for an address that has none in the file is added, and
    the keys already there stay. A key saved for an address that has one
    takes that one's place and no other.
  - The first key is written as the Go program writes it. The others
    follow in a list named `more_keys`, each with the fields of the
    first but `about`, and each locked by itself: its own salt, its own
    nonce, its own password, and its own address bound into the lock. A
    file of one key is the Go program's file to the byte.
  - A password typed where a wallet asks for a key is tried on each
    saved key in the order of the file, and the first it opens is the
    key meant. So that a password stands for one key, a password that
    already opens the key of another address is refused when a key is
    saved under it.
  - The file is read for sixteen keys at most and written with no more,
    since a wrong password is tried on every one of them. Of a list
    that goes on, nothing past the sixteenth is kept while it is read.
  - A password is tried on the keys in the order of the file for as
    long as the rounds they ask for come to no more in all than one key
    may ask for, 50,000,000 (`SavedKey::tried`). A file of many keys
    then keeps the wallet no busier than a file of one can, in the Go
    program as here. Sixteen keys as the program saves them ask for
    9,600,000. A key past that sum is not tried and does not open, and
    stays in the file.
  - A key saved for an address takes the place of every entry the file
    holds for it. The program writes one; a file written by hand may
    hold two, and the older password then no longer opens the key.
  - `KeyFile::save` takes the password without the blank space at its
    ends, as it is tried where it is typed. The menu always gave it so
    (Go: `readSecretLine`); a caller that did not would have saved a
    key its own password could not open.
  - With several saved, the menu lists their addresses, and removing
    asks which, by its number, or `all`. With none or one saved every
    line of the menu is the Go program's: of the 351 scripts of the Go
    menu one differs, the one that saves a key where a key of another
    address is saved, and `menu_answers.rs` names it.
  What follows while both programs are used in one folder: the Go
  program reads the first key of such a file and passes over the list
  (its reader passes over a field it does not know; this is from how
  Go's reader is written, and was not run), and when the Go wallet saves
  or removes a key it writes the file with one key or deletes it, so the
  others are gone from the computer. They are not lost: the file is no
  backup, and the words on paper bring each back. Kept as it was: a key
  is not checked against the address written beside it when it is
  opened, in either program; and nothing stops two wallets in one folder
  saving at the same moment, when the later write stands. (How the file
  is written, and a file that cannot be read, are number 125.)
  The window has no screen for saving or removing a key, as before; its
  box for a key takes the password of any saved key.

The lock itself (PBKDF2 with SHA-256, then AES-256 in GCM) is the same to
the byte: 31 locks and 51 openings of the Go program's own lock are in
`lock.json`, and the Rust lock gives and opens the same. So a Rust wallet
opens a key the Go wallet saved, and the other way round.
- **A code that stands for no character**, inside a word that is
  refused, is shown as it is where Go writes an escape.

## What the text wallet says and does must match

The text wallet (`--wallet`) is a menu in a terminal. A person who has used
the Go program's must find the same questions in the same order, and the
same sentences, in the Rust program's; and the two must ask a node for the
same things and hand it the same transfers.

The same as the Go program, answer for answer:

- **The menu, question for question**: every line printed, every question
  put to a node in its order, the transfer handed in (its coins, its
  outputs, its fee and its identifier for the moment it was signed), and
  the files left in the folder, through 351 scripts of what a person types
  (`wallet_menu.json`). They go through every choice of the menu: a
  balance, sending, a gift by amount and by share, combining, renewing, a
  renewal sent again, a new wallet, the recovery words, and a key saved
  and removed; with a node that answers, one that refuses, one that
  answers nonsense, and none at all. Eight of them type bytes that are
  no text, as a key, as a password and as an address.
- **What may be typed as a gift** and what it comes to, the sentence shown
  before a gift is sent, and the transfer with a gift that is built from
  given coins (`wallet.json`).
- **Which coins are combined and which renewed**, in what groups and in
  what order; the soonest date among coins; how a number of blocks is told
  to a person; and what a wallet says of its coins' seven-year dates.
- **The wallet's notes of renewals** (`wallet_renewals.json`): what is
  written and what is read back, when a renewal is said not to have gone
  through (three days), when a note is dropped (thirty days), and the fee
  proposed for a second try. A note the Go wallet wrote is read by the
  Rust wallet, and the other way round.
- **Which nodes are asked**: the node on this machine first, at its usual
  port and at the one it falls back to, then the seeds. The first that
  answers is believed, and a transfer goes to the node that listed the
  coins.
- **How much of an answer is read**: 4 MiB of a page, 32 MiB or 250,000
  items of a list of coins, 2,048 bytes of a refusal.
- **Typing that is not shown**: a key or a password is asked for with the
  terminal's echo switched off, on Windows through the console's mode and
  elsewhere through `stty`, and put back afterwards. Where what is typed
  does not come from a terminal, nothing is switched.
- **A proxy named in the environment** is used for the seeds and never
  for the node on this machine, by the rule of Go's web client
  (`proxy.json`).
- **What a web proxy is asked.** A seed's address is a plain one
  (`http://host:port`), and of a web proxy Go's client asks such a page
  outright, with the whole address in the first line, and not for a
  tunnel. The Rust wallet does the same: the first line, `Host`, the
  name and password for the proxy and for the node, a transfer handed in
  with its type and its length, an answer in pieces, one that is too
  short or too long, word that the answer is coming, and a page that is
  elsewhere, followed nine times and no further, each new address worked
  out as Go works it out (`wallet_proxy.json`: 37 cases, 61 requests).
  Until 5 December 2026 the Rust wallet asked for a tunnel, which the
  web library does for every address; a reviewer found it. Many proxies
  give a tunnel to port 443 alone, and behind one of those the Rust
  wallet would have reached no seed where the Go wallet reaches them
  all. A SOCKS proxy, and a proxy that is itself reached over TLS, are
  left to the web library in the Rust wallet.
- **An address typed for a balance that holds a `#`** is asked for as far
  as the `#`, and one with a control character before any `#` is not
  asked for at all, as Go's library decides.

Not the same, and why:

- **How the wallet names itself to a web proxy, and three more things in
  that request.** Go's client names itself `Go-http-client/1.1`, asks for
  a compressed answer, says which page sent it on, and keeps a
  connection for the next question. The Rust wallet names itself as its
  web library does in every other request, asks for no compressed
  answer, does not say which page sent it on, and uses a connection
  once. A node answers both the same.
- **A height no whole number of 64 bits can hold**, from a node that
  lies about its height. The Rust wallet makes of it what the Go wallet
  makes on the processors of Intel's kind (the lowest number); a Go
  wallet built for ARM makes the highest. It shows in one line of the
  menu.

- **The end of what is typed** (number 110 under "Odd things"): the Rust
  wallet closes, and stays so on Nikola's word of 6 December 2026.
- **A point alone as an amount** (number 9): the Rust wallet says it is no
  number.
- **An address typed with a letter outside ASCII, a `"`, a `<` or a `>`**,
  when the wallet asks for the coins of that address. The Go program sends
  those bytes as they are. The Rust program's web library sends no such
  web address, so they are sent as escapes (`%C3%A9`), which a node reads
  as the same bytes. No address of the network has such a character, and
  a node answers both the same. An address with a space is not asked for
  by the Rust wallet at all; the Go wallet asks, and every node refuses
  a first line with a space too many.
- **A node that answers a transfer handed in by pointing elsewhere** (a
  redirect). Go's web client goes there, and for most kinds of redirect it
  asks for a page there without handing the transfer in again; a page
  that comes back with status 200 is then taken for acceptance. The Rust
  wallet does not go: the redirect is the answer, and it is no acceptance.
  No node sends one.
- **Words of the system or of the web library inside a sentence**, for
  example after "could not reach the node: ". Each program says what its
  own library says.
- **A signature** is the fixed kind in the Rust wallet (RFC 6979) and
  differs every time in the Go wallet. Every node takes both.
- **The day a renewal was sent**, in the sentence that says it has not
  gone through. The Go wallet tells it by the machine's own time, the
  Rust wallet in UTC, as it tells every time of day (follow-up 18 in
  `PORTING.md`). The count of days is the same in both.
- **A settings file that holds a setting that is not a text** (numbers 97
  and 111, both mended). The Go wallet reads none of such a file: its
  menu says the machine has no address, and the address of a new wallet
  is offered as on a machine that has none. The Rust wallet reads the
  address as the node reads it, shows it, and asks whether to replace
  it. Once a new address is saved both show the new one; the Go program
  has dropped the setting that is no text by then, and the Rust program
  has kept it. Three scripts of the menu start with such a file, and
  four of their lines are expected the Rust way.

## What the wallet in a window says and does must match

The Go program's wallet in a window is the Go program built another way
(the build tag `desktop`, with Wails): a screen written in Svelte, and
seven calls the screen makes of the program (`app.go`). The Rust one is a
program of its own, `cvn_wallet`, in the folder `wallet-window`, built
with Tauri. The screen is the Go program's screen with one line changed,
the line that says where the seven calls go. What answers them is
`window.rs` of the crate `cvn-wallet`, which uses what the text wallet
uses to choose coins, build a transfer, sign it and hand it in.

A person who has used the Go window must find the same screen and the
same sentences, and the two must ask a node for the same things and hand
it the same transfers.

The same as the Go program, answer for answer:

- **The seven calls, answer for answer**: what each call gives back, how
  many questions the nodes had been put when it ended, every question in
  its order, the transfer handed in (its coins, its outputs, its fee and
  its identifier for the moment it was signed), and the files left in
  the folder, through 232 scripts of 426 calls (`wallet_window.json`).
  They go through the newest block, a balance, sending, a gift by amount
  and by share, the figures shown before a gift, combining, renewing, a
  renewal sent again, and every mode a renewal is asked with; with a node
  that answers, one that refuses, one that answers nonsense, and none at
  all.
- **The word an answer begins with**, which the screen reads: `SUCCESS: `,
  `REJECTED: `, `GIFT: `, `NOT THROUGH: ` and `NOTHING DUE: `.
- **The order of refusals**: the amount, then the fee, then the
  recipient, then the gift, then the key. Whatever is wrong first is
  what is said, and a call that takes a key asks no node before the key
  is read.
- **The newest block and this machine's address**, as one JSON text with
  its names in the order of the alphabet, as Go writes a map. The
  difficulty in it is always 0, and the node counts as caught up when
  the height it tells is above nought.
- **Which address is this machine's**: one given with `--miner-address`,
  then what the node on this machine says on its status page, then the
  settings file.
- **A balance** to the last bit of the number, and nought when no node
  could say.
- **A transfer's name** is shown as its first 19 characters.
- **How a renewal is asked**: plainly (a renewal that has not gone
  through is told first, and nothing is sent), `all`, `again`, and
  anything else, which the screen sends as `skip`.
- **What is read before the window opens**: the network, the seeds and
  the settings file, in that order, with the Go program's lines and its
  refusals, but for the two mends named below (numbers 95 and 96). The
  window has the Go window's title, size and colour.

Not the same, and why:

- **It is a program of its own.** The Go wallet's window is opened by the
  whole Go program built with a tag, so that build also makes a new
  wallet, shows the first block, checks or puts back a backup of the
  chain or of a pool's record, pays out from a pool, measures the
  machine's speed and opens the text wallet when it is started with
  those words, and opens its window otherwise. `cvn_wallet` opens a
  window and does nothing else. Those commands are `cvn_miner`'s.
- **Two things the Go build does before its window opens are not done.**
  It works out the Bitcoin block a network starts from, which a wallet
  does not use, and it refuses a miner's name that is mistyped
  (`--miner`). `cvn_wallet` reads neither.
- **A network named twice, by two different names,** is refused, as
  `cvn_miner` refuses it (number 95, mended). The Go build takes the
  first.
- **Seeds given on a network that has seeds of its own** are said to be
  passed over, in one line more before the window opens, as `cvn_miner`
  says it (number 96, mended). The Go build says nothing.
- **A point alone as a fee** (number 9, mended): the Rust window answers
  that the fee must be a number. The Go window sends with no fee. No
  script types one.
- **The address told with the newest block, where the settings file
  holds a setting that is not a text** (number 111, mended). The Go
  window tells no address, the Rust window the one in the file, as the
  node reads it. One call of one script meets it.
- **When the wallet does not open** (number 113, mended): the Rust
  program shows the lines it said in a small window of the system's own,
  on Windows, and ends when that is closed. The Go program shows
  nothing. Where it is the window itself that cannot be opened, the Go
  program's sentence begins with the date and the time, and the Rust
  program's does not.
- **A fault inside the program while a call is answered.** The Rust
  window goes on, and the screen is told that the call failed, with the
  library's words for it. What the Go window does was not compared. No
  text that can be typed was found to cause one.
- **The day a renewal was sent**, in the sentence that says it has not
  gone through, is told by the machine's own time, as the Go window
  tells it (since 6 December 2026; before, the Rust window told it in
  UTC, and this passage still said so until the second outside review,
  part 4, F-10). The wallet's code takes how far the machine is from UTC
  as a figure, and the scripts try it with several; the program hands it
  the machine's (`machine_east_of_utc` in the window's `machine.rs`).
  One difference is left: the distance from UTC is today's, not that of
  the day told, so for a renewal sent before the clocks changed, within
  an hour of midnight, the day told can be the neighbouring one. The
  text wallet tells the day in UTC in both programs.
- **An asking that comes while the last of its kind is still going**
  (the second outside review, part 4, F-09). The screen asks for the
  newest block and the balance every second and a half and does not wait
  for the last answer. The Rust window begins no second asking of a kind
  beside one that is going, and the screen is told so and keeps the
  figures it has (`ask_if_none_is_going`). What the Go window does with
  such askings was not measured.
- **A key that is no key for the curve** (a number as large as the count
  of the curve's points). Both programs begin "failed to
  compute asymmetric ecdsa mathematical signatures: ". What follows is
  the words of each program's own library.
- **Words of the system or of the web library inside a sentence**, a
  signature that is the fixed kind, and a height no whole number of 64
  bits can hold: as written for the text wallet above.
- **The screen is drawn by another library.** On Windows both use the
  system's web view (WebView2). The Rust window lets its screen load
  nothing but the files built into the program, and ask nothing but the
  program itself; the Go window's settings for that were not compared.
- **A call is answered away from the thread the window is drawn on**, so
  the window does not stand still while several nodes are asked in turn.
  How Wails does it was not compared. The answers are the same.

## How a node is started must match

Before a node runs, the program reads what its owner chose: the command
line, the environment and the settings file `miner_config.json`. What it
makes of them decides which network a machine is on, where its coins are
paid, and whether it mines at all, so a mistake here is as costly as a
mistake in a rule, and a person who moves from one program to the other
must find the same answers to the same commands.

The same as the Go program, answer for answer:

- **The order of the checks, and where each ends the program.** The
  network first; then seeds that cannot be read; a new wallet; the
  network's anchor; a settings file with a mistake in it; a miner that is
  none; showing the network's start; a network that cannot be started; a
  pool told not to mine or to mine at another; `--public` with
  `--private`; the mining address. Each ends the program with the same
  lines on the screen and the same answer to whoever started it.
- **The settings file.** It is read as Go's library reads a text into a
  map: a name is matched as it is written, a later entry of a name
  replaces an earlier one whatever it holds, a setting that is not a text
  is passed over, every text is trimmed, a byte that is no text becomes
  one replacement character. A file with a mistake is refused whole, with
  the line the mistake is on and the library's own sentence. That
  sentence is the one Go 1.27 writes (number 103 below).
- **The mining address.** `CVN_MINER_ADDRESS`, then `--miner-address`,
  then the settings file. An address written the older way, without its
  check, is completed only if the program itself saved it and the mark
  beside it still names it; one that was typed is refused.
- **Which miner, whether to mine, private or public, the seeds, the
  backups' figures**, each by the Go program's own order of places to
  look and its own spellings.
- **A network's ports and file names**, and the three settings the
  development network reads from the environment.
- **Joining a network that is running.** A node that mines asks the
  machines it was told of for their first block before it does anything
  else. One with this node's first block: it carries on. Some answer and
  none has it: the program ends and says so. None answers and the node
  has no blocks: it waits, ten seconds between rounds, and says so once.
  None answers and it has blocks: it carries on. If the named machines
  are all silent, any other node that holds this node's first block is
  enough to carry on.
- **The window**: every figure, every line, the colours, how many lines
  of the list fit, the line every tenth round, and with nobody watching
  one line every seventy-five rounds.
- **Where a line goes**: the screen, the log with the date and time
  before it, or the log and the window's list.

- **A pool's address.** What is given with `--pool-mine`, or under
  `mine_at_pool` in the settings file, is read as the Go program reads
  it, before anything is done with it: blank space round it and
  `stratum+tcp://`, `stratum://` or `tcp://` before it are taken off; a
  port is a number from 1 to 65535 written the plain way; an IPv6 number
  may stand in brackets; and a host is a number, or a name of letters,
  digits and hyphens in parts separated by dots. What is none of that is
  refused with the Go program's sentence. (Since 5 December 2026, number
  107, a host that looks like an IPv4 number and is none is refused too.) (Mining at the pool is not
  ported: an address that is one is told so in the next sentence.)
- **Where a node listens.** At the address its network names, or, when
  the network names none, which is so on every published network, at
  every address of the machine, IPv4 and IPv6 alike, as Go's library
  reads `:18080`. The pages and the work server are opened the same way.
  A port that is taken is told in the form Go's library gives, `listen
  tcp :18080: bind:` and then the system's own sentence.
- **A fault in the program ends the program**, with 2, whichever part of
  it the fault happened in. A node is never left half running. The one
  exception is the Go library's own: a fault while one page is served
  ends that connection and nothing else.
- **Whether somebody is watching** was decided as the Go program decides
  it (number 106 below), and **the processors it mines with** were counted
  as Go counts them (number 108). Both are mended in the Rust program
  since 5 December 2026 and differ from the Go program on purpose.
- **The window's beat.** It is drawn every four seconds by the clock,
  however long a drawing takes. After a drawing that overran, the next
  follows at once, and those missed beyond that one are let go.
- **The memory of RandomX keys.** No more than two keys' memory is held
  at any moment, counting one that is being made ahead for the key about
  to come into use; and only one is made ahead at a time.

What the Rust program does not do yet is under "Changed on purpose" in
`PORTING.md`: nothing is refused as "not ported" any more, the time
shown is UTC, and the height of the terminal is not known.

## Two rules a network switches on at a height

Two of the odd things mended on 5 December 2026 are mended behind a height.
A network's settings (`crates\cvn-core\src\network.rs`) hold two heights,
`plain_sizes_from` and `published_randomx_from`. Both are `None` on every
published network, and a test holds that. So until a network names one,
the Rust program judges every block as the Go program does.

**Since 12 December 2026 the development network names height 1 for all
three** (`Network::devnet`; release candidate 16). On Nikola's word it was
begun afresh from a new first block, at Bitcoin block 979721, with Rust
nodes alone, so every block it has follows the three rules and no Go node
can follow it. The CVN Testnet, which has not started, names block 1 for the first of
them, a size written plainly (14 December 2026, with shared addresses:
row 174), and since 15 December 2026 block 1 for the other two and for
the root as well (row 176). The development network as the Go program ran
it is `Network::devnet_as_go` (by name, `Network::named_as_go`): the
answer files and the blocks copied from the old chain are held to that,
and no node is started on it.

They are behind a height because each changes which blocks are taken. If
one node took a block that another refused, the network would part. So
every node of a network, Go nodes included, must change at the same
height. The Go program has neither rule yet. Before any network names a
height, the Go program must have the same rule from the same height.

- **`plain_sizes_from`: numbers 6, 46 and 47.** The reader notes when a
  transfer's size came written as anything but `0`: `-0`, `0.0`, `1e-400`,
  `null`, or a number thousands of digits long. From the height, a block
  that carries such a transfer is refused; a transfer that waits is
  refused for the next block's height; and a miner leaves one out of a
  block. Until the height, such a size still counts as nought. A node
  writes every one of those forms back as `0` but `-0`, which it writes as
  `-0`; so a transfer let in to wait below the height loses its note unless
  its size is `-0`, and a block this node makes carries it plain.
- **`published_randomx_from`: numbers 25, 26, 44, 45 and the divisor of
  nought.** Published RandomX's way of making the programs a key is turned
  into is written beside the Go program's (`Maker::Published` in
  `crates\cvn-randomx\src\superscalar.rs`). From the height, a block's
  proof is worked out that way. For the key number 25 names it gives
  published RandomX's own hashes, taken from the second outside review's
  run of published RandomX: `83cf7e10...` for the input `abc` and
  `84c67c7f...` for the empty input, with the published settings.
  Published RandomX draws a divisor again for nought, so the divisor of
  nought that stops the Go program dead cannot happen that way. Numbers
  26, 44 and 45 are written from published RandomX's source. No key is
  known that reaches them, so no hash tests them.

Until a network names a height, a Rust node and a Go node judge every block
alike. Naming a height is Nikola's to decide (follow-up 21 in `PORTING.md`).
He decided it for the development network on 12 December 2026 (the note
above); on that network both rules are on from height 1.

## A rule of the Rust program's own: the root of a block's transactions

Added on 6 December 2026, on Nikola's word: "add a merkle root to the
block. so that we can have a future SPV". It is not a mend of anything the
Go program does. It is a new rule, the first the Rust program has that the
Go program was never meant to have had, and it is behind a height like the
two above: `transactions_root_from` in a network's settings, `None` on
every published network, with a test that holds that. Until a network
names a height, every block has the identifier the Go program gives it.
Since 12 December 2026 the development network names height 1 (the note
under "Two rules a network switches on at a height"), so from its first
mined block its identifiers are not the Go program's.

**What the Go program does.** A block's identifier is the hash of its
header, and the header holds one digest of the block's transactions
(`BlockTransactionsDigest` in `tx_rules.go`): the hash of
`CVN_BLOCK_TXS_V2|` and then every transaction's content digest, each
followed by `-`. So the identifier already covers every transaction in
full. What it does not allow is a short proof. To check that one
transaction is in a block, a program that does not hold the block must be
given the content digest of every transaction in it: up to 500 of them (a
block holds no more, its reward among them), 32,000 characters.

**What the rule changes.** From the height, the digest in the header is
made from the root of a tree (`crates\cvn-core\src\transactions_root.rs`):

- A transaction's leaf is the hash of `CVN_TX_LEAF_V1|` and its content
  digest (the same content digest as before: its name, what its sender
  signed, and the signature).
- Two neighbours are hashed into the one above them: the hash of
  `CVN_TX_PAIR_V1|`, the left one, `|` and the right one.
- A list of more than one is split at the largest power of two below its
  length, and its root is the hash above the roots of the two parts. A
  list of one is its own root. This is the tree of RFC 6962.
- The header's digest is the hash of `CVN_BLOCK_TXS_V3|`, the number of
  transactions, `|` and the root.

Every hash is SHA-256 written as 64 lower-case hex digits, and the text
hashed is those digits, as everywhere else in the format. Nothing else
about a block changes: not what it holds, not how it is stored or sent,
not what a transfer's sender signs, not a transaction's name. The first
block keeps its own digest whatever height is named.

With the root, one transaction is shown to be in a block by one hash for
each level of the tree: nine for a full block. `path_to` makes such a
path, `transaction_path` in `block.rs` makes it for a block, and `holds`
checks one against the digest in a header.

**Why this tree and not Bitcoin's.** Bitcoin doubles the last hash of a
row with an odd number, so two different lists have one root
(CVE-2012-2459), and it hashes a leaf and a pair alike, so a pair can be
passed off as a leaf. Here nothing is doubled, a leaf and a pair begin
with different marks, and the count of transactions is under the digest.

**What it is not.** It is not a light client. A wallet that keeps no chain
still needs a way to be sent headers without blocks, the proof of work of
each header checked (RandomX, which takes 256 MB), and a node that answers
with a path. None of that is built, and none of it is a rule. Nor can a
root show that a coin has not been spent since; no tree of transactions
can.

**What must happen before a network names a height.** It changes every
block's identifier from that height on. A node without the rule refuses
every block from there, and a node with it refuses every block made
without it. So every node of the network must have it from the same
height: either the Go program is given the same rule, or the network
names the height only once Rust nodes alone run it. Which, and when, is
Nikola's to decide (follow-up 29 in `PORTING.md`). The explorer
(`E:\cvn_explorer`) does not work out a block's identifier and needs no
change.

**How it was checked.** There are no answers of the Go program to hold
this to. The answers in `crates\cvn-core\tests\transactions_root.rs` were
worked out apart by a script that builds the tree another way, row by row
from the bottom (`tools/root_answers.py`): the
digest for 0 to 9, 500 and 501 transactions (a full block, and one more
than a block may hold), and eight paths, two of them in a full block.
The tests also show every place of every count from 1 to 70 by its path
and by no other place, count, length or hash; refuse a path of a million
hashes, a path one hash longer or shorter than the largest count has
levels, what `holds` is asked given in another order, and a content
digest that is not 64 lower-case hex digits; and run two chains that
differ only in the height, which make the same blocks below it and
refuse each other's blocks from it as breaking a rule. One of those
blocks holds three transactions, so a hash that goes up unpaired is
shown on a chain too.

In the node (`crates\cvn-node\tests\rule_heights.rs`) the built-in
miner mines across the height and the work server hands out and takes
work below it, at it and above it. Every block either makes has the
identifier its height asks for and is found sound by a chain that was
not there when it was made, and at the height a block with the Go
program's identifier is refused as breaking a rule. Each of the two
tests failed when the place it holds was made to ask for the digest of
height 0.

26 faults were put into the three files of `cvn-core` one at a time: 25
were caught by its tests and one did not build. Four reviewers read the
rule on 6 December 2026 (the code, its safety, what fails without a
word, and its Rust); what they found is mended and is in the lines
above. Not done: a reading by an outside reviewer, which a new rule must
have before any network names its height.

## What the public pages promise

The Go project publishes pages that state, as fact, what the program does.
People outside write programs from them. The Rust program must do what the
pages say, or the pages must change with it. A copy of each page that is
held by a test was kept in `vectors\pages`, as it stood in the Go repository
at commit `d8f13c2` (3 December 2026), and copied again when a page changed
there. They were first copied at `4c47f2e`, and copied again the same night
when both pages were mended after two reviewers had read them. On 16
December 2026, the Go repository being archived, both pages were brought
to the top of this repository from its last commit and are this
repository's own; the tests read them there.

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

Each of these is in the answer files, so the Rust program was held to it
until 5 December 2026. The table after the list says which are mended in the
Rust program since.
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
52. A node is taken to understand announcements when the word `announce`
    stands anywhere in what it says it understands: `unannounced` will
    do. The other word, `ask`, must stand alone between commas.
53. When a seed last answered a private node is kept in whole seconds, and
    the ninety seconds of quiet are counted from the start of that
    second. An answer that came late in a second is up to a second older
    in the count than it is, so the seeds can be taken for quiet 89
    seconds and a little after they answered.
54. On a connection a node opened itself, an empty message uses one of the
    address's allowance of messages. On a connection another node opened
    it is passed over before the allowance is looked at.
55. On a connection a node opened itself, a block or a transfer that
    cannot be read counts for nothing against its sender, and a message
    that is not signed ends the connection without a point. On a
    connection another node opened each costs a point.
56. When 200 nodes that other nodes named are noted as ones to call, a
    node named again is not noted afresh, so it stops being one to call
    ten minutes after it was first named, however often it is named.
57. Whether an address is a seed's or a node's its owner named goes by
    the port only when the address is written as a host and a port. Any
    port of a seed's machine written that way is not the seed
    (`198.51.100.7:9999`), but the same port written as a web address is
    (`http://198.51.100.7:9999/x`). No list from another node is read as
    web addresses, so a stranger cannot use it; an owner can.

58. A far end that sends one message signed for the network and then
    nothing counts as a node that connected. When its connection is given
    up after 45 seconds it is not left alone, and is called again within
    ten seconds. So it holds one of a node's eight connections most of
    the time, for the price of one message. The key messages are signed
    with is in the program, so anyone can sign one.
59. Two of a node's tables are never cleared while it runs: the moments
    before which an address is not called again, and the addresses that
    turned out to be the node itself. Each address another node's list
    names that cannot be called adds one entry, up to 200 names in ten
    minutes, for as long as the node runs.
60. A node says that another "subscribed to live block pushes" also when
    256 are held already and this one was not taken, and says it again
    each time that one asks.
61. When a node called up with a large block takes more than a second
    over the start of its answer, the caller sends the whole block and
    goes on reading from the middle of that answer. What it reads then is
    no message, and the call ends.

62. A node that asks another for one block's identifier, and gets no
    answer at all, asks it the older way as well, for the block itself.
    The comment in the Go program says this is for an older node that
    answers "not found". So a node that takes the call and says nothing
    costs four seconds and then thirty, at every height asked.
63. A node remembers a source "for delivering" whenever its chain holds
    more work at the end of a pass than at the start, whoever the blocks
    came from. A source that sent nothing, while a neighbour handed this
    node three blocks, is remembered as having delivered, and for a day
    is asked before nodes that merely connected. (An address's good
    record is kept to blocks that were fetched from it and stored. This
    list is not.)
64. A source whose chain breaks a rule part-way is not set aside in the
    pass that finds it out, if it sent at least one sound block first:
    the chain grew, so it "delivered". It is chosen again at the next
    pass, sends the bad block again, and is set aside then.
65. In a pass, a block that fails the check and carries no identifier,
    at a height where this node holds no block, is passed over as a
    block the node already holds: "no identifier" is taken to equal "no
    block". Nothing comes of it. No later block can be placed, the pass
    ends, and the source is set aside.
66. If a node's records of its own work ran backwards (less work through
    its newest block than through the block it shares with another
    node), any branch would count as proving more, even a branch of no
    blocks. The node would take its own blocks off, find nothing better,
    and put them back. A node writes these records itself, and written
    so they never run backwards.

67. Whether a waiting transfer spends settled coins is decided when it
    arrives and never again. One that arrived a block too early is the
    first to make way in a full table for as long as it waits, though its
    coins have long since settled. A miner asks afresh, and puts it in
    the free lane.
68. When a new transfer is checked, the Go program hands the check a
    list of the coins that waiting transfers are about to spend. It
    leaves out every waiting transfer that shares a coin with the new
    one, so the list can never hold a coin the new transfer spends, and
    refuses nothing. Two transfers that spend one coin are told apart
    before that, by the fee.
69. On a network that does not sweep, transfers that pay the same fee
    are put in a block in the order of their identifiers, not by which
    waited longest. That holds for those that pay nothing too.

70. A coin whose amount is not written as a node writes one (a figure
    below nought, one with a fraction, one in quotes, one past the most
    there can be) is counted as a coin of nought. Its address is then
    "there" for the page of one address's balance, with a balance of
    nought. A record that is no record at all is passed over.
71. The page of one address's balance looks the address up as it is
    written, to the letter. The balances themselves are counted with the
    spaces round an address taken off, and so is the list of an
    address's coins. An address asked about with a space after it is
    "not there", though its coins are listed.
72. The page of one address's balance, and the small page, send
    `Access-Control-Allow-Origin` with nothing after it.
73. A caller that asks for coin lists too often, or while four are being
    made, is sent the refusal as JSON under the label of plain text: the
    Go library's `http.Error` puts its own label in place of the page's.
74. Most pages do not look at how they were asked. `POST /tip` and
    `DELETE /tip` are answered like `GET /tip`.
75. A coin with no address at all is listed on the page of addresses
    under an empty name.

76. Of two branches of Bitcoin's headers the one with more work is kept,
    as in Bitcoin. A branch can hold more work in fewer blocks, and when
    such a branch is taken the height a node has followed Bitcoin to
    goes down. In the answers it goes from 820 to 813.
77. A run of no headers at all is answered as headers that do not
    connect to any block the node has followed.

78. A node that gets Bitcoin's headers from explorers alone does not
    always move over when Bitcoin replaces a block. It asks for the page
    of ten blocks above its newest. If that page does not join what it
    holds, because the explorer is on another branch, it asks once for
    the page that ends at its own height. A branch that is no longer
    than its own is not taken, so nothing changes, and the next round
    goes the same way. In the answers a node at block 846 whose last
    three blocks were replaced stays there while the explorer is 24
    blocks further on. A node within ten blocks of the explorer's newest
    block does move over, and so does any node that reaches a computer
    on the Bitcoin network. This one is for Nikola: a node behind a
    network that blocks Bitcoin's port, which fell ten blocks behind
    while its newest Bitcoin block was replaced, would wait for its
    anchor for ever unless its owner supplies the header.
79. What a waiting node tells its owner once a minute is measured at
    three moments within one look: when the anchor file is read, when a
    block is found unusable, and when the state of the wait is told. The
    minute can run out between them, and a warning about the file then
    misses its turn until the next minute.
80. A computer on the Bitcoin network is read leniently. A greeting sent
    twice is acknowledged twice. The count after each header in a reply
    is not looked at, nor are bytes after the last header. And the count
    of blocks named in a question is written in three bytes whatever its
    size, which would be wrong above 65,535 and is never reached.
81. A height an explorer gives that is too large for 64 bits is taken as
    the largest number there is when one block is asked of several
    explorers, and is no answer at all in a follower's round. It is so
    even with other bytes after the digits: Go's reader stops where the
    number grows too large and does not look further. A waiting node
    then says Bitcoin has reached the height.

82. Giving back the place of a connection from an address that holds
    none still lowers the count of all connections by one.
83. An address refused for sending answers without the work is counted
    afresh once ten minutes have passed since its count began, and the
    fresh count forgets that it was refused: a refusal that began late
    in those ten minutes ends early.
84. A request for work is answered before a miner has logged in, with
    work that pays the node's own address. A nonce written in capital
    hex is taken as written. And `null` or `{}` in place of a request
    is answered "unknown method".

85. A rival of the newest block that loses by the rule of rivals is
    counted as a race and dropped without being checked in full. If it
    breaks a rule, its sender is not refused for it.
86. A sound block from an address that is refused at the moment is
    placed all the same, and earns the address no good record.
87. A block placed on the newest block is asked to be passed on twice,
    once by the store and once by the placing, and networking does it
    once. A rival that takes the newest block's place is passed on by
    the store alone.
88. What is left for a block that fits nowhere (`ProcessIncomingNetworkBlock`)
    reads the newest block twice and uses the second. While a pass runs
    it drops the block without noting it as missed, where the placing
    before it notes it. Its last lines, which place a block on the newest
    block, are never reached from the placing.
89. If the newest block changes between the placing's look at it and the
    check with the chain held still, the block is dropped: not judged,
    not noted as missed, and no pass is asked for. The same holds for a
    rival whose newest block changed meanwhile.
90. An announced block is marked as arrived, so that nobody else is asked
    for it, before it is known whether it can be placed. The sentence
    about it is said only the first time it comes, and a block kept for
    its parent gets no sentence saying how it ended.
91. "Checking and storing it took" is said of a block that was asked for
    whenever the newest block is that block afterwards, whoever placed
    it.
92. A parent counts as held when the chain is at or above the block's
    height, on whatever branch. And a block kept for its parent is placed
    when its wait is over even if the chain has gone another way.
93. A transfer that is refused has the check of itself made a second
    time, to decide whether its sender is at fault.
94. An address that is refused goes on being counted for what it sends,
    and its points begin again. A seed's transfers that are not sound in
    themselves are counted too, and the owner is told at every ten
    points, with no ten minutes between, where the sentence for a block
    that breaks a rule is said once in a while.

95. `--network` given twice: the first one counts. Of every other option
    that takes a value, the last one counts.
96. `--seeds`, and `CVN_SEEDS`, on a network that has seeds of its own
    are passed over without a word.
97. A setting in `miner_config.json` that is not a text (a number, a
    list, `true`) is passed over without a word. When the program saves a
    mining address it writes the file again from the texts alone, so
    every such setting is gone from the file afterwards, the list of
    nodes under `static_mesh_seeds` among them.
98. A settings file with a mistake in it stops a node from starting, and
    does not stop `--generate-wallet`, which then writes the file afresh
    with the new address alone. What its owner had written is gone.
99. A node listed under `static_mesh_seeds` as blank space is kept as an
    empty entry. A list that holds nothing else still stands in place of
    the seeds.
100. A name in the settings file is matched as it is written: `"Miner"`
    is not `"miner"`. (In a message between nodes a name is matched
    without regard to capitals.)
101. A second node started in a folder whose chain file a running node
    holds waits, without a word, for as long as the first one runs.
102. On Windows the Go program makes a call at its start that is meant to
    switch colours on in the console, and names the wrong handle (11
    where -11 is meant), so the call does nothing. Colours show where
    the terminal shows them anyway. The Rust program makes no such call.
103. What the program says in brackets of a settings file with a mistake
    ("what the program said: ...") is the sentence of Go's own library,
    and that differs from one release of Go to another: Go 1.27 writes
    "in string" and "invalid escape sequence" where earlier releases
    wrote "in string literal" and "in string escape code". The Rust
    program says what Go 1.27 says, the release the Go program is built
    with here.
104. When several of the machines a node was told of hold another first
    block, the one shown to the owner is whichever answered last. In the
    Rust program it is the last of them in the order they were asked.
105. On Windows the Go program clears the screen once before its window
    is first drawn, in a way that clears nothing: the command it runs
    for that is given no place to write to, so what it writes is thrown
    away. The lines of the start stay on the screen until the first
    drawing, four seconds later. The Rust program clears nothing there.
106. Whether a person is watching is decided by whether what the program
    prints goes to a character device. The place where output is thrown
    away (`NUL`, `/dev/null`) is one, so a node started with its output
    thrown away draws its window into nothing and does not write the
    line a node writes every seventy-five rounds when nobody is
    watching. The pipe a Git Bash window reads through is none, so no
    window is drawn there.
107. A pool's address that looks like an IPv4 number and is none
    (`256.1.1.1`, `203.0.113.09`, `1.2.3`) is taken for a machine's
    name, since a name may be all digits and dots. So is a single letter
    or digit.
108. The processors a node mines with are those the program is allowed to
    run on, as Go's runtime counts them. The share of processor time a
    container is limited to is not looked at: a node in a container given
    two processors' time on a machine with sixteen mines with sixteen
    threads.
109. The hours between two backups (`--backup-hours N`) are turned into
    nanoseconds in a number of 64 bits, which holds 2,562,047 hours and
    no more. A larger N comes round to another number: with 2,562,048
    the interval is below nought, every look finds a backup due, and one
    is made every ten minutes; with 5,124,096 the interval is about
    twenty-five minutes.
110. When what is typed into the text wallet comes to an end (the terminal
    is closed, or the typing came from a file that has run out), the menu
    is shown again and again without end, and the nodes are asked for the
    newest block each time round, the seeds among them.
111. The text wallet finds this machine's address by reading
    `miner_config.json` as a list of texts. One setting in it that is not
    a text (a number, `true`, the list of nodes under
    `static_mesh_seeds`) and none of the file is read: the menu says the
    machine has no address, and offers none when a balance is asked for,
    though the node started in the same folder mines to the address in
    that very file. While the miner runs the wallet asks it first and is
    told the address, so this shows only when the miner is stopped.
112. Asked to renew, the wallet in a window says nothing is due whenever
    the refusal holds the words "Nothing needs renewing yet", whoever
    said them. A node that refuses a renewal's transfer in those words
    is told to the person as `NOTHING DUE: `, where any other refusal of
    a node is told as `REJECTED: `. Asked with `again` it is `REJECTED: `
    whatever the words. No node of the network refuses in those words.
113. What the program says before its window opens is said where nobody
    reads it. A wallet built for release has no terminal of its own, so
    its lines go nowhere: the network it opened on, and the reason it
    did not open at all. Somebody who starts the wallet from its icon
    in a folder whose `miner_config.json` has a mistake in it, or on a
    network that is none, sees no window and no word.
114. The amount in the window is typed into a box for numbers, and the
    screen hands the program the number as the web view writes it. An
    amount of more than about seventeen digits in all is rounded on the
    way. The question the screen asks before it sends shows the rounded
    amount, so what is agreed to is what is sent.
115. A branch another node offers is measured by its blocks' identifiers
    and proofs of work alone. A block's identifier does not cover every
    field the rules look at: a transaction's `extra`, an input's own
    `signature` and `data_size_kb` are outside it, and must be empty or
    nought. So whoever serves a branch can serve a copy of a mined block
    with one of them filled in. The copy has the block's identifier and
    its proof, its work is counted, and no node stores it. A node that
    is behind takes its own newest blocks off for such a branch, is
    refused the copy, puts its own blocks back, and sets the source
    aside for ten minutes. Nothing is lost by it but the work of taking
    off and putting back. (The second outside review, part 1, F-01, F-04
    and F-05.)
116. The work server hands work to a miner of another make under any
    key. Such a miner works out published RandomX. Under about one key
    in 530,000 the Go program's programs are not the published ones
    (number 25), and every answer the miner finds under that key is
    refused as "low difficulty share", for as long as the key is in use.
    (The second outside review, part 1, F-02.)
117. All that a program prints for `--version` is kept while its edition
    is found out, however much that is.
118. A line the fast miner prints is shown with whatever control
    characters it holds, and whole, up to a mebibyte. A speed written
    `inf` is taken as its speed.
119. Any miner connected to the work server, from any machine, counts as
    the fast miner having connected. (Numbers 117 to 119: the second
    outside review, part 2, F-01, F-02 and F-06. Each needs a program
    that is not the CVN edition of XMRig where the owner's own files
    are.)
120. The wallet shows what combining, renewing or a second try of a
    renewal would do, asks, and after the yes asks the node for the
    coins again (when renewing, for the newest block again too) and
    signs by the second answers. A node that says something else the
    second time has the owner sign transfers that were never shown: more
    of them, each with the fee that was agreed for one. The text wallet
    does so in all three; the window does so when the owner says yes to
    sending a renewal again. And where a node said what the newest block
    is when the renewal was shown and none says it after the yes, the Go
    program renews nothing.
121. A node's list of an address's coins is believed whatever it holds:
    coins that together are more than a sum of 64 bits holds (the
    balance is then shown below nought), a coin with more set aside than
    the coin, an amount or a date below nought. (Numbers 120 and 121:
    the second outside review, part 4, F-01 and F-06. Each needs a node
    that lies to the wallet that asks it. No coin can be taken by it:
    what is lost is fees, to whoever mines the block.)
122. Putting a backup back (`restoreBackup`) moves the chain file away
    first and copies the backup after. On a long chain the copy takes
    minutes, and a restore ended in that time leaves no chain file under
    its own name: a node started then begins a new chain, with the old
    file lying beside it as `.replaced-<time>`.
123. The old chain file is moved to `.replaced-<time>` whatever bears
    that name already: a second restore in the same second moves its old
    file onto the first's, and a backup that is itself called so is
    written over and lost. A backup called `<chain file>.restoring` is
    emptied by the copy that was to be made from it, and where there was
    no chain file neither is left. (Numbers 122 and 123: the second
    outside review, part 3, F-02 and F-01.)
124. The miner's window is cleared, each time it is drawn, by starting
    the system's own command for it (`cmd /c cls`, or `clear`). On a
    machine whose every processor thread is mining, starting a program
    takes long enough to see: the window stands empty for about half a
    second every four seconds. (Nikola saw it with the built-in miner on
    10 December 2026.)
125. The file of a saved key (`wallet_key.json`) is read whatever its
    size. Saving a key writes over a file that is there and cannot be
    read, with no word of it, and writes the file in place, so a write
    cut short leaves a file that is no key. (The second outside review,
    part 4, F-03. In the Go program the file holds one key and saving
    another replaces it, so less is at stake there than in a file of
    several.)
126. The settings file (`miner_config.json`) is read whatever its size,
    at the start and each time it has changed while the node runs
    (`loadStaticMeshSeeds`, through `staticMeshSeeds`). A file that has
    changed and cannot be read then gives the seeds, as if no node were
    listed, and nothing is said: a file saved half-written while it is
    edited takes the owner's own nodes away from a running node. (The
    second outside review, part 2, F-04.)
127. A proof of work that has been checked is kept under its key and its
    blob run together as one text (`rxVerifier.results[string(key)+
    string(blob)]`, and `prepared` the same). A key and a blob that run
    together as another pair does would find that pair's answer. The
    keys and blobs of real blocks are always 32 and 43 bytes, so no
    block can do it. (The second outside review, part 1, F-03, and part
    2, F-03.)
128. The fast miner is tied to the node so that it never outlives it. On
    Windows it is put in a job the system closes with the node, and the
    answer of `AssignProcessToJobObject` is thrown away
    (`bindChildProcess`): a fast miner that could not be put in the job
    runs on untied, and nobody is told. On Linux the system is asked to
    end it when the node ends (`Pdeathsig`); a node that ends in the
    instant between splitting the fast miner off and that asking leaves
    it running for ever. (The second outside review, part 2, F-05.)
129. The window shows back what was typed as the recipient when it is no
    address, in quotes at the head of the refusal (`validateRecipient`
    by way of `BroadcastLocalTransactionSubmit` and
    `SendWithGiftSubmit`). What is pasted into that box by mistake may
    be a private key, and the screen then shows it. (The second outside
    review, part 4, F-05.)
130. No key, password or set of recovery words is wiped from memory
    after it has been used: the bytes lie on in memory the program has
    let go of until something else is written there. (The second
    outside review, part 4, F-02.)
131. The pages `/tip`, `/block` and `/blocks/batch` read the chain in
    several pieces and do not hold it still between them (`/blocks/batch`
    lets go after reading the newest block). A block taken off or a rival
    block stored between two pieces gives an answer of two chains: a
    newest block with a `total_work` of "0" or of the other chain, or a
    page of blocks that do not follow one another. (The second outside
    review, part 5, F-06.)
132. `/audit` may tell the balance of the block before the newest for a
    moment after a block is stored. After blocks are taken off, their
    transfers go back to waiting on a thread of its own, and until it has
    run `/utxos` shows the coins they spend as free. Neither page says
    which block it read. (The second outside review, part 5, F-07.)
133. Counting the balances afresh empties them first and holds them
    locked for the whole count (`RebuildStateBalanceCacheInternal`), so
    every page that reads a balance waits for it; anyone may ask for a
    count every ten seconds by asking for `/addresses`. (The second
    outside review, part 5, F-05.)
134. Anyone may hand in transfers to `/transaction` without end: each is
    read and its signatures checked, and one that is refused costs its
    sender nothing. (The second outside review, part 5, F-04.)
135. The window's screen takes an answer for a success if it holds
    `SUCCESS` anywhere, in combining and renewing (`includes`), where
    sending looks at how it begins; and the key typed stays in its field
    after a refusal. (The second outside review, part 4, F-04 and F-09.)
136. On Windows the key file and the record of renewals are written with
    `os.WriteFile(name, data, 0600)`, and the `0600` does nothing there:
    each may be opened by whoever may open its folder. (The second
    outside review, part 4, F-08.)
137. The key file is not held while it is changed. A program reads it,
    changes what it read and writes it whole, so two programs that save
    or take off a key at once (a node's text wallet and the window) can
    each write over what the other wrote. (Part 4, F-08.)
138. A program ended with Ctrl-C while it asks for a password or a
    private key leaves the console showing nothing that is typed
    (`hideTyping` puts the console back only when the line has been
    read). (Part 4, F-08.)
139. A node that finds no chain file begins a new chain, also where a
    restore was cut off in the instant between setting the chain file
    aside and moving the backup into its place: the whole chain then lies
    beside it as `<chain file>.restoring` and `<chain file>.replaced-<time>`,
    and nothing is said. (The second outside review, part 3, F-02.)
140. A pool opens its record passing over whatever in it cannot be read
    (`openPoolLedger` takes an entry only `if json.Unmarshal(...) == nil`).
    An address whose account cannot be read is from then on owed nothing,
    and nobody is told. The record's own check would refuse the file, but
    the check is run on copies, not on the record a pool starts on.
141. Putting back a copy of a pool's record (`restorePoolBackup`) moves the
    record away first and copies afterwards. A restore ended during the
    copy leaves no record, and the pool that is started next begins an
    empty one without a word: it owes nobody anything. The record set
    aside is moved onto whatever bears the name of that second. (Numbers
    122 and 123 are the same two things in the chain's restore: the
    second outside review, part 3, F-01 and F-02.)
142. A block the pool found is written into the record under its height
    and hash, over whatever lies there (`addBlock`). A block the record
    holds already, counted or not, becomes a waiting block again, and is
    counted a second time when its time comes. Whether a miner can bring
    that about has not been looked into yet: it is a matter of the pool's
    work server.
143. A share is recorded whatever address it names, also none
    (`addShare`). The record's check refuses a share without an address,
    so every copy would fail its check until the share was forgotten.
    Whether such a share can come is a matter of the pool's work server.
144. The work of shares to keep is the window times four, multiplied
    plainly (`forgetOldSharesLocked`). At a difficulty no network will see
    it wraps round to less than nothing, and every share older than ten
    minutes is forgotten.
145. The hundredth copy of a pool's record made within one second takes
    the name of the ninety-ninth, and is moved onto it (`writeBackup`).
146. A block the pool found is counted with no identifier for its reward
    when the chain's block at its height shows no reward that pays anybody
    (`poolSettle` gives `decide` an empty one). Its parts are then owed and
    the record holds no coin for them, so the record no longer adds up and
    every copy of it fails its check. A block with the same hash has the
    same reward, so this cannot come about on a sound chain file.
147. The pool's owner is told of transfers the record does not know only
    when there are more of them waiting than before the reading
    (`poolReadChain` counts them before and after). When one goes, its
    block replaced, and another comes at the same reading, nothing is
    said, though no payment is prepared while the new one waits.
148. Taking a transfer into the record (`adoptTransfer`) adds what it paid
    to the accounts plainly. Sums no chain could hold would wrap round.
149. A run of payments includes every address that is owed enough,
    whatever the address is (`preparePayments`). The paying command
    refuses a payment to something that is no address of the network
    (`poolPaymentLooksRight`), and with it the whole run. So for as long
    as one such account is owed enough, nobody is paid. Whether such an
    account can come about is a matter of the pool's work server.
150. The pool's own address is paid like any other when the record owes
    it. A share of the fee is spent on moving the pool's coin to the
    pool, and the coin that arrives is not in the record's list of coins,
    so the record never spends it.
151. When nobody could be paid and the pool has two or more free coins
    that together hold enough, the run combines them (`preparePayments`).
    That helps when there are more coins than the 200 a transfer may
    spend. It does not when the coins were all gathered and the change
    would have been too small to be a coin: the one coin that comes of it
    leaves the same change.
152. The paying command's look at a transfer that combines the pool's
    coins (`poolPaymentLooksRight`) adds the coins plainly and does not
    ask whether one coin is named twice. It asks both of a payment that
    pays somebody.
153. A pool writes down the nonce of every answer before it checks it
    (`submitShare`). When the check cannot be made (the RandomX engine
    gave nothing), the miner is told the pool could not check the share,
    and mining software then sends it again: it is now a "duplicate
    share", and counts against the miner with the answers without the
    work.
154. A miner may log in at a pool with the pool's own address. Its part
    of every reward is paid to the pool's address with the parts too
    small for the block and written down as owed by the pool to itself.
    Paying it spends a fee on moving the pool's coin to the pool (number
    150); with that mended it would be owed for ever.
155. The paying command is told which network the pool on this machine is
    on (`poolPrepareReply.Network`) and does not look at it. The port is
    a network's own, so it would take a pool started on another port's
    network by hand to matter.
156. The paying command counts a payment as sent whenever the pool's
    answer to the signed transfer is not an error (`RunPoolPay`), whether
    or not the answer names that transfer.
157. A pool's figures for programs (`/pool.json`) write a list that was
    never added to as `null`: a pool with no payments yet says
    `"payments":null`, and so for its blocks, its addresses, the parts of
    a block and the lines of a payment. A program in a language that
    takes `null` for no list at all trips over it. The Go program's own
    miner reads none of these lists.
158. `/pool.json?address=` answers for one address with `"last_share":0`
    whenever it is asked (`addPoolPages` hands `pageAddress` a nought),
    though the list of all addresses on the same page gives the time of
    each address's newest share.
159. The pool's page says a block's part is waiting while the block is
    "not yet 100 deep" in words that are written out, whatever the
    pool's own figure is (`poolConfirmDepth`, which the same page gives
    as `confirm_blocks` and uses in its first paragraph). Every published
    network's figure is 100, so the page is right on each of them; a
    network with another figure would be told two different numbers.
160. The pool's page repeats the name a visitor reached it by in the
    commands it shows (`poolNameFor`). A number of the long kind (IPv6)
    is written without its brackets in both, so the command for the fast
    miner reads `xmrig -o 2001:db8::5:28083`, which no program reads as
    that machine and that port.
161. A miner prints what a pool's page says of the pool as the page gives
    it (`RunPoolMiner`): the count of miners and of blocks with `%d` and
    the speed with `%.2f`. A page that is not an honest pool's can have
    it print "-5 miner(s) connected", "keeps 250% of each block", or a
    speed three hundred digits long. The texts of the same page are cut
    short and made plain (`shownPlainly`); the numbers are not looked at.
162. A node of one core works no proof out ahead when it downloads the
    chain (`proofsAtOnce` gives nought, `prepareProofs` does nothing):
    the chain is held still while every proof of one answer is worked
    out, up to 512, and no page of the node answers meanwhile
    (`StateMutex`). With Go's engine that is seconds. Nothing another
    node sees is wrong in it, only late.
163. A pool starts taking miners only once its node has caught up with
    the network (`startPool` after the first pass). Until then
    `/pool.json` answers 404 with `{"error":"this node is not a pool"}`
    and `/pool` answers 404 with "This node is not a pool.", as on a
    node that was never started as one (`addPoolPages`, where
    `poolRunning()` is still false). Someone who asks a pool in its
    first seconds, or its first minutes on a long chain, is told it is
    no pool.
164. A proof worked out ahead for a block being downloaded is kept
    whether or not it meets what the block asks for (`proof_ahead.go`),
    and the block is judged by what is kept. Nothing is wrong in it:
    the Go program has one way of working a hash out. It is listed
    because the Rust program has two, and keeps only an answer that
    meets its block's target.

**On 5 December 2026 Nikola had most of these odd things mended in the Rust
program. The Go program still does every one of them as written above, and
the answer files still hold what the Go program does.** Numbers 58, 59 and
78 had been mended the day before, on 4 December, on his word, and are in
the table too. What the Rust program does instead is in `PORTING.md` under
"Changed on purpose". Where the standing says "mended behind a height", the
Rust program does the mend only from a height a network names; the
development network alone names one, height 1, since 12 December 2026
(see "Two rules a network switches on at a height" above).
Where a replay of the Go program's answers now differs, the test names the
number and holds the new answer beside the old.

**On 11 December 2026 Nikola had four things mended in the Go program
itself**, so of these the Go program no longer does what is written above:
number 90 in the part that matters (those who announced a block are kept
while a copy is looked at, and asked in their turn when the copy breaks a
rule; the sentences are as they were), and number 135 (the screen reads a
success by its first word and forgets the key however the answer came
out). The other two are not in this list: the Go program's check now
refuses a chain file that has lost its end, where it ended in a fault or
passed it, and both programs now send the winner of two rival blocks back
to whoever sent the loser (`PORTING.md`, after the table of the second
outside review). The answer files were made before that day and hold what
the Go program did then.

| Number | Standing | What the Rust program does now, or why it is kept |
|---|---|---|
| 1 | kept: waits until the Go program is frozen | A field's name is still matched whatever its capitals. |
| 2 | kept: waits until the Go program is frozen | A field given twice is still read twice into the same place. |
| 3 | kept: harmless or never reached | A field it does not know is still passed over, whatever it holds. |
| 4 | kept: waits until the Go program is frozen | `null` is still read as an empty transfer or block. |
| 5 | kept: waits until the Go program is frozen | Extra data given as a list of numbers is still read as bytes. |
| 6 | mended behind a height | A transfer whose size came written as anything but `0` is noted; from the height a block that carries one is refused, and a miner leaves one out. A transfer that comes to wait loses the note, at any height, if this node writes its size back as `0`, which it does for every form but minus nought (`-0`, `-0.0`): it waits and is passed on plain, and a block carries it plain. One this node writes back as `-0` keeps the note: it is let in below the height, refused when the next block is at the height or above it, and one still waiting then is left out and dropped. Until 10 December 2026 a size written `0.0` was refused at the height too, so a node sent it then refused what a node that had it a block earlier mined (the second outside review, part 1, F-06). |
| 7 | kept: waits until the Go program is frozen | An amount that is not plain digits still does not stop the message being read. |
| 8 | kept: waits until the Go program is frozen | An input that states no amount still passes the checks that need no coins. |
| 9 | mended | `.` is no amount (`parse_cvn` in `amount.rs`). |
| 10 | kept: harmless or never reached | The lowest whole number is still shown as before; no amount in the rules can be that number. |
| 11 | mended | The check of a signature by itself takes only 64 and 64 small hex digits and a key of exactly 128. |
| 12 | kept: waits until the Go program is frozen | A hash is still compared with a difficulty as text. |
| 13 | kept: harmless or never reached | The node's own RandomX check still gives no answer for an empty key or input. |
| 14 to 19 | kept: waits until the Go program is frozen | The message reader still reads lists, `null`, odd letters, bad bytes, base64 and depth as the Go program does; each is a change in what a node accepts from another. |
| 20 | mended | The store refuses a block that is not dated after its parent or that claims more difficulty than the rule gives (`plan_store`). Where the block the difficulty rule reads cannot be read, the store does not hold the block to the figure. |
| 21 | kept: harmless or never reached | The newest block offered a second time is still judged sound and not stored again. |
| 22 | kept: waits until the Go program is frozen | White space round a parent's identifier is still passed over when a branch is measured. |
| 23 | kept: harmless or never reached | Taking off every block still takes nothing off (the Rust chain did so from the start). |
| 24 | mended | A branch is measured only from a block the node itself holds at the height said; otherwise it proves nothing (`measure_branch`). |
| 25 | mended behind a height | From `published_randomx_from` the proof is worked out with published RandomX's way of making programs, which draws the divisor again for nought and for every power of two. |
| 26 | mended behind a height | The same: a program ends at 512 instructions. Written from published RandomX's source; no key is known that reaches it. |
| 27 | mended | A parent that is there and cannot be read is this node's own damage (`judge_block`). A parent not held is still not judged. |
| 28 | mended | A block refused for a coin that cannot be read says so (`StoreError::CoinCannotBeRead`), not "coin does not exist". |
| 29 | kept: on purpose | Calling a sound block this node's damage because a damaged coin was in sight would stop a node on a sound block. The check of the file at the start is the place for it. |
| 30 | kept: on purpose | Reading the records before the tie-break would cost a read of the disk for every losing rival. |
| 31 | kept: harmless or never reached | The ends of a stream are still named as before. |
| 32 | mended | The zone is taken off an IPv6 address (`address_key`): a link-local address is counted whole, every other IPv6 address by its first 64 bits. A link-local address that comes without a zone is counted whole too, where the Go program counts it under `fe80::/64`. |
| 33 | mended | An address that takes nothing from the shared room is not written into the table. |
| 34 | mended | A count of room stops at the largest number and never wraps. |
| 35 | mended | A moment in a file that is too large a number is dated far ahead and never long past (`Moment::from_unix`). |
| 36 | mended | Reading the file of refusals counts each address of the file once. |
| 37 | mended | A node the owner named by name is looked up (on a thread of its own, at the start, when the settings file changes and every ten minutes) and its numbers are never refused. A name that fails keeps what was known. |
| 38 | mended | A host is asked for blocks once, however it is listed or remembered. |
| 39 | mended | When the file of known nodes names one node more than once, the newest moment is kept. |
| 40 | mended | An entry of another node's list that names loopback or has a zone is passed over, unless the node was itself given a loopback address to live at; a zone always refuses. |
| 41 | mended | The file of refusals shuts out neither `0.0.0.0` nor `127.0.0.1` nor `::/64`. |
| 42 | mended | By UPnP only an answer from the router's own address is believed when it is known, and a description that points at another machine is not followed. A redirect the router itself answers with is no longer followed. |
| 43 | mended | What stands between the tags must be an IPv4 address that can be an outside address, or it is taken as not said. |
| 44 | mended behind a height | A program is stopped when an operation cannot be scheduled the second time. Written from published RandomX's source; no key is known that reaches it. |
| 45 | mended behind a height | After 256 throw-aways in a row the instruction in hand is dropped. Written from the source; no key is known that reaches it. |
| 46 | mended behind a height | With number 6: a size not written as `0` is noted, so a size that Go reads as nought through a long exponent is refused from the height. |
| 47 | mended behind a height | With number 6: a size not written as `0` is noted, so a size that Go reads as nought from more than 800 digits is refused from the height. |
| 48 | mended | An answer that is lost or is `busy` is no answer, and the source is kept (`wire_chain_status`). |
| 49 | mended | An announcer that gives way is no longer noted as having announced. |
| 50 | kept: on purpose | To know whether the node holds a block by its identifier the chain file needs a table from identifier to height and the chain a new question: more than a mend. |
| 51 | kept: waits until the Go program is frozen | Seventeen blocks are still handed over on one call. |
| 52 | kept: waits until the Go program is frozen | `announce` is still looked for anywhere in what a node says it understands. |
| 53 | mended | When a seed last answered is kept to the nanosecond. |
| 54 | mended | On a connection a node opened, an empty message is passed over before the allowance. |
| 55 | mended | On a connection a node opened, a block or transfer that cannot be read, and a message that is not signed, each cost a point. Only the point is added; the owner is not told. |
| 56 | mended | A node named again is noted afresh when 200 are noted. |
| 57 | mended | The port is read from a web address too, so another port of a seed's machine is not the seed. |
| 58 | mended | Mended on 4 December 2026: a far end that was over early is left alone. |
| 59 | mended | Mended on 4 December 2026: the two tables that only grew are pruned. |
| 60 | mended | "Subscribed to live block pushes" is said only when the connection was taken. |
| 61 | kept: waits until the Go program is frozen | A call that outlasts a second over a large block still ends as before. |
| 62 | mended | A block's identifier is asked the older way only after the answer "not found" (`Asker::block_hash`). |
| 63 | mended | A source that sent nothing, while a neighbour handed the node blocks, earns no good record (`settle_with`). |
| 64 | mended | A source whose chain breaks a rule while standing on the block held below it is set aside in the pass that finds it out. |
| 65 | mended | A block with no identifier is a block that fails, and not one already held. |
| 66 | mended | Records of work that run backwards end the pass blameless, with one sentence, and no branch wins by them. |
| 67 | mended | Whether a waiting transfer spends settled coins is asked again when the table is full, at most once per height. |
| 68 | mended | Only coins the new transfer spends are asked about. No test fails without it: it cannot be seen from outside. |
| 69 | mended in part | On a network without lanes, transfers that pay the same fee go in the block longest waiting first. A sweeping network's paid lane still orders them by identifier, as in Go. |
| 70 | mended | A coin whose amount no node writes is passed over for the balances. |
| 71 | mended | The balance of an address is found with spaces round it. |
| 72 | kept: on purpose | The empty `Access-Control-Allow-Origin` is what stops a web page open in the miner's own browser reading the mining address off the node's small page. |
| 73 | mended | The refusal for coin lists keeps its JSON label, and `nosniff` is gone. |
| 74 | mended | The pages that only read answer 405 with `Allow: GET, HEAD` to anything else. |
| 75 | mended | A coin with no address is neither listed nor "there". |
| 76 | kept: harmless or never reached | A branch with more work in fewer blocks is still taken. |
| 77 | kept: on purpose | Only the name of an answer; the one place that acts on it already treats an empty run of headers as nothing. |
| 78 | mended | Mended on 4 December 2026: a node that follows explorers alone moves over when its newest blocks are replaced. |
| 79 | mended | The clock is read once for all three tellings of a look. |
| 80 | mended | A second greeting is not acknowledged again, a reply of headers is read only as Bitcoin lays one out, and a count is written as Bitcoin writes one. |
| 81 | mended | A height too large for 64 bits is no answer in both places. |
| 82 | mended | Giving back the place of an address that holds none changes no count. |
| 83 | mended | A refusal that has not ended is kept when a count begins afresh. |
| 84 | mended in part | `getjob` before a login is answered "log in first" and the connection is closed. A nonce in capital hex is still taken as written, and `null` is still answered "unknown method": harmless. |
| 85 | kept: harmless or never reached | A rival that loses by the rule of rivals is still dropped unchecked. |
| 86 | kept: harmless or never reached | A sound block from a refused address is still placed. |
| 87 | mended | A block placed on the newest block is asked to be passed on once. |
| 88 | mended | What is left for a block that fits nowhere is mended (`process_incoming_network_block`). |
| 89 | mended | A block whose newest block changed meanwhile asks for a pass, unless the chain already holds it. |
| 90 | mended | An announced block is unmarked when it could not be placed, except where it is left to a pass: while a pass changes the chain, or when a pass was asked for because the block does not stand on the newest block. A kept block that was asked for says how it ended. Those that announced the block and were not asked yet are kept when a copy comes, where the Go program drops them, and are asked in their turn when the copy is unmarked: they will not announce the block a second time (found by the second outside review). |
| 91 | mended | "Checking and storing it took" is said only of a block this arrival placed. |
| 92 | mended | A parent counts as held only if the chain holds it at the height below. |
| 93 | mended | A transfer that is refused is judged once, and the answer is handed on. |
| 94 | mended | An address that is refused is not counted against, and a seed's points are told once in ten minutes. |
| 95 | mended | `--network` given twice with different networks ends the program. |
| 96 | mended | `--seeds` on a network with seeds of its own is said not to be used. |
| 97 | mended | A setting that is no text is written back as its owner wrote it when a mining address is saved. |
| 98 | mended | A settings file with a mistake is copied, under a name not yet taken, before `--generate-wallet` writes over it. |
| 99 | mended | Blank entries in the list of nodes are dropped. |
| 100 | mended | A name written with other capitals is said not to be read. |
| 101 | mended | A chain file another program holds is waited for, and the owner is told after five seconds and once a minute. |
| 102 | mended | The Rust program switches colours on in a Windows console (`switch_colours_on`). |
| 103 | kept: waits until the Go program is frozen | The sentence in brackets is still Go 1.27's. |
| 104 | mended | Not a mend of 5 December: the first block shown is the last in the order the machines were asked, a fixed order in the Rust program from the start. |
| 105 | kept: harmless or never reached | Nothing to mend: the Rust program already clears nothing there. |
| 106 | mended | Whether a person is watching is asked of the terminal itself (`IsTerminal`), so output thrown away or sent to a pipe or file is nobody watching. |
| 107 | mended | A pool's address that looks like an IPv4 number and is none is refused. |
| 108 | mended | The processors mined with are the fewer of those allowed and those Rust counts. |
| 109 | mended | The interval is as many hours as was asked, however many. Found on 5 December 2026, after Nikola's word, by the reviewer of the backups, and done in the same way as the others; it is his to say if the Go program's count is wanted instead. |
| 110 | mended | The Rust wallet closes when what is typed comes to an end. Found on 5 December 2026 when the text wallet was ported, and done then without his word, since a menu without end cannot be tried by a test. On 6 December 2026 Nikola said to mend it, and it stays. |
| 111 | mended | The Rust wallet, in its menu and in its window, reads this machine's address as the node reads it: a setting that is no text is passed over, and the address beside it stands. Mended on Nikola's word of 6 December 2026. |
| 112 | kept: harmless or never reached | The Rust window goes by the words too, and says the same in both cases (one script of `wallet_window.json`). No node refuses in those words. |
| 113 | mended | When the wallet cannot open, the Rust program shows the lines it said in a small window of the system's own, on Windows, the one system the wallet in a window is published for. That window needs no web view, so it is shown too when the wallet's own window could not be opened. The line that names the network of a wallet that did open is still read by nobody in a build for release. Mended on Nikola's word of 6 December 2026. |
| 114 | kept: harmless or never reached | The screen is the Go program's file. Seventeen digits is a hundred million CVN written to the last of its eight decimal places. |
| 115 | mended | A block that breaks a rule which looks at nothing but the block itself ends the measuring of a branch, like a block that proves no work (`no_chain_could_hold` in `chain.rs`): its shape, that it has a reward, the count of its transactions, the form of its reward and of its transfers, its size, and the way a size was written from the height a network names. Each is a check every block gets when it is judged, so no block a node would store is turned away. The node's own blocks are then never taken off for such a copy. The source is not set aside for it, as it is not for a block that proves no work. |
| 116 | mended | No work is handed out under a key whose programs are not the same both ways, while the network checks proofs the Go way at that height (`build_job`, `makers_agree`). The built-in miner, which makes the programs the Go way, mines until the key changes, and the owner is told once. From the height a network names (`published_randomx_from`) work goes out under every key. No rule of validity changes. |
| 117 | mended | The first 64 KiB are kept and the rest is read and dropped (`kept_of_what_it_printed`). The CVN edition prints a few hundred bytes. |
| 118 | mended | A line is read without the sequences that steer a terminal and without other control characters, and its first 512 bytes are shown; a speed must be a number with an end (`fast_miner_message`, `parse_fast_miner_speed`). |
| 119 | mended | Only a miner on this machine counts (`own_machine_miners`). Another miner on this same machine still would; that is the owner's own. |
| 120 | mended | The coins, the node and (when renewing) the newest block are asked for once, and what is signed after the yes is of that one answer (`combine_coins_of`, `renew_coins_of`, `renew_again_of` in `actions.rs`). The window keeps what it asked about sending again from the question to the next call (`AskedAgainKept`); a yes with no question before it asks the node then, as Go does. Where no node says the newest block after the yes, what was shown is renewed. The node is asked 100 times fewer over the menu's scripts and 3 times fewer over the window's, and the replays count them. |
| 121 | mended | Such a list is not believed and the next node is asked; where no node gives a list a chain could hold, the wallet says so and sends nothing (`a_chain_could_hold` in `nodes.rs`). A figure that could be true and is not (a nearer date, a part set aside that is not) cannot be told by a wallet, and is still believed. |
| 122 | mended | The backup is copied beside the chain file and the copy held to the fingerprint while the chain file still bears its name; then the two files are moved, one after the other (`restore_backup` in `backup.rs` of `cvn-store`). A restore ended between those two moves still leaves no chain file; that is an instant and no longer the whole copy. A node that finds no chain file still begins a new chain and does not look for a `.replaced-` file. |
| 123 | mended | The old file is kept under `.replaced-<time>`, or `.replaced-<time>-2`, `-3` and so on, the first that no file bears (`free_suffix`). A backup that is the chain file itself, or lies where the working copy is written, is refused before anything is touched (`same_file`). Two names are held to be one file when the file system says they are, so a backup that is one of these under a second name, a hard link, is refused too (part 3, F-04 of the second outside review; before, such a backup given as the working copy was emptied). |
| 124 | mended | A terminal that takes codes is cleared by codes this program writes itself: to the top, and wipe to the end (`clearing`, `clear_screen` in `main.rs` of `cvn-miner`). The lines printed before the window stay above it, where the system's command threw them away. A console that takes no codes is cleared by the command as before. |
| 125 | mended | No more than 64 KiB of the file is read, and a larger file is no file of keys (`SAVED_KEY_FILE_MAX_SIZE`, `read_file` in `keys.rs` of `cvn-wallet`). On saving, a file that is there and cannot be read is moved to `wallet_key.json.unreadable`, or `.unreadable.1`, `.2` and so on, the first no file bears, and only then is the new file written; if it cannot be moved nothing is written and the error says so. Nothing is moved when the save is refused for another reason. The file is written as `wallet_key.json.writing` and then put in place (`write_private_whole` in `record.rs`). The menu says nothing of a file set aside: its lines stay the Go program's. |
| 126 | mended | No more than 1 MiB of the file is read (`SETTINGS_FILE_MAX_SIZE` in `go_json.rs`, `read_settings_file` in `chosen.rs` of `cvn-node`). A larger file is no settings file: at the start it is refused like one with a mistake in it, with a sentence that says it is too large, and the wallet reads no address from it. While the node runs, a file that has changed and cannot be read (a mistake in it, too large, or held by another program) changes nothing: the nodes listed stay as they were, and the owner is told in the window's list and the log, once for each change (`SettingsWatch::round` in `run.rs`). When the file is written whole again it is read. A file taken away lists no nodes, as in the Go program. A file found empty while the node runs changes nothing and nothing is said of it: a file is empty for a moment each time it is written again, and a look may fall in that moment (in the Go program an empty file gives the seeds). At the start an empty file is a file of no settings, as there. |
| 127 | mended | An answer is kept under three things, each by itself: whether the key's programs were made the published way, the key, and the blob (`Name` in `proofs.rs` of `cvn-node`). Before, this program too ran the key and the blob together, and marked the published way by letters written after the blob, so a blob ending in those letters was taken for the other way's proof. Nothing a block can hold shows the difference. |
| 128 | mended | On Windows the answer is looked at (`bind_to_this_program` in `machine.rs` of `cvn-miner` says whether the fast miner is in the job), and where it is not, or no job could be made, the node says so in its window's list and its log, once for each start: ended by force, the node may leave the fast miner running. The fast miner is run all the same, as in the Go program. On Linux the fast miner looks, after the asking and before it starts, whether its parent is still the node, and does not start if it is not (`end_with_this_program`). The Linux half was written on Windows and has been neither built nor run there; the GitHub run builds it. |
| 129 | mended | The window says "what was typed as the recipient" where the Go window shows it back, and the rest of the sentence is the Go program's (`refusal_in_words` in `window.rs` of `cvn-wallet`). Nine answers of the answer file differ by this alone, and the replays hold them to it. A word of the 24 that is not in the list is still shown back, in both programs and both wallets: it is one word of a set that failed, and the sentence is the Go program's. |
| 130 | mended in part | The bytes of a key, every copy of them made while words are told or read, the key a password is turned into, the key as it comes out of the lock, and what is typed unseen in the text wallet are held in what wipes them when it is let go of (`Zeroizing`, in `recovery.rs` of `cvn-core` and `text.rs` of `cvn-wallet`; the cipher wipes its own). Not wiped: the key as hex text, which is what the wallet's parts hand each other and what the window is given by its screen; the screen's own copy; and the number worked out of the key for its public key. Nothing a person sees is changed by it. |
| 131 | mended | Each of the three pages reads all it tells while nothing adds or removes a block (`read_still` in `newest_in_short`, `newest_in_full` and `blocks_in_a_batch` of `pages.rs`). Whoever changes the chain holds it still for the whole change, so a page waits for a change to end and is then of one chain. The answers are the same bytes. `/blockhash` is one reading and was not changed. |
| 132 | mended | `/audit`, `/addresses` and `/utxos` read while nothing changes the chain, and whoever changes it has counted the balances and put the transfers of blocks taken off back to waiting before letting go (`roll_back_to` in `keeper.rs` does that itself now; only the telling of others is left to a thread). `/utxos` and `/audit` say which block was the newest when they read, in the headers `X-CVN-Height` and `X-CVN-Block-Hash`, which a page in a browser may read too (`Access-Control-Expose-Headers`). The bodies are the Go program's. Still as in Go: `/audit` says `VALIDATED_ON_CHAIN` of an address nothing is counted for, and takes off nothing for transfers that wait. |
| 133 | mended | The coins are gone through with nothing locked, and the balances counted before are told meanwhile; the new ones are put in their place in one step. A count that cannot be finished changes nothing, where before every address then read nought. A count made for a caller is let go of if the chain changed the balances while it was made (`count_from`, `changes` in `balances.rs`). |
| 134 | mended | An address from outside may hand in twenty transfers at once and then one a second, taken or not, and is told 429 with a sentence beyond that (`transfers_in`, `TRANSFERS_IN_AT_ONCE` in `pages.rs`); the allowance is forgotten with the others after half an hour unused. A program on this machine has no limit, so neither has any caller of a node that stands behind another program on its own machine. A refused transfer still costs its sender's standing nothing. |
| 135 | mended | In the Rust window's screen all three read the answer's first word (`startsWith`), and the key is taken out of its field whenever it has been handed to the wallet, whatever came of it (`finally` in the three handlers of `wallet-window\src\App.svelte`). It stays where the person said no before anything was handed over. The screen is from now on not the Go program's file: Nikola's word of 10 December 2026, the Go program being frozen. |
| 136 | mended | On Windows a file that holds keys, or the record of renewals, is made so that it takes nothing from its folder and its owner alone may open it (`new_private_file` in `record.rs`: `D:P(A;;FA;;;OW)`). A file written before stays as it was until it is next written. On other systems nothing changes but this: a part-written file left behind under the name used while writing is taken away before the new one is made, so that the new one is made private and not opened as it was. |
| 137 | mended | Whoever saves a key or takes one off holds a file beside the key file meanwhile, `wallet_key.json.lock`, and another program that would do the same waits (`held` in `keys.rs`). The file beside stays in the folder, empty; the Go program leaves none, and the replay of the menu passes it over. Reading the key file holds nothing: the file is put in place whole. The Go program does not look at the file beside, so a Go wallet and a Rust one on one folder can still write over each other. |
| 138 | mended | At Ctrl-C, Ctrl-Break and the closing of the console on Windows, and at the word to end on Linux, the console is first put back to showing what is typed, and the program then ends as it would have (`show_typing_again` in `machine.rs` of `cvn-miner`). The Linux half was written on Windows and has been neither built nor run there; the GitHub run builds it, and no test on Linux sends the word. On other systems it is as in the Go program. |
| 139 | mended | Where there is no chain file and a restore's working copy lies beside its place, the node is not started: it tells its owner that a restore was cut off, names the file that was set aside, and says how to finish the restore, go back, or begin afresh (`restore_cut_off` in `backup.rs` of `cvn-store`, asked by `open_chain_file` in `start\run.rs`). A file set aside alone does not stop a node. |
| 140 | mended | A record in which a share, a block, an account or a coin cannot be read is not opened, and the pool is told which and to put back a copy (`read` in `lib.rs` of `cvn-pool`). Nothing in the file is changed. |
| 141 | mended | The copy is made beside the record and held to the fingerprint of the file that was checked before the record is moved; the record set aside takes a name no file bears; a copy that is the record itself, or is named as the working copy, is refused (`restore_backup` in `backup.rs` of `cvn-pool`). A pool does not begin a new record where there is none and a restore's working copy lies beside its place (`PoolRecord::open`). |
| 142 | mended | A block the record holds already is refused (`add_block`). |
| 143 | mended | A share without an address is refused (`add_share`). |
| 144 | mended | The work to keep stops at the largest number there is. |
| 145 | mended | When a hundred copies bear the names of one second, no further copy is kept in it and the pool is told. |
| 146 | mended | A block that paid the pool's address is not counted while the chain's block at its height shows no reward: it stays waiting and the owner is told why (`settle` in `chain.rs` of `cvn-pool`). |
| 147 | mended | The owner is told whenever a transfer waits that did not wait before the reading (`read_chain`). |
| 148 | mended | A transfer whose sums an account cannot hold is not taken in, nothing is written, and the owner is told (`adopt_transfer`). |
| 149 | mended | An account under something that is no address of the network is passed over, the others are paid, and the run says how many were passed over (`prepare_payments` in `payments.rs` of `cvn-pool`). What it is owed stays owed. |
| 150 | mended | The pool's own address is passed over in the same way. |
| 151 | mended | Coins are combined only when there are more free coins than one transfer may spend. |
| 152 | mended | Of a combining too, no coin may be named twice and the coins are added without wrapping round (`payment_looks_right` in `pay.rs`). |
| 153 | mended | A nonce the pool could not check is forgotten again, and may be handed in again (`submit_share` in `work_server.rs` of `cvn-node`). |
| 154 | mended | A login with the pool's own address is refused: "that is the pool's own address: log in with a CVN wallet address of your own" (`work_server.rs`). |
| 155 | mended | The command signs nothing for a pool on another network, gives the payments back, and says which network each is on (`pay_out` in `start\pool_pay.rs`). |
| 156 | mended | A payment is sent only when the pool answers with the identifier of the transfer that was signed; any other answer is "not sent" (`pay_out`). |
| 157 | mended | A list with nothing in it is written `[]` (`list` in `pool_page.rs` of `cvn-node`). A Go miner reads either form; so does this program's. |
| 158 | mended | One address is answered for with the time of its newest share in the window, as the list gives it (`standing` in `lib.rs` of `cvn-pool`). |
| 159 | mended | The sentence gives the pool's own figure (`html` in `pool_page.rs`). |
| 160 | mended | A number of the long kind goes in brackets where a port follows it: `xmrig -o [2001:db8::5]:28083` (`PoolName::with_port` in `pool_page.rs`). `--pool-mine` takes it bare, and is shown it bare. |
| 161 | mended | A page whose figures no pool could have is not believed, and the owner is told nothing is known of the pool: a count below nought, a fee outside 0 to 100, a speed below nought or above 10^15 hashes a second (`read_pool_facts` in `start\pool_mine.rs`). Mining goes on, as it does when the page does not answer. |
| 162 | mended | One core works the proofs out ahead as several do, with the chain free: seventeen blocks at a time, the first proof alone and the rest eight side by side (`Proofs::at_once`, `PROOFS_AT_ONCE_ON_ONE_CORE` in `proofs.rs`). With this program's checking engine the Go way kept a seed of one core from answering any page for as long as 512 proofs take, which is minutes (Atlanta, 11 December 2026). No block is judged otherwise. |
| 163 | mended | A node started with `--pool` whose pool has not started yet answers 503 on both pages: `{"error":"this pool is starting: it is catching up with the network"}` and "This pool is starting: it is catching up with the network." (`expect_pool`, `pool_page` in `pages.rs`). A node that is no pool answers as before. The emblem and the port for miners are as they were: not there until the pool is. A miner of this program that reads the page meanwhile says "it answered 503" where it said "it answered 404", and mines on. |
| 164 | mended | An answer worked out ahead for a download that falls short of what its block asks for is not kept (`together` in `proofs.rs`). The judging that follows then asks for that block's hash alone. The Go program keeps it and refuses the block by it; there the two ways of working a hash out are one. Here several together may be worked out with a key's programs as the processor's own code (`PORTING.md`, follow-up 39), and a block is refused for its proof by the plain way alone. No block is judged otherwise; a block without the work costs one more hash. |
| 165 | words changed | A machine mining at a pool counts its shares in the words miners know, on Nikola's word of 13 December 2026: `Accepted Shares 29, Stale Shares 2, Refused Shares 1` where the Go program says `shares taken 29, too late 2, refused 1`, and "The pool accepted this machine's first share." where it says "The pool took this machine's first share." (`pool_mine.rs` in `start`). Nothing but the words is changed. |
| 166 | mended | A node whose router forwards its ports asks it to forward them no longer when the program is told to end (Ctrl-C, a closed window, a service that is stopped): by UPnP `DeletePortMapping`, by PCP or NAT-PMP a mapping of no time, twice at the most for a port. For that the end waits up to four and a half seconds, and the owner reads "The router was asked to close ports ... again, and did." when the router agreed. The Go program never gives the ports back and trusts the router to let the hour run out; one router did not (`PORTING.md`, follow-ups 19 and 41). A node whose router forwards nothing ends as the Go program does. |
| 167 | added | A node, and a machine mining at a pool, asks GitHub's list of this program's releases three minutes after it starts and once a day after that, and tells its owner in one line, once for a release, when one is newer than itself. It downloads nothing and tells other nodes nothing. `CVN_NO_RELEASE_CHECK`, set to anything, switches it off. The Go program asks nobody and never says that a newer release is out (`PORTING.md`, follow-up 44). |
| 168 | mended | `--pool-mine` with a port the network keeps for something else is refused before anything starts: the port a pool shows its page on (and the second one Windows may use for it), the port nodes pass blocks on, and the port a node tells its own state on. The owner is told what the port is for and which to give instead, "... hands out work on port 28083 unless its page names another". The Go program takes any port, and a miner sent to the page's port knocks there for ever, told only "JSON decode failed" (`PORTING.md`, follow-up 46). Any other port is taken as before. |
| 169 | added | A node answers `GET /supply`, `/supply/circulating`, `/supply/total`, `/supply/max` and `GET /network`, which sites that list coins and mining calculators ask for. Circulating is what the schedule has issued less the vault; the network's speed is the difficulties of its last 120 blocks over the seconds between the first and the last of them, as the explorer and a pool's page work it out. Each is worked out once for a block. In the Go program these paths are answered as any path that is no page (`PORTING.md`, follow-up 49). |
| 170 | mended | A `--pool-mine` address the program refuses at the start ends it with the answer 3, where the Go program and every other refusal end with 1. `LaunchMinerPool.bat` reads that answer, forgets the address it had kept in `pool_mine_at.txt` and asks for another (`PORTING.md`, follow-up 50). |
| 171 | added | A node answers `GET /proof?height=H&tx=ID` with the block's header, the transaction, its place, and the hashes that lead from it to the digest of the block's transactions in the header, so that one who does not hold the block can see the transaction is in it. Only where the network makes that digest from a root, which the development network does from block 1 and the Go program's networks do not: there the answer is 404, "blocks at that height have no root of their transactions on this network, so there is no proof to give". In the Go program the path is answered as any path that is no page (`PORTING.md`, follow-up 51). |
| 172 | added | A program of its own, `cvn_sign`, builds and signs transfers with no connection, with the commands of the Go repository's `exchange_example.py` and the same transfers to the letter from the same coins, payments, fee and date. It refuses a network it does not know, where the script signs for any name; it judges a transfer by the node's own rules; and it says what was not done beside its output, not in it (`PORTING.md`, follow-up 52). |
| 173 | mended | A node pushes blocks to 256 others. One that asks when every place is taken is answered `RELAY_ACK` like the rest, by the Go program and by this one, and is sent nothing: it takes the connection for a live feed. This program says a third word of what it understands, `place` (`RELAY_FEATURES:announce,ask,place`, where the Go program says `announce,ask`). To one that says it, a node with no place answers `RELAY_PLACE:none` after the `RELAY_ACK`, once, and `RELAY_PLACE:held` when a place is its own. The word is sent before the node's own `RELAY_FEATURES`, and a node writes "Live block feed open" at the first message after the `RELAY_ACK`, where the Go program writes it at the `RELAY_ACK` (at the connection's end if nothing follows), so that one told `none` is never told a feed is open. A node told `none` tells its owner, does not count the feed, asks again with each hello, and looks at the others' chains every 5 seconds, not every 60, while no node pushes it blocks. A node that does not say the word, the Go program among them, is answered as before, and a Go node that hears the word or the new message lets it pass (`PORTING.md`, follow-up 57). |
| 174 | added | Three keys can share an address, and two of them spend its coins. Not in any release yet. A network must name a height for it (`Network::shared_addresses_from`): the CVN Testnet names block 1 (Nikola, 14 December 2026: "from the beginning"), the development network block 4,000 (Nikola, 16 December 2026, with that network at block 3,815, so that it is rehearsed there without beginning it afresh; a release from before v5.0.0-rc18 refuses the first block that holds such a transfer). The development network as the Go program has it (`Network::devnet_as_go`) names none. The identifier is of what is signed, so the three pairs of signers give one transfer three writings with one identifier; a node keeps the one it was given first. The CVN Testnet as the Go program has it is `Network::cvn_testnet_as_go` (neither this rule nor plain sizes). The address is `CVN_`, the first 20 bytes of the SHA-256 hash of `CVN shared address v1|` and the three public keys in rising order with a bar between, and the checksum, each key a point of the curve; it looks like any other and is paid like any other, by the Go program too. A transfer that spends its coins has version 2, the three keys in `public_key` as the address is made from them, and in `signature` three places with a comma between, two of them holding a signature of the transfer's identifier by that place's key and the third empty. Everything else about it is an ordinary transfer's. To the Go program, and to this one on a network that names no height or below the height, version 2 is a version nobody knows: a block that holds such a transfer is refused, and a node does not keep one waiting for a block below the height. So the Go program cannot follow a chain that has used the rule. Where a network has such addresses, and only there, the text wallet's menu has a line more than the Go program's (7, with Exit at 8), the window a panel more and seven calls more, and `cvn_sign` five commands more, among them combining and renewing the address's coins, each one transfer that pays nobody and that a second holder sends, giving to another address in the same transfer, and beginning again with a fee a renewal that the wallet sent and no miner took; on the networks of today the menu and the window are as they were (`PORTING.md`, follow-up 58). |
| 175 | mended | A wallet does not believe a node's list of an address's coins that names one coin twice, or a coin with a place below nought or a name over 200 characters: it goes to the next node, and if none gives a better list it says the list cannot be right and sends nothing. The Go wallet takes such a list, counts the coin twice in what it shows as ready to spend, and can build from it a transfer no node takes. A coin with no name at all (a `null` in the list) is left as the Go wallet has it, since its recorded answers count one as a coin of nothing. The third round of outside review, part R10, F-06 (`a_list_that_names_a_coin_twice_or_a_coin_none_could_spend_is_not_believed`). Nothing of this is in the Go program |
| 176 | mended behind a height | The CVN Testnet, which has not started, names block 1 for the published RandomX and for the root of a block's transactions, as the development network has since 12 December 2026 (`Network::cvn_testnet`). The third round of outside review, part R13, found that with RandomX as the Go program made it a key block can draw a divisor of nought (about one key in 17,000,000), for which no programs can be made, and the chain stops for good when that key comes into use 101 blocks later; and that a divisor that is a power of two (about one key in 530,000) has the work server turn outside miners away for 1,920 blocks. Nothing held the Testnet to the Go program's blocks: it already had plain sizes and shared addresses from block 1. Decided on Nikola's "fix all" of 15 December 2026, and his to take back. `Network::cvn_testnet_as_go` names none of the four. Tests: `the_test_network_names_its_first_block_for_plain_sizes_and_for_the_published_randomx`, `the_test_network_names_height_one_for_the_root` |
| 177 | mended | A node that no other pushes blocks to, after a call it made failed or was hung up on, looks at the others' chains every 5 seconds whether or not it was told anything; the Go node looks every 60 unless it was told `RELAY_PLACE:none`, which a caller turned away at the 600 places is never told, by either program. A node with a good record that asks to be pushed blocks when all 256 places are taken is given the place of one without, which is told `RELAY_PLACE:none`; the Go program keeps the first 256 for ever. The third round of outside review, part R11, C-01 and C-02 (`PORTING.md`, follow-up 59) |
| 178 | mended | The pool's work server goes on after a passing error from accept, asks a caller's place before it starts a thread for it, holds one list of the waiting transfers for all its jobs, counts an answer to easier earlier work as a share only if it meets what is asked now, and holds its table of answers without work to its room. Shares that come in the same second are written into the record together, without the record held, and are refused while 20,000 wait to be written; payments are written at once, as before. The record's check reads the transfer a payment holds, a payment whose block was replaced is not settled when the record cannot be told so, a restore that can make neither of its moves keeps its working copy, and putting back a copy tells the owner to wait two hours before paying. The Go pool writes each share at once, under the lock, and does none of the rest. Part R11, W-01 to W-05 and R-01 to R-04 |
| 179 | mended | The paying command shows every transfer, the coins it spends and every address it pays before it asks for a YES; signs no payment whose change is below nought or too small to be a coin, no combining below the smallest coin, and no run that spends a coin twice; takes a transfer as sent only on an answer of 200; answers on its port only a request that names this machine and the port as its host and carries no header a web server in front would add; opens a password file once and reads 4096 bytes of it at most; and wipes what is typed and the key's bytes. The Go command does none of these. Part R11, P-01 to P-06; what answers on the pay port is still not proved to be the pool's own node |
| 180 | mended | A machine mining at a pool reads a line of the fast miner only as the fast miner writes it, from its time stamp to its end, counts "unknown or expired job" as late, holds what it remembers having said to 1,000 entries, and tells an answer cut off on its way from one too long. The pool's `/pool.json?address=` is answered from the reading of the record kept for 5 seconds, its window share is never over 100, its page for a person is written once for each reading, says where the addresses it cannot list are, and counts as miners (`miners_connected`, and `workers` in `stats.json`) only the connections that have had a share taken; the Go pool counts every connection that logged in. Part R11, M-01, M-02, G-01, G-02 |
| 181 | mended | A worker of the built-in miner claims the block after one newest block, by its height and the identifier of the block it stands on, and the claim is over once the block is placed or refused; a worker whose block was refused gives the claim back only if it is still its own. The Go program's claim is of a height alone, never lowered, and given back whatever it is by then, so that when the newest block gives way to a lower one its workers throw away every block they find. Part R12, F-01 and F-02 |
| 182 | mended | A key's programs made into the processor's own code are held for good in memory changed over to run only, with no place kept where they could be written; the Go program keeps them in memory that can be written and run at once. No hash changes. Part R12, F-03 |
| 183 | mended | In a full table of blocks being fetched, a block that came to nothing gives way first and the address that began it waits 30 seconds for a place, and a seed or an address with a good record is given the place of one that is neither; an announced block that has not come is followed for 3 minutes at most from when it was first asked for. Blocks sent whole are held 32 at a time, 4 for one address and 32 MiB in all, and placed in turn by one thread for each address; at most 2 from one address are kept waiting for their parents. The Go program keeps a fetch until 30 seconds after it was last asked, does not look at a seed there, starts a goroutine for every block sent whole, and keeps 2 for one parent and 64 in all. Part R13, N-01, N-11, N-12 |
| 184 | mended | A node gives back the first port when its router grants it and refuses the second (by UPnP, PCP and NAT-PMP), listens for the word to end from before it first asks the router, hears it between the steps of asking and in each wait, gives the two ports back at the same time, on Linux gives them back when its terminal is closed too (one started with `nohup` pays that no heed, as before), and when it falls over waits its moment for them before it ends with 2. The Go program does none of these (and closes no ports at all: number 166). Part R13, N-07 |
| 185 | mended | A restore of the chain file reads the backup once, into its working copy beside the chain file, checks that copy and puts it in place, refuses a backup whose size or time changed meanwhile or that is named as one of the check's own scratch files, and keeps `.restoring` when it can make neither of its moves. The working files of a backup and of a restore are made new, so that a link already lying under their name is taken away and not written through. Part R13, N-08, N-09, N-16 |
| 186 | mended | A settings file that is there and cannot be read stops the start and says why; the Go program takes it for no file. Each node listed under `static_mesh_seeds` must be HOST:PORT, at most 64 of them, or the file is a mistake that changes nothing; one on the machine's own link (169.254.0.0/16, fe80::/10) or at no address is not called, and the owner is told; a bare name no longer stands in for the seeds. `"mining": false` written as JSON's false switches mining off. `"xmrig_path"` must be a whole path on this machine; a path from the folder the program was started in, a shared folder of another machine and a device are refused, and nothing is run. A new mining address is saved by a new file moved into place. The Go program takes any of these as they come. Part R13, N-03, N-10, N-17, N-18 |
| 187 | mended | `/supply` and `/network` find their kept figures by the newest block's identifier before any block is read, and an address from outside has an allowance of them; the network's speed is the work of the blocks after the oldest over the time between; the next halving is the first block whose reward is halved; and what sweeps set aside is given as unknown after a count that could not be finished, until one is. A node started `--private` does not ask GitHub for a newer release, an answer cut off at the limit is not taken for the list, and `CVN_NO_RELEASE_CHECK` set to a word for no leaves the asking on. These pages and the release check are this program's own (numbers 167 and 169). Part R13, N-02, N-05, N-06, N-13 to N-15, N-24 |
| 188 | mended | The paying command and the pool's port prove their messages to each other with a key the pool's node makes beside its record (`pay_port.key`, its user's alone; on Windows it takes nothing from its folder and its owner alone may open it) and keeps: a request without its proof is not answered, and nothing is prepared, taken or given back for it; an answer without the node's proof is not believed, and the command signs nothing, and nothing more, on it, nor once a signed transfer gets no answer it can read. A request carries the time it was sent (`X-CVN-Pay-Time`), which its proof covers: the node refuses one sent more than 60 seconds from its own clock, keeps in mind the numbers used once of the proved requests it took in that time (at most 4,096) and refuses one it took before, and refuses a request without a number used once, a time and a proof as the command writes them before it reads what the request holds. The node uses no key file that is a link, no file or no key, and on Linux and macOS none that is another user's or that others may read or write, and says why. The command reads the key from `--pay-key-file`, or from the folder it is run in, and uses none that is a link, no file, or open to other users of the machine. Run by the timer, it says the pool is not running, and ends with 0, only where nothing listens on the port; where something takes the call and gives no answer, it says the port is held and ends with 1. The pool's install script gives the paying service the key and starts its timer again only once the key is there. Go's paying command believes whatever answers on the port, and Go's pay port answers any program on the machine; neither has a key, and the Go program sees nothing of this (both ends here come from one release). Part R11, P-01; the fourth round of outside review, part R14 (R14-1 to R14-6) |
| 189 | mended | A pool's address, given with `--pool-mine` or as `"mine_at_pool"` in `miner_config.json`, is refused before the pool's page is asked for and before either miner starts if no pool can be there: on the machine's own link (169.254.0.0/16, fe80::/10), no address (0.0.0.0, ::), one many machines listen on together (224.0.0.0/4, ff00::/8) or 255.255.255.255, an IPv4 address written in the `::ffff:` form too. The owner is told the rule and where the address was given, and the program ends with 3, as for any pool's address it refuses (number 170). A name is looked up once, at the start, and refused, with the name and the number, if any number it stands for is one of these, save an IPv6 link-local one (fe80::/10) when the name stands for another a pool can be at, as a machine on the owner's own network may answer for its name with both (part R15, L-1); one that cannot be looked up is mined at as before, and none is looked at again. A pool on this computer (127.0.0.0/8, ::1) is mined at with "📍 The pool is on this computer (ADDRESS).", one on the owner's own network (10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 100.64.0.0/10, fc00::/7) with "📍 The pool is on your own network (ADDRESS), not on the internet."; any other with nothing more said. There is no switch to take the refusal back. The Go program takes any address and says nothing of it (`pool_mine_place` in `start\chosen.rs`). Part R13, N-19 |
| 190 | added | Where `CREDENTIALS_DIRECTORY` names a folder, as systemd names the one it hands a service its files in (`LoadCredential=`), the paying command reads the pool's saved key (`wallet_key.json`), its password (`password`) and the key the pool's node keeps (`pay_port.key`) from there. `--password-file` and `--pay-key-file` still name other files in their place. A password read from there is a run by a timer, as one read from `--password-file` is, and is held to the same checks, but for one thing: a file taken from there by default may be read by its group where the folder is one systemd made (under `/run/credentials/`, its links followed, giving nothing to others), since systemd grants the passing user its copies through an ACL and such a file reads 0440; any right for others, or a group that may write, is still refused, and in any other folder the file is its owner's alone. Where the machine gives the folder's path with every link followed (Linux and macOS), the three files are read through that path, the one judged, and not through the name given (the fourth round of outside review, part R16, F-5). A name that is not a folder is said and passed over. The pool's install script has systemd hand the three files to the paying service, which runs as a passing user (`DynamicUser=yes`) on systemd 247 and later. The Go program reads the saved key from the folder it is run in and the password from the file named, and its paying service runs as root. Part R11, the install scripts, decided by Nikola on 15 December 2026 |
| 191 | mended | A share's line from the fast miner is counted when it ends with more than one carriage return, as the fast miner writes on Windows into a pipe ("\r\r\n"): every carriage return at the end of a line is taken off, where one was (`pool_mine.rs` and `fast_miner.rs` in `start`). The Go program looks for its patterns anywhere in a line, so it was never caught by this. |
| 192 | mended | A machine asked to mine at a pool, with `--pool-mine` or `"mine_at_pool"` in `miner_config.json`, is not told "This network has no seeds. To join other machines, start every one with --seeds HOST,HOST,...": it starts no node and joins no other. The Go program says it to every machine on a network without seeds (`run.rs` in `start`). Every other screen is as it was. |
| 193 | faster | A pool checks a miner's share first with the key's programs made into the processor's own code (`Proofs::hash_quickly` in `proofs.rs`, `submit_share` in `work_server.rs`), and takes the share on that answer where it carries the work; a share that answer finds short is checked again the plain way, and only the plain way refuses one, as for a block. Answers worked out so are not kept. The Go program checks every share the plain way. On the project's pool, of one core, a share took 1.4 seconds the plain way (17 December 2026); on the project's machine one share takes 60 ms so against 372 ms, with the same hash. `CVN_NO_JIT` gives the plain way throughout. |
| 194 | faster | A share that also carries a block's work keeps the quick answer it was taken on, so that the block is placed on it and not worked out again the plain way (`Proofs::keep_for_a_block` in `proofs.rs`, `submit_share` in `work_server.rs`). An answer is kept only where it meets the block's difficulty, as the answers worked out ahead for a download are; a block is refused for its proof by the plain way alone. Release candidate 20 worked the block's proof out again the plain way: on the project's pool, of one core, a share that found a block was answered about 1.4 seconds later than in release candidate 19. Undone by number 196. |
| 195 | added | The wallet in a window's shared-address panel, which the Go window does not have, says where a holder's key goes: an empty key field is refused with words that name the field at the top of the panel, and the cursor is put there; the field says it serves steps 1, 3 and 4 and is cleared after each use; steps 3 and 4 say whose key they sign with. It said only "Enter the private key you are signing with." (`App.svelte`; follow-up 65). |
| 196 | mended | A block a pool's miner finds is placed only once its proof is worked out the plain way, on a thread of its own, while the miner is answered and its next shares are taken (`place_beside` and `pool_block_found` in `work_server.rs`). Number 194 is undone by this: a quick answer is kept for no block. If the plain way does not confirm the block it is not placed or written into the pool's record, and the owner is told. The Go program works the proof out the plain way too, and answers the miner after the block is placed. |
| 197 | mended | An answer to work given before a pool asked its miner for more (the third round of outside review, part R11, W-02) is told "stale job: this miner is asked for more now" on the plain way's word alone: the quick answer is held against what the miner is asked for now, and one that falls short is checked again the plain way (`submit_share` in `work_server.rs`). The Go program has no quick answer. |
| 198 | added | A pool reads the hash a miner sends with its nonce (`result`, as mining software sends it). Where that hash carries the block's work and the quick answer does not, the share is checked the plain way, which alone says whether it is a block (`submit_share` in `work_server.rs`). What the miner sends is never believed: it is only a reason to look. The Go program does not read `result`, and needs no such look, since it checks every share the plain way. |
| 199 | mended | An address refused for a while, for too many answers without the work, is refused on the connections it holds already too: its next answer is told "refused for a while: too many answers without the work", nothing is checked, and the connection ends (`converse` and `submit_share` in `work_server.rs`). The Go program refuses it new connections only, and goes on checking what the others, 31 at the most, hand in. |
| 200 | mended | A pool checks no more shares at once than the node may use cores, and of the addresses that wait the one that had a turn longest ago goes first (`turns.rs`, `submit_share` in `work_server.rs`). A share whose work is out of date by the time its turn comes is told so and not checked. A block found is checked without waiting for a turn. The Go program checks as many at once as are handed in, each on its connection's thread. |
| 201 | mended | A pool checks and places one found block at a time, and a block whose place is taken by then is let go without a check (`pool_block_found` in `work_server.rs`; number 196 checks each on a thread of its own). Its share counts as before. The Go program checks each found block on its miner's connection, as many side by side as are found. |
| 202 | added | The CVN Testnet names its start: Bitcoin block 982,000, and 20 December 2026, 00:00 UTC, as the earliest date that block's header may carry (`CVN_TESTNET_BITCOIN_HEIGHT` and `CVN_TESTNET_NOT_BEFORE` in `network.rs`). A node started there waits for that block; before, it stopped and said the network had not been scheduled. The Go program never named a start: there the network is unscheduled for good, and what is held to its answers keeps it so (`Network::cvn_testnet_as_go`). |

Number 84 is mended in its first part only, and the capital hex and the
`null` request are kept as harmless. Numbers 29, 30, 50, 72 and 77 are kept
on purpose, for the reasons in the table. The Go program has none of these
mends. The ones that change what nodes say to each other or accept from
each other wait until it is frozen (the rows that say so), and the two rule
mends wait for a height.

Numbers 95 to 108 were found while porting the start of a node, by
asking the Go program and by a reviewer's reading. Those that can be
asked of the Go program without a node being started are in
`start.json`; the others are done the same way in the Rust code. All are
kept when they were found, but for the order in number 104. The table
above says which are mended now.

Number 109 was found when the backups were ported, by a reviewer's
reading of the two programs. The Rust program never did it.

Numbers 110 and 111 were found when the text wallet was ported, on 5
December 2026: 110 in the writing, 111 by the scripts the Go menu was run
through (`wallet_menu.json`, which holds what the Go program does in both).

Number 112 was found on 6 December 2026, when the wallet in a window was
built: a fault put into the Rust window on purpose went unseen, and the
script written to catch it showed what the Go window does. Numbers 113
and 114 were found the same day by a reviewer's reading of the two
programs.

Numbers 110, 111 and 113 were put to Nikola on 6 December 2026, and he
said to mend them. Number 110 stays as it was done, and 111 and 113 were
mended that day.

Numbers 85 to 94 were found while porting what a node makes of a block or
a transfer from another node, by asking the Go program and by a
reviewer's reading. 85, 86, 87, 90 and 94 are in `arrivals.json`; the
others are done the same way in the Rust code. All ten were kept when they
were found.

Numbers 82 to 84 were found while porting the work server, by asking the
Go program, and are in `work.json`. All three were kept when they were
found.

Numbers 78 to 81 were found while porting where Bitcoin's headers come
from, by asking the Go program, and are in `fetching.json`. All four were
kept when they were found. Number 78 is the only one a person running a
node could meet.

Numbers 76 and 77 were found while porting how Bitcoin's headers are
followed, by asking the Go program, and are in `bitcoin_following.json`.
Both were kept when they were found, and both are kept still.

Numbers 70 to 75 were found while porting what a node answers over HTTP,
by asking the Go program, and are in `pages.json` (of number 73, the
refusal while four lists are being made is held by a test worked out by
hand). All six were kept when they were found: the Rust pages then
answered the same.

Numbers 67 to 69 were found while porting the transfers a node keeps
waiting, by reading and by asking the Go program. All three were kept when
they were found.
Number 69 is in `waiting.json` ("a network that does not sweep"); 67 and
68 are done the same way in the Rust code and have no test of their own.

Numbers 63 to 66 were found while porting the pass that changes the
chain: 63 and 64 by asking the Go program, 65 and 66 by reading. All four
were kept when they were found. Numbers 63 and 64 are in `pass.json` ("a pass gives up
comparing when blocks keep arriving", and "a block that breaks a rule
after sound ones leaves the sound ones in place"). Number 66 is held by
a test worked out by hand, which spoils one record of work in the node's
file. Number 65 has no test of its own.

Number 62 was found by the reviewer of whom a node catches up from, by
reading, and was kept when it was found. It is in `sync.json` ("nobody
listens").

Numbers 52 to 57 were found while porting private and public nodes and
the connections a node keeps, by asking the Go program and by reading.
All six were kept when they were found. Numbers 52, 55 and 57 are in `uplink.json` or
`mesh.json`; 53, 54 and 56 are held by tests worked out by hand.

Numbers 58 to 61 were found by the reviewer of that piece, by reading.
The Rust program then did as the Go program does in all four, and none had
a test of its own. Number 58 lets a stranger hold a node's connections, and
number 59 lets a node's memory grow without end: both are worth mending
in whichever program is run, and both change only what a node does by
itself, not what nodes say to each other.

Numbers 48 to 51 were found by the reviewer of how a block and a transfer
travel, by reading. The Rust program then did as the Go program does in all
four. Number 51 is held by a test worked out by hand. The other three
have no test of their own: the code is the Go program's, line for line,
and no test would fail if one of them were mended by mistake.

Numbers 42 to 47 were found by reviewers (reviews R1, R2 and R3, and
the review of the mends). The Rust program then did as the Go program does
in all six. For numbers 46 and 47 it did not until each was found: it
read such numbers truly, and so took a transfer the Go program refuses
and refused one it takes. Both rest on the Go library of the version the
Go program is built with. A later Go that read numbers otherwise would
change which transfers are valid.

Numbers 35 to 41 were found while porting what a node remembers of
addresses, by asking the Go program, and are in `standing.json`; number 37
was found by reading and follows from the answers there.

Numbers 27 to 30 were found while porting storage, by reading the Go code,
and were kept when they were found. Each was held by a translated Go test or one added beside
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
| `uplink.json` | Private and public nodes, and the connections a node keeps: which of the two a node is and what it says of itself, the marks of a private node, whom a node trusts and may call under seven settings, the list it passes on, whom it calls back, and eighteen conversations with a Go node on a connection that node opened itself, with what it holds after each message | 2,266 answers |
| `pass.json` | A pass that compares a node's chain with another node's: 48 cases with everything needed to play each again (the blocks the node held, each other node's blocks and how it answered, blocks a neighbour handed over meanwhile, what was spoilt in the node's own file), and after each of 58 steps the newest block, the work, what the owner was told, which nodes were set aside, excused and remembered, the bookkeeping of a download, and how often each node was asked for what | 983 answers |
| `waiting.json` | The transfers a node keeps waiting: 400 lists of made-up waiting transfers with what a miner chose from each, and six scripts of 102 events on small chains (transfers offered, time passing, blocks stored and taken off) with what the node said and held after each | 400 choices of 3,325 transfers, and 408 answers |
| `pages.json` | What a node answers over HTTP: a chain of 13 blocks, and then 661 events in order. 359 are requests handed to the pages, with the status, headers and body of each answer; 248 are requests sent down a real connection, with every byte that came back but the date; and 54 are the changes made between them (blocks stored and taken off, addresses refused, coins written straight into the file, races noted) | 607 answers |
| `bitcoin_following.json` | Following Bitcoin's headers: 14 starting blocks with whether each is taken, and 11 scripts of 56 runs of headers of a small made-up Bitcoin, with what the chain did with each run and what it holds at 26 heights afterwards | 96 answers |
| `fetching.json` | Where Bitcoin's headers come from: 51 texts as Go reads them, 34 counts, 7 messages written and 18 read, 58 pages of blocks from an explorer, 37 computers that send what they are told to, with what the program wrote to each and made of its bytes, 10 scripts of 47 rounds of a follower with a computer and an explorer that stand in, and 29 times one block was asked of several explorers that were let answer in a given order | 281 answers |
| `anchor_wait.json` | Waiting for the anchor: 15 scripts of 40 phases, with what a waiting node printed in each and how its network stood when the wait was over, 11 looks of the watch afterwards, and 28 anchors settled before a node starts, from the command line and from the file | 79 answers |
| `miner.json` | What a miner decides before it tries a nonce: 117 moments a halving for a late block begins, 11 waits for the clock, 1,800 choices of whether to hold back, 576 states of the miner's window, 8 averages, 13 steps of a hold set and lifted with what the owner was told, and four scripts on small chains with 20 blocks a miner built and 238 dates it gave them | 2,783 answers |
| `work.json` | The work server: 13 conversations of 276 steps with a Go node on a chain that mines with RandomX, with every line it sent (the mining blob written as `<blob>`), whether it hung up, the miners connected, the node's height and what the owner was told after each step; and 552 calls to the limits on connections and on answers without the work | 760 answers compared (one conversation is not yet played) |
| `arrivals.json` | A block or a transfer from another node: 36 scripts of 91 steps on small chains, two of them on a chain that mines with RandomX, with the newest block, who is refused and who has a good record, the races counted, whether a pass was asked for or a block noted as missed, what was passed on, what is kept for a parent and what the owner was told after each step; and 57 answers to whether a block carries bad work | 1,547 answers |
| `start.json` | The start of a node: 97 settings files with what the Go program reads from each, what it says is wrong with it, and the file after an address was saved; 60 command lines with what each of ten questions makes of them; 77 texts given as a pool's address with what is made of each; 17 choices of network; 48 runs of the Go program itself that end before a node is started, with the screen, the log and the answer of each; the rule for joining and nine runs of it; and the window's figures and 17 drawings of it | 325 cases, and the window |
| `lock.json` | The lock on a saved key: 31 locks of the Go program's own lock with the salt and the nonce given, and 51 openings, with what each gave to the byte | 82 answers |
| `proxy.json` | Which proxy Go's web client asks a web address through, for 32 settings of `HTTP_PROXY`, `HTTPS_PROXY` and `NO_PROXY` and 19 addresses | 608 answers |
| `explorers_only.json` | A node that follows explorers alone when blocks are replaced: every page an explorer serves of a made-up Bitcoin chain at three moments, and how far the Go program follows at each. Here the Rust program does better on purpose, and the file says what the Go program does | 3 moments, 233 pages |
| `recovery.json` | Recovery words and the saved key: 92 keys, 2,362 sets of words, 717 things a person may type with and without a key saved, 36 keys saved, 31 files written and 129 read, with what the Go program made of each | about 3,300 answers |
| `sync.json` | Whom a node catches up from, and how it asks: the nodes an owner names, the blocks a node sends in one answer, how much of its own chain a node may replace, sources set aside and remembered, the nodes a pass may ask in their order, which is chosen, where two chains part, the seeds that hold a block, and what a node makes of 66 answers another node gives over HTTP | 1,446 answers |
| `long_numbers.json` | Numbers with a fraction or an exponent written at great length, each as the size of a transfer in a message that holds nothing else: whether the message is read, and the number bit for bit. Exponents round every figure at which a reader stops counting, and numbers at, just above and just below twelve half-way marks, written with 700 to 5,000 digits | 860 numbers |
| `edges.json` | Edges of the reader of messages and of the signature check that no test tried until a reviewer put faults into the Rust rules and found them unnoticed: a list given again after an empty one, bytes that are not letters inside a text, a character written in two halves that do not go together, one list item more than a message of its length or a block of the largest size may hold, and a signature whose key has a number written below nought | 45 messages, 13 signatures |
| `wallet.json` | Giving, and choosing which coins a wallet moves, on seven sets of settings: 2,009 texts typed as a gift with what each comes to, 200 pairs of gift fields with what the two come to, 40 sentences shown before a gift is sent, 609 transfers with a gift (236 built, with their coins, outputs, fee and identifier, and 373 refused), 27 plans of combining and 42 of renewing, 14 soonest dates, 62 numbers of blocks told to a person, and 94 lists of coins with what a wallet says of their dates | about 3,100 answers |
| `wallet_menu.json` | The text wallet's menu: 351 scripts of what a person types (eight of them in bytes that are no text), each with the files in the folder beforehand and what two stand-in nodes answer, against every byte the Go menu printed, the 2,208 questions it put to the nodes in their order, the 127 transfers it handed in (without their signatures), and the files it left | 351 scripts, 4,665 answers |
| `wallet_proxy.json` | What Go's web client sends a web proxy when a wallet asks a seed for a page or hands it a transfer, byte for byte, and what it makes of the proxy's answer: an answer in pieces, too short, too long or none, a proxy that wants a name, and a page that is elsewhere, up to ten times | 37 cases, 61 requests |
| `wallet_window.json` | The wallet in a window: 232 scripts of the seven calls its screen makes (the newest block, a balance, sending, a gift, the figures before a gift, renewing, combining), each with the files in the folder beforehand, the command line, how far the machine's time is from UTC, and what two stand-in nodes answer, against what each call gave back, the 473 questions put to the nodes in their order, the 112 transfers handed in (without their signatures), and the files left | 232 scripts, 426 calls, 2,529 answers |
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

The answers about private and public nodes and the connections a node
keeps (about seventy seconds; two of its conversations wait fifteen
seconds for a hello):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteTheUplinkAnswers$' -count=1 ./node/

That tool is `node\answer_key_uplink_test.go`. It is run by itself, like
the two before it.

The answers about whom a node catches up from (two seconds):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteTheSyncAnswers$' -count=1 ./node/

That tool is `node\answer_key_sync_test.go`, run by itself like the others.

The answers about a pass that changes the chain (about two and a half
minutes; one case mines 640 blocks), and about the transfers a node
keeps waiting (eight seconds):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteThePassAnswers$' -count=1 ./node/
    go test -tags answerkey -run 'TestWriteTheWaitingAnswers$' -count=1 ./node/

Those tools are `node\answer_key_pass_test.go` and
`node\answer_key_waiting_test.go`, each run by itself like the others.
In the first, the other nodes are web servers of the tool's own on this
machine, and the file has each server's name between `<` and `>` wherever
its address would stand. The Go program reads its clock to say how long a
transfer has waited; in the second, time passes when the tool moves every
moment the program has noted back by so many seconds.

The answers about what a node answers over HTTP (a few seconds):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteThePagesAnswers$' -count=1 ./node/

That tool is `node\answer_key_pages_test.go`. It starts a web server of
the Go library on this machine, on a port the system gives it, and talks
to nothing else.

The answers about following Bitcoin's headers (under a second):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteTheBitcoinFollowingAnswers$' -count=1 ./node/

That tool is `node\answer_key_bitcoin_test.go`.

The answers about recovery words and the saved key (about ten seconds):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteTheRecoveryAnswers$' -count=1 ./node/

That tool is `node\answer_key_recovery_test.go`. It uses keys made up for
it and a saved-key file in a folder of its own; it reads no real wallet.

The answers about a block or a transfer from another node (about a
minute):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteTheArrivalAnswers$' -count=1 ./node/

That tool is `node\answer_key_arrive_test.go`. It gives the node nobody
to catch up from, and talks to nothing but this machine.

The answers about the lock on a saved key, about proxies, and about a
node that follows explorers alone (a second each):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteTheLockAnswers$' -count=1 ./node/
    go test -tags answerkey -run 'TestWriteTheProxyAnswers$' -count=1 ./node/
    go test -tags answerkey -run 'TestWriteTheExplorersOnlyAnswers$' -count=1 ./node/

Those tools are `node\answer_key_lock_test.go`,
`node\answer_key_proxy_test.go` and
`node\answer_key_explorers_test.go`. The second starts this test
program again once for each setting, since Go's client reads the
environment once; it uses nothing outside Go's own library. None of
them talks to anything but this machine.

The answers about the work server (about a minute):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteTheWorkServerAnswers$' -count=1 ./node/

That tool is `node\answer_key_work_test.go`. It mines with the Go
program's own RandomX and talks to nothing but this machine.

The answers about what a miner decides (about ten seconds):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteTheMinerAnswers$' -count=1 ./node/

That tool is `node\answer_key_miner_test.go`.

The answers about where Bitcoin's headers come from (about twenty
seconds), and about waiting for the anchor (about seventy seconds, because
the program tells its owner how a wait stands once a minute, and a minute
is let pass):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteTheBitcoinFetchingAnswers$' -count=1 ./node/
    go test -tags answerkey -run 'TestWriteTheAnchorWaitAnswers$' -count=1 ./node/

Those tools are `node\answer_key_fetch_test.go` and
`node\answer_key_anchor_test.go`. A computer on the Bitcoin network and
block explorers are played by the tools on this machine, and nothing else
is talked to.

The answers about numbers written at great length (a second or two):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteTheLongNumberAnswers$' -count=1 ./node/

That tool is `node\answer_key_numbers_test.go`.

The answers about edges no test tried (under a second):

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteTheEdgeAnswers$' -count=1 ./node/

That tool is `node\answer_key_edges_test.go`.

The answers about the start of a node (about a second). It starts the Go
program itself, as a copy of the test program, for the cases that end
before a node is started; none opens a port or a chain file:

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteTheStartAnswers$' -count=1 ./node/

That tool is `node\answer_key_start_test.go`.

The answers about the wallet (about four seconds for both). The second
runs the Go program's own menu, with what is typed read from a pipe and two
web servers on this machine standing in for nodes; no real node, key or
folder is touched:

    CVN_ANSWER_KEY_DIR=E:/cvn_rust/vectors
    go test -tags answerkey -run 'TestWriteWalletAnswers$' -count=1 ./node/
    go test -tags answerkey -run 'TestWriteWalletMenuAnswers$' -count=1 ./node/
    go test -tags answerkey -run 'TestWriteWalletProxyAnswers$' -count=1 ./node/
    go test -tags answerkey -run 'TestWriteWalletWindowAnswers$' -count=1 ./node/

Those tools are `node\answer_key_wallet_test.go`,
`node\answer_key_wallet_menu_test.go`,
`node\answer_key_wallet_proxy_test.go` and
`node\answer_key_wallet_window_test.go`. The third puts up a stand-in for a
web proxy on this machine and names it in `HTTP_PROXY` for the length of
the test; no real proxy and no real seed is asked. The fourth calls the
seven functions of the Go program's `App` as its screen calls them; it
opens no window, and sets the machine's time zone for the length of each
script.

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
- A block dated just ahead of the clock in a pass (121 to 240 seconds),
  the five minutes a pass may take, and two passes at once. The Go
  program reads its own clock and cannot be asked. They are tried by
  tests worked out by hand (`crates\cvn-node\tests\by_hand.rs`).
- A node asked down an open connection as the source of a pass. The Go
  tool's sources are all web servers. The questions down a connection are
  in `relay.json` and `mesh.json`; that such a source earns a good record
  for blocks fetched from it and stored is read from the code and has no
  test yet.
- A node's own file found damaged. No answer file tries it: the Go tool
  would have to damage its database as it goes. It is tried instead by the
  Go program's own tests of a damaged file, translated
  (`crates\cvn-store\tests\go_storage`), and by tests added beside them.
- Following Bitcoin's headers from one block to the next.
- A reward transaction whose fee field is not a number.
- The text wallet at a real terminal: that a key typed is not shown. The
  Go tool types from a pipe, where there is nothing to hide. That the
  Rust wallet asks for the typing to be hidden at every question for a
  key, the words or a password, and at no other, and has it put back
  each time, is held by a test of its own
  (`crates\cvn-wallet\tests\by_hand.rs`) and in every script of the
  replay; that the terminal then hides
  it is read from the code of both programs and has no test.
- That the files of a saved key and of the notes of renewals are written
  so that only their owner may read them (mode 0600). The tests run on
  Windows, which has no such mode; it is read from the code.
- The wallet through a SOCKS proxy, or through a proxy reached over TLS.
  Both are left to the web library, and no test asks through one.
- A transfer handed to a real node by the Rust wallet. The stand-in nodes
  of `wallet_menu.json` take whatever is handed in; that a node takes a
  Rust wallet's transfer rests on the rules' own check of it
  (`check_transfer_standalone`), which the replay runs on every one.
- Of a block that arrives from another node: the wait for a parent that
  never comes (eight seconds), what is done when a pass begins between
  two lines, and a rival found sound that the disk then refuses. The
  first is tried by a test worked out by hand; the other two by none.
- A node that is remembered or forgotten because of what came down a
  connection it opened. The Go tool's connections are all to this
  machine, and a node never remembers its own machine. It is tried by
  tests worked out by hand.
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
- `sync.json` was written twice from the same code, at the Go commit
  `9d14634`, and came out the same, byte for byte, both times cases were
  added to it.
- `pass.json` was written twice from the same code, at the Go commit
  `9d14634`, and came out the same, byte for byte, each of the four times
  cases were added to it or its heading was put right. Where two nodes
  would have claimed the very same work, the tool gives one of them a
  shorter chain: between such two the Go program takes whichever answers
  sooner, which changes from run to run.
- `waiting.json` was written twice from the same code, at the Go commit
  `9d14634`, and came out the same, byte for byte. Every script is
  written so that only one transfer at a time has waited too long: of
  several the Go program lets go whichever its table gives first.
- `pages.json` was written twice from the same code, at the Go commit
  named in it, and the two files are the same byte for byte.
- `bitcoin_following.json` was written twice from the same code, at
  the Go commit named in it, and the two files are the same byte for
  byte.
- `recovery.json` was written twice from the same code, at the Go commit
  named in it, and the two files are the same byte for byte.
- `arrivals.json` was written twice from the same code, at the Go commit
  named in it, and the two files are the same byte for byte. Every
  duration in a sentence is written as `<seconds>`.
- `start.json` was written twice from the same code, at the Go commit
  `9d14634`, and came out the same, byte for byte, each of the three
  times cases were added to it. `uplink.json` was written again on 4 December
  2026 with the lines "Block #N was announced by X; asking for it." kept,
  which its tool had left out while the Rust program did not say them:
  the tool as it was gave the file as it was, byte for byte, and the tool
  as it is adds those lines and nothing else (two of them).
- `lock.json`, `proxy.json` and `explorers_only.json` were each written
  twice from the same code, at the Go commit named in them, and the two
  files are the same byte for byte. The proxy answers were first asked
  another way (of the package Go's client is built on) and came out the
  same.
- `work.json` was written twice from the same code, at the Go commit
  named in it, and the two files are the same byte for byte.
- `miner.json` was written twice from the same code, at the Go commit
  named in it, and the two files are the same byte for byte.
- `fetching.json` was written three times from the same code, at the Go
  commit named in it, and the three files are the same byte for byte;
  and twice more after ten texts and two look-ups were added for a
  reviewer's finding.
  `anchor_wait.json` was written twice, and the two are the same.
- `uplink.json` was written twice from the same code, at the Go commit
  `9d14634`, and came out the same, byte for byte. The port its
  conversations use changes from run to run, and the file has `<port>`
  wherever it would stand.
- `long_numbers.json` was written twice from the same code, at the Go
  commit `9d14634`, and came out the same, byte for byte, both times
  cases were added to it: 205 numbers after review R1, 860 after the
  review of the mends.
- `edges.json` was written twice from the same code, at the Go commit
  `9d14634`, and came out the same, byte for byte.
- `wallet_menu.json` was written four times from the same code, at the Go
  commit `9d14634`, and came out the same, byte for byte (the first
  three without the commit's name in them). Its transfers are dated as
  if the moment were a fixed one. It was written again on 6 December
  2026 with 17 scripts more, after the review of the wallet.
  `wallet_proxy.json` was written twice at that commit and came out the
  same, byte for byte, and then once more with five cases added, for
  faults put into the Rust wallet that no case had caught. `wallet.json` was written
  twice at that commit: the two are the same but for the dates and
  identifiers of its 236 built transfers, which bear the second each was
  signed in, so that file is not the same from one writing to the next.
- `wallet_window.json` was written twice from the same code, at the Go
  commit `9d14634`, and came out the same, byte for byte. Scripts were
  then added for faults put into the Rust window that no script had
  caught, and the file was written twice more and came out the same;
  every earlier script is in the new file unchanged.
  The replay signs each transfer again at the date written beside it.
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
