# What has been ported, and what has not

This is the reviewer's companion to `PARITY.md`. That file says what the Rust
program must match. This one says which parts of the Go program have been
written again in Rust so far, where each went, what was changed on purpose,
and how the result was checked.

It describes the Rust code as of 5 December 2026. The first answer files
were made from the Go program at commit `beae5f9`, and storage was written
against commit `e451ed9`, which differs from `beae5f9` in tests and guides
only. The later answer files were made at commit `9d14634`; each section
says which.

## What exists

Eight crates, and one program in a folder of its own beside them.

`crates\cvn-core`: the rules that decide what a valid block and a valid
transfer are. It opens no file and no connection.

`crates\cvn-store`: a node's chain kept in one file. It holds what the rules
read and write, checks the file when a node starts, and checks a copy of a
chain file. It decides nothing about any block: the rules do, reading the
file through it.

`crates\cvn-randomx`: RandomX, the proof-of-work hash, in the form a node
checks blocks with. It is the slow form, with 256 MiB of memory for a key
and about a quarter of a second for a hash alone, or about a tenth of a
second each for several worked out side by side (follow-up 2). The fast
form a miner uses came on 10 and 11 December 2026: the whole dataset,
and on x86-64 programs made into the processor's own code (see "Made
faster" under the built-in miner).

`crates\cvn-net`: how a node reaches the network. So far it holds five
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
"Networking" below). The fifth is private and public nodes, and the
connections a node opens and keeps to the seeds and to other public
nodes. So the crate lets connections in, serves them, makes calls, and
keeps its own connections open. It also holds whom a node asks when it
catches up with the network, and how it asks; and where Bitcoin's headers
come from: the few messages of Bitcoin's own network a node needs to ask
for headers, and the block explorers it asks when that brings nothing.

`crates\cvn-node`: the chain a node keeps, held still while it is changed,
and the pass that compares it with another node's chain and follows the
other if it proves more work. With it: the download when a node starts,
what a node does when its own file is in the way, proofs of work worked
out on several cores ahead of the rules, the transfers a node keeps
waiting for a block, and what a node answers over HTTP, with the web
server that answers. It also settles the anchor of a network that starts
from a Bitcoin block, waits for that block, and watches it afterwards. It
is the first crate where the rules, the chain file and networking meet.

There is a miner and a work server for miners of other makes. The node is
put together: what networking hears is joined to the chain a node keeps
(`joined.rs`, `arrivals.rs`), and a node is started as the Go program
starts one (`start`): what its owner chose is read, the chain file is
opened, the ports are opened, the node asks the other machines for their
first block, catches up, and mines, and its window is drawn.

`crates\cvn-miner`: the program itself, under the name the Go program is
built under (`cvn_miner`). It holds nothing but what hands the start of a
node the machine it runs on.

`crates\cvn-wallet`: the wallet. What it asks of nodes, what it does
with a key (send, give, combine, renew, renew again), its notes of
renewals, the file of a saved key, the menu of the text wallet
(`--wallet`), and what a window asks of a wallet (`window.rs`: the seven
calls of the Go program's `App`). It opens no connection itself: whoever starts it hands it
the way to ask a node. Which coins are chosen, how a gift is read and how
a transfer is built and signed are in `cvn-core`, where they are written
once. The crate uses `cvn-core` and nothing from outside that the node
did not already use, so the lock file gained no outside crate with it.

`wallet-window`: the wallet in a window, the program `cvn_wallet`. It is
built with Tauri. Until 12 December 2026 it was not in the workspace of
the node's crates: it had a workspace and a lock file of its own (Nikola's
word of 5 December 2026), so that none of the 309 crates a window brings
came into the lock file of the node and the miner. Since then it is a
member, with one lock file for both, so that its program is the same file
from any folder (see "How a release is built, so that it can be built
again"); the crates a window brings are named in the lock file and built
only with the window. It holds the screen, which is the Go
program's with one line changed, and what hands each of the screen's
seven calls to `cvn-wallet` (see "The wallet in a window").

The text wallet, the wallet in a window, the speed test and the fast
miner (the CVN edition of XMRig, started and read by the program) are
ported. So is the pool, its pages included: the record of shares and its
copies, its reading of the chain, its paying out with the command
`--pool-pay`, the node that runs a pool (`--pool`) and the machine that
mines at one (`--pool-mine`, or `"mine_at_pool"` in the settings file).
See "The pool's record", "The pool's reading of the chain", "The pool's
paying out" and "Running a pool and mining at one". Nothing of the Go
program is refused as "not ported" any more.

## Where each part of the Go program went

| Go file | Rust file | How much |
|---|---|---|
| `amount.go` | `amount.rs` | All of it |
| `block_format.go` | `block.rs`, `address.rs`, `transfer.rs` | All of it |
| `crypto_auth.go` | `signature.rs`, `address.rs` | All but making a new random key |
| `tx_rules.go` | `transfer.rs`, `wallet.rs`, `chain.rs` | The rules for a transfer and for a block's transactions; listing an address's coins, and building and signing a transfer; the coins as they stood before the newest block, and undoing a block's coins. The waiting transfers, and which of them a miner puts in a block, are `waiting.rs` of `cvn-node`. Not the block a miner builds round them, and not sending a transfer to a node |
| `combine.go`, `renew.go` | `wallet.rs`, `choosing.rs`; `actions.rs` of `cvn-wallet` | All of it. Building one transfer that pays a wallet's coins back to itself as one coin is in `wallet.rs`; which coins, in what groups, and what is told of their dates is in `choosing.rs`; fetching them from a node and handing the transfers in is in `actions.rs` |
| `giving.go` | `giving.rs`; `actions.rs` of `cvn-wallet` | All of it: what may be typed as a gift, what the two fields come to, the transfer with a gift, and sending it |
| `renew_record.go` | `renewals.rs`, `calendar.rs`; `record.rs`, `actions.rs` of `cvn-wallet` | All of it: the notes and what is made of them in `cvn-core`, the file in `record.rs`, sending a renewal again in `actions.rs` |
| `wallet.go` | `text.rs` of `cvn-wallet`; `start\wallet.rs` of `cvn-node` | All of it: the menu, question for question. What the menu is handed of the program (the nodes, the folder, the screen, what is typed) is in `start\wallet.rs` |
| `tx_rules.go` (`walletNodeGateways`, `FetchSpendableCoinsOverHTTP`, `SubmitTransferOverHTTP`, `decodeAnswerWithin` as the wallet uses it), `app.go` (`walletAddressFromConfig`, `walletGetJSON`) | `nodes.rs`, `text.rs` of `cvn-wallet`; `wallet_web.rs`, `web_proxy.rs` of `cvn-net`; `start\wallet.rs` of `cvn-node` | All of it |
| The rest of `app.go` (the `App` and its seven calls), `wails_desktop.go`, `frontend\src` | `window.rs` of `cvn-wallet`; the program `wallet-window` (`src-tauri\src\main.rs` and `machine.rs`, `src\App.svelte` and `calls.js`) | All of it. The screen is the Go program's with one line changed |
| `secret_input_windows.go`, `secret_input_other.go` | `machine.rs` of `cvn-miner` | All of it: the console's echo switched off and put back |
| `recovery_words.go` (reading and writing `wallet_key.json`), `GenerateKeyPair` of `crypto_auth.go` | `keys.rs` of `cvn-wallet` | The file of a saved key, and a new key |
| `blockchain_core.go` | `wire.rs`, `block.rs`, `chain.rs` | The block and transfer types, the identifier, and judging a block, for the place after the newest block or for the newest block's own place. Not taking in blocks from the network |
| `heartbeat_difficulty.go` | `difficulty.rs` | All of the rule. The Go program remembers answers it has worked out; the Rust code works them out afresh each time |
| `chain_work.go` | `block.rs`, `chain.rs` | A block's work and the total; which of two blocks for one place wins; whether another node's chain is to be preferred; measuring another node's branch; taking blocks off and putting them back. Asking other nodes for their blocks, and the transfers of removed blocks going back to waiting, are in `cvn-node` (below) |
| `vault.go`, `sweep.go` | `economics.rs`, `chain.rs` | The figures, what a stored block does to the coins and the vault, and undoing a block's sweep |
| `chain_params.go` | `network.rs`, `economics.rs` | The settings the rules read, and choosing a network by name. The ports, seeds and message keys are in `cvn-net` (below); the rest is in the row for `main.go` |
| `pow.go` | `pow.rs` | The key height, the mining blob and the check around a RandomX hash. Not RandomX itself; the engine a miner hashes with has its own row below |
| `genesis.go` | `genesis.rs`, `bitcoin.rs` | The first block and the check of an anchor header. Settling the anchor before a node starts (`resolveGenesisAnchor`) is in `anchor_wait.rs` of `cvn-node` |
| `bitcoin_peers.go` | `bitcoin_peers.rs` of `cvn-net` | All of it: a message as Bitcoin writes one, a connection to a computer on the Bitcoin network, and the follower. The look-up of computers, the explorers and the fetch from one are behind a trait |
| `anchor_wait.go` | `bitcoin_peers.rs` of `cvn-net`, `anchor_wait.rs` of `cvn-node` | All of it. Asking explorers for one block is in `cvn-net`; the anchor file and the wait are in `cvn-node`. What the Go program prints is handed to the caller. Explorers are asked over `https://`, and through a proxy by Go's rule (`proxy.rs`) |
| `genesis_watch.go` | `genesis_watch.rs` of `cvn-node` | All of it. The loop that sleeps five minutes between rounds and shows the warnings is in `start\run.rs` |
| `fast_miner.go` (`argumentValue`, `miningThreads`) | `anchor_wait.rs`, `built_in_miner.rs` of `cvn-node` | What follows a name on the command line, and how many threads mining may use |
| `fast_miner.go` (`readMinerConfig`, `minerConfigProblem`, `saveMinerAddress`, `resolveMinerAddress`, `miningSwitchedOff`, `fastMinerUnpacked`, `chosenMiner`) | `start\chosen.rs`, `start\go_json.rs` of `cvn-node` | The settings file, the mining address, whether mining is switched off, and which miner was chosen |
| The rest of `fast_miner.go` (`fastMinerPlaces`, `locateFastMiner`, `usableFastMiner`, `isCVNEditionBanner`, `fastMinerArguments`, `parseFastMinerSpeed`, `fastMinerMessage`, `fastMinerWaiting`, `fastMinerHashrate`, `StartChosenMiner`, `superviseFastMiner`, `runFastMinerOnce`), `fastminer_windows.go`, `fastminer_linux.go`, `fastminer_other.go` | `start\fast_miner.rs` of `cvn-node`, `start_mining` in `start\run.rs`, and `machine.rs` of `cvn-miner` | The fast miner: finding the CVN edition of XMRig, starting it, reading its speed and its lines into the miner's window, starting it again, and handing the mining back to the built-in miner (see "The fast miner", 7 December 2026) |
| `builtin_miner.go` | `miner.rs`, `built_in_miner.rs` of `cvn-node` | All of it: the block a miner builds, and one worker step for step. The workers are started in `start\run.rs`. A worker can be told to stop and is handed its RandomX engine; it is tied to a processor thread since 11 December 2026 |
| `stratum.go`, and the limits of `pool.go` (`poolAdmit`, `poolRelease`, `poolNoteBadWork`, `poolStruckOut`) | `work_server.rs` of `cvn-node` | All of it: the work server as a node that mines for itself runs it, and what a pool adds to it since 12 December 2026 (see "Running a pool and mining at one") |
| The rest of `pool.go` (`startPool`, `runPoolSettler`, `poolMiner`, `poolNextShareDifficulty`), `pool_inblock.go`, the schedule and the two commands of `pool_backup.go`, and what the node answers its pool (`poolCoinUsable`, `poolTransferWouldBeTaken`, `poolHandToNetwork` of `pool_pay.go`) | `work.rs` of `cvn-pool`; `work_server.rs`, `pool_node.rs`, `start\pool.rs` of `cvn-node` | A node that runs a pool: each miner's own difficulty, shares, the reward divided in the block, blocks counted and payments looked after every fifteen seconds, a copy of the record every hour and after a payment, and `--check-pool-backup` and `--restore-pool-backup` |
| The port and the command of `pool_pay.go` (`poolPayAPI`, `fromThisMachine`, `startPoolPayListener`, `RunPoolPay`, `passwordFileTooOpen`) | `local.rs` of `cvn-pool`, `start\pool_pay.rs` of `cvn-node` | All of it. The messages between the two are not the Go program's (see "Running a pool and mining at one") |
| `recovery_words.go`, `recovery_wordlist.go` | `recovery.rs`, `recovery_wordlist.rs` | All of it, the lock on a saved key included (`PasswordLock`: PBKDF2 and AES-GCM) |
| `mining_readiness.go` | `miner.rs` of `cvn-node` | All of it. Asking the other nodes how far they are, and the loop that looks every five seconds, are in `start\run.rs` |
| `bitcoin_headers.go` | `bitcoin.rs`, `bitcoin_chain.rs` | All of it: targets, one header, the next target, and following a run of headers |
| `decode_limits.go` | `wire.rs` | The limits on a block and a transfer. Not the list of peers |
| `database_core.go` | `chain.rs`, and `lib.rs` of `cvn-store` | Storing a block in one write, on top of the newest block or in its place; opening the file, giving a new one its first block, and the checks a node makes when it starts. Not the running balances a node keeps for its address page, and not passing a stored block on to other nodes |
| `tx_rules.go` (the records) | `records.rs` | The records of the coins each block spent, how they are written, and holding one to its block |
| `own_damage.go` | `chain.rs`, `difficulty.rs` | Telling this node's own damage from a block that breaks a rule, in every place the Go program does, and whether the blocks the difficulty rule reads are there. Telling the owner, and waiting before trying again, are in `cvn-node` (below) |
| `backup.go` | `check.rs` and `backup.rs` of `cvn-store`, `records.rs`, `start\backups.rs` of `cvn-node` | All of it: the check that a chain file is a whole chain (`checkChainFile`), holding the coins to what was issued, making a backup while the node runs, keeping the newest, putting one back, the three commands and the schedule (see "Backups of the chain") |
| `pool_ledger.go`, `pool_backup.go` (the check, the copies and putting one back) | `lib.rs`, `coding.rs`, `check.rs`, `backup.rs` of `cvn-pool` | The record a pool keeps and its copies, in a file of this program's own kind. Not the making of payments, the schedule or the commands, and nothing runs it yet (see "The pool's record") |
| `pool_payments.go`, `pool_pay.go` (the node's side, and the command's look at a payment) | `payments.rs`, `pay.rs` of `cvn-pool` | Preparing a run of payments, taking the signed transfer, looking after it until it is settled, and giving back what was never signed. The port on this machine and the command `--pool-pay` are in the row of `pool.go` above (see "The pool's paying out") |
| `pool_chain.go`, and `poolSettle` of `pool.go` | `chain.rs` of `cvn-pool` | Counting the blocks the pool found once they are deep enough, and reading the chain for transfers from the pool's address that the record does not know (see "The pool's reading of the chain") |
| `backup_replay.go` | `replay.rs` of `cvn-store` | All of it: the full check, which works a chain file out again from its own blocks. Its proofs of work are worked out ahead on every core, which the Go program's are not (see "Backups of the chain") |
| `genesis.go` (the stored first block) | `lib.rs` of `cvn-store` | The check that a file's first block is this network's in every part |
| `nat_traversal.go` | `router\mod.rs`, `router\upnp.rs` of `cvn-net` | All of it: finding the router by UPnP, asking it to forward the two ports, renewing, noticing an internet provider's own address translation, and the sentences the owner reads. Two more ways of asking, which the Go program does not have, are beside it (`router\pcp.rs`, `router\natpmp.rs`) |
| `gossip_mesh.go` (the parts headed "A message on the wire" and "Room for large messages", and its allowance of messages) | `wire.rs`, `room.rs` of `cvn-net` | Writing a frame, the three ways of reading one, the guess at what sent four bytes that are not a length, the room large messages share and one address's share of it, and the allowance of messages for each address. Serving a connection is in the row for the rest of the file |
| `security_harness.go` | `wire.rs` of `cvn-net` | Signing a message and checking a signature, with the network's key or the one in `CVN_NETWORK_AUTH_TOKEN` |
| `stratum.go` (`minerAddressKey`) | `room.rs` of `cvn-net` | The name the limits keep for an address. The rest of the file is the work server, which has a row of its own |
| `chain_params.go` (the networking settings) | `params.rs` of `cvn-net` | Each network's message key, its two ports and its seeds |
| `peer_standing.go` | `standing.rs`, `places.rs` of `cvn-net` | Points for faults, refusals, good records, who is never refused, the files of refusals and of good records, and places for nodes that connect. The work that writes the files every five seconds is in `start\run.rs`. The connection that makes way is closed where connections are let in (`mesh.rs`) |
| `security_harness.go` (`banPeer`, `peerIsBanned`, `pruneNetworkTables`) | `standing.rs`, `room.rs` of `cvn-net` | Refusing an address, asking whether one is refused, and going through the tables. Going through all three of networking's tables at once is `Mesh::prune_tables`; the fourth, the places blocks are downloaded from, is `Sources::forget_what_ran_out` in `sync.rs`. A node does both every ten minutes (`start\run.rs`). Not `blockCarriesBadWork`, which needs the chain |
| `peer_cache.go` | `known.rs` of `cvn-net` | All of it. The work that writes the file every thirty seconds is in `start\run.rs`. Whether a node may call an address, and which addresses are its own, are handed in |
| `own_address.go` | `own.rs` of `cvn-net` | All of it. The interfaces are read when the node asks, where the Go program reads them the first time it needs them |
| `decode_limits.go` (the list of peers) | `known.rs`, `hosts.rs` of `cvn-net` | Reading a list of nodes another node sent, and one entry of it |
| `gossip_mesh.go` (`limitKey`), `private_node.go` (`hostOfAddress`) | `hosts.rs` of `cvn-net` | The name an address is kept under, and the host out of an address however it is written. With them, the parts of Go's own library the Go program leans on for addresses and for web addresses. Whom a node trusts and whom a private node may call are in the row for `private_node.go` |
| `private_node.go` | `private.rs` of `cvn-net` | All of it. The owner's list of nodes is read from `miner_config.json` in `start\chosen.rs` and handed in, again whenever the file changes; the loop that looks every twenty seconds whether the seeds are quiet is in `start\run.rs`, and one look of it is here. Which of the two a node is, what it says of itself, its hello and its list, which nodes accept connections, whom it calls back, whom it trusts and may call. With it `Neighbours`, which puts these together with the nodes remembered, and answers the questions networking asks of the rest of the node about other nodes |
| `relay_uplink.go` | `uplink.rs`, `relay.rs`, `mesh.rs` of `cvn-net` | All of it: whom a node opens a connection to and when it tries again, the connection itself from its first three messages to its end, and what is made of each message that comes down it. The serving side (who asked to be pushed blocks) came with the piece before |
| `gossip_mesh.go` (the rest) | `mesh.rs`, `line.rs`, `talk.rs` of `cvn-net` | Letting a connection in and serving it: the order of the checks, the count of large messages without room, the seeds' room for a seed, and what is made of each of the messages. The list of nodes heard from. Passing a block or a transfer on, calling a node up to hand one over, and staying on the call to hand over the blocks below. Asking a node whom it knows, and the round of that every fifteen seconds. The count of large messages that were not kept, and the three sentences the owner reads of a connection (a block announced and asked for, a large message not kept, nothing heard from a node for 90 seconds). Opening the port, and ending the program when it cannot be opened, are in `start\run.rs` |
| `block_relay.go` | `relay.rs`, `mesh.rs`, `talk.rs` of `cvn-net` | The blocks kept ready to hand over, the open connections a block goes down, the blocks that were announced and asked for, asking the next announcer, the parent of a block that came without it, which block is handed over when asked, the places for blocks kept waiting for a parent, and the queue of transfers that arrive. Not placing a block after its parent (`placeAfterItsParentFrom`): the table says whether a block is kept and until when, and the placing is the node's |
| `chain_ask.go` | `asks.rs`, `talk.rs` of `cvn-net` | All of it: reading a question and answering it, who may be asked down a connection and in what turn, putting a question and taking its answer from the connection it went down, and the three questions as the part that catches up asks them |
| `security_harness.go` (`VerifyIncomingWireBlock`) | `mesh.rs` of `cvn-net` | The first look at a block that came from another node. Not `blockCarriesBadWork`, which needs the chain and is asked of the node |
| `blockchain_core.go` (`processWireBlockFrom`, `placeWireBlock`, `ProcessIncomingNetworkBlock`), `block_relay.go` (`placeAfterItsParentFrom`, the checker of `queueIncomingTransfer`), `security_harness.go` (`blockCarriesBadWork`), the end of `SaveBlockToStorageInternal` and `latestTipID` in `database_core.go` | `arrivals.rs` of `cvn-node`, with `difficulty_asked_of` and `work_is_false` in `chain.rs` and `tip_id` in `cvn-store` | All of it. What it asks of networking is behind a small trait, with the mesh behind that. That a stored block is passed on is a call the node's `Others::block_stored` has to make (follow-up 15) |
| `sync_pass.go` | `sync.rs` of `cvn-net`; `pass.rs`, `download.rs` of `cvn-node` | All of it but starting the web server (`serveHTTP`) and the recount of balances for web requests (`recountBalancesIfStale`), which are the HTTP side's. Whom a node asks and how it asks is in `cvn-net`. The pass, what starts one, the download when a node starts and settling it are in `cvn-node`. The loop that tries to settle every two minutes is there; it is started in `start\run.rs`, as is the web server |
| `http_api.go`, `block_races.go` | `pages.rs`, `web.rs`, `urls.rs`, `races.rs` of `cvn-node` | Every page, and a web server that answers as the Go library's does. The servers are started on a node's ports in `start\run.rs`. A pool's pages are in `pool_page.rs` |
| `database_core.go` (the running balances), `recountBalancesIfStale` of `sync_pass.go` | `balances.rs`, `keeper.rs` of `cvn-node` | All of it |
| `own_damage.go` (the rest) | `own_damage.rs` of `cvn-node` | Telling the owner once in ten minutes for each kind of trouble, waiting ten minutes before the same thing is tried again, and a block dated just ahead of the clock |
| `proof_ahead.go`, and the two tables of `randomXVerify` in `pow.go` | `proofs.rs` of `cvn-node` | All of it but the spare machines, which the Rust engine has no need of: any number of threads may ask it at once. How many cores may be used is handed in. One core works proofs out ahead too, which Go's does not (follow-up 34, "One core") |
| `blockchain_core.go` (`placeOnTip`, `placeOnTipJudged`, `runChainLagWatchdog`) | `keeper.rs`, `download.rs` of `cvn-node` | Placing one block on the newest block with the chain held still, and one look of the watchdog. Which nodes the watchdog asks, and the minute between its looks, are in `start\run.rs` |
| `chain_work.go` (taking blocks off and putting them back, as a node does it) | `keeper.rs` of `cvn-node` | Saying what could not be done, and handing the blocks that came off to the rest of the node. The taking off itself was ported with storage |
| The tables any part of the Go program can reach, and `main.go` from "Private or public" to where the node begins to ask | `joined.rs` of `cvn-node` | The node joined to its networking: one type answers what networking asks of the node and what the node asks about the other nodes, each answer one call to the part that knows. Nothing is started by it |
| `main.go`, and the rest of `chain_params.go` (`SelectNetwork`, `applyDevnetOverrides`, `applySeedOverride`, `requestedNetworkName`, a network's ports and file names), `listen_host.go`, `ShowGenesis` and the sentences of `checkStoredGenesis` in `genesis.go`, the sentences of `InitBoltEngine` | `start\run.rs`, `start\places.rs`, `start\chosen.rs` of `cvn-node`, and the crate `cvn-miner` | The whole of `Run` as far as it starts a node: the order of the checks and where each ends the program, a new wallet, showing a network's start, the wait for the anchor, the chain file, every port, every loop, and the miner. What is not ported is refused there in one sentence |
| `join_check.go` | `start\join_check.rs` of `cvn-node` | All of it. Ending the program when the others are on another chain is in `start\run.rs` |
| `pool_mine.go` (`poolMineTarget`, `looksLikeHostName`, and of `poolMineRequested` where it was asked and what was given) | `start\chosen.rs` of `cvn-node` | Reading a pool's address |
| The rest of `pool_mine.go` (`poolMinerState`, `shownPlainly`, `hashesText`, `poolMinerReport`, `RunPoolMiner`, `supervisePoolMiner`, `runPoolMinerOnce`) | `start\pool_mine.rs` of `cvn-node`, `shown_plainly` in `local.rs` of `cvn-pool` | Mining at a pool: the fast miner started at the pool with this machine's address, read, reported on and kept running, and what the pool's page says of the pool and of the address (`poolFacts`, `poolFactsProblem`, `poolPageAddressOf`, `poolPageRead`, `poolAccountAt`) |
| `pool_page.go` | `pool_page.rs` of `cvn-node`, the pool's three pages in `pages.rs`, `standing` in `lib.rs` of `cvn-pool` | All of it: `/pool`, `/pool.json` and `/pool.json?address=`, read from the record at most every five seconds. The names in `/pool.json` and their order are the Go program's. The page for people has the project's emblem at its head, served at `/pool/logo.png`, which the Go program's has not |
| `dashboard.go`, `terminal_colors.go`, `formatHashrate` of `pow.go`, `announceNetworkStatus` and `noteNetworkEvent` of `nat_traversal.go` | `start\window.rs`, `start\voice.rs`, `start\run.rs` of `cvn-node` | All of it but finding out how many lines the terminal shows (follow-up 18). The speed of the fast miner is shown while it does the work. A pool's window shows how many miners it has and their speed together |
| `runVerifyKeyWarmer`, `warmNextVerifyKey` of `pow.go` | `start\run.rs` of `cvn-node`, `verifier.rs` of `cvn-randomx` | All of it |
| `rxMiner`, `prepareRxMiner`, `newMiningDataset`, `enoughMemoryForFullMining`, `randomXMine`, `randomXMiningMode` of `pow.go`, `memory_windows.go`, `memory_linux.go`, `memory_other.go` | `miner.rs` and `dataset.rs` of `cvn-randomx`, `RandomX::mine` in `pow.rs`, `machine.rs` and `main.rs` of `cvn-miner` | The engine a miner hashes with: the whole dataset for the key in use where the machine has the memory, and the low-memory form where it has not. Large pages for the table and `pinMiningThread` since 11 December 2026 ("Made faster", step 3), and programs turned into machine code, in the new `made.rs`, since the same day (step 4) |
| Go's own JSON reader | `json.rs` | Written by hand, see below |
| Go's own JSON reader, where it reads a settings file into a map and says what is wrong with it | `go_json.rs` | Written by hand from the library of Go 1.27, which the Go program is built with. It was `start\go_json.rs` of `cvn-node` until the wallet needed it too |
| `internal\randomx` (the engine) | the crate `cvn-randomx` | The checking form: the memory made from a key, the SuperscalarHash programs, items of the dataset worked out one at a time, the three AES routines, the virtual machine run instruction by instruction, and the four rounding modes. Not the 2 GiB dataset, not programs turned into machine code, not the processor's own AES instructions, not large memory pages: a miner's machine has all four since 10 and 11 December 2026 (the row above), and the checking form still has none |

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

- **The file of a saved key may hold more than one key** (6 December
  2026, on Nikola's word). The Go program's holds one. See "More than one
  saved key" under "What the wallet makes of a key must match" in
  `PARITY.md`, and follow-up 30 below.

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
- **The checking engine asks nothing special of the processor.** The Go engine sets
  the processor's rounding switch, uses its AES instructions, and writes
  machine code as it goes. The Rust engine does none of that where it
  checks (a miner's machine does all three since 11 December 2026; see
  "Made faster" under the built-in miner): it has no
  `unsafe` code there, and rounds in the four modes by working out exactly what
  ordinary rounding left out. That is why it is slow, and why it gives the
  same hashes on any machine. The Go engine has such a path too, for
  machines where it cannot set the switch; the Rust code follows it and
  puts two things in it right (see `src\float.rs`).
- **A key the Go engine would stop dead on gives an error.** See number 25
  in `PARITY.md`. From a height a network names, the Rust engine makes
  the programs as published RandomX does, and no key stops it that way.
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

At the start of a node (`start\` in `cvn-node`, and the program
`cvn_miner`). None of these is a rule of the chain, and none changes what
one node says to another.

- **The speed test measures the engine the program has.**
  `--randomx-bench` was ported on 6 December 2026
  (`start\speed_test.rs` of `cvn-node`): the same heading, the same
  options read the same way (`--threads` and `--seconds`, the first that
  is a whole number above nought, more threads than the machine has
  taken as asked), the same key and the same 32 bytes hashed, the same
  two lines of result, and nought as its answer. Since 10 December 2026
  it measures the engine a miner hashes with (`RandomX::mine`), as the
  Go program does: the mode is "full-memory" over the whole dataset, and
  "low-memory" with `CVN_RANDOMX_LIGHT` set or where the dataset could
  not be made, which is then said in the Go program's line. What
  differs: the dataset is worked out on every thread the machine has,
  not on the threads asked for with `--threads`, so the set-up time is
  not the Go program's; the line "Threads
  pinned to processor threads: yes" is not said, since the Rust program
  pins none; and where the Go program gives the library's reason for an
  engine that cannot be made, the Rust program says no memory could be
  made for the key. A thread that cannot be started, or that an engine
  fails part way, is said in a line of its own before the result; the Go
  program says nothing of it. On Nikola's machine, beside a node mining
  on 16 threads, four threads gave 12 hashes a second. The seconds are
  multiplied in a 64-bit number as the Go program does, so a count too
  large goes round on itself there and here alike (`measuring_time`).
  Four tests hold it (`start_by_hand.rs`), one of them with an engine
  that fails part way. Not held by a test: the 30 seconds and the
  count of the machine's threads used when no option is given, since a
  test of them would measure for 30 seconds.
- **The built-in miner hashes over the whole dataset.** Ported on 10
  December 2026 (`miner.rs` and `dataset.rs` of `cvn-randomx`), after
  Nikola measured about 90 hashes a second from the built-in miner
  beside 18,000 from the fast miner. Until then the built-in miner
  hashed as a block is checked: every one of the 16,384 items of the
  dataset a hash reads was worked out when it was read, and that was
  nearly all of a hash's time. Now, as in the Go program
  (`prepareRxMiner`), the first hash a worker asks for under a key has
  every item worked out once, about 2.1 GiB of them, on every thread
  the machine has, and the workers read their items from that table.
  The rules are the Go program's: the table is made only where the
  system says 2,300 MB or more are free (Windows: `GlobalMemoryStatusEx`;
  Linux: `MemAvailable`; elsewhere it is not known and is tried);
  `CVN_RANDOMX_LIGHT` keeps the miner to the low-memory form and
  `CVN_RANDOMX_FULL` has the table tried whatever is free; too little
  memory is said in the Go program's line, and "Mining engine ready
  (full memory mode)." or "(low memory mode)" after it, in the log and
  the window's list; what was ready for the key before is let go before
  the next is made; every worker waits while it is made; and no input
  gives no hash. No hash changes: the table holds what the checking
  engine works out for each number, and a block found is checked with
  the checking engine before it is stored, as any other block is. What
  differs:
  - (Until 11 December 2026 no large pages of memory were asked for
    and no worker was tied to a processor thread; see "Made faster"
    below, step 3. The engine had no `unsafe` code at all until that
    day, and has four blocks since.)
  - ~~Programs are not turned into machine code.~~ They are since 11
    December 2026, on x86-64 ("Made faster", step 4). The memory they
    are run in can be written or run, never both at once; Go's can be
    both. The setting `CVN_NO_JIT` is this program's alone.
  - A table that was made is tried once against the low-memory form
    before it is used, and let go, with a line saying so, if the two do
    not give one hash. The Go program trusts its library.
  - The 256 MiB of the low-memory form are let go once the table
    stands. The Go program keeps them.
  - The engine is made ready for a key and for the way its programs are
    made (number 25 in `PARITY.md`). At the one height where a network
    changes that way, the table is made again.
  - A worker has no machine of its own kept; each thread keeps the
    2 MiB a hash works in from one hash to the next.
  - The speed test announces nothing in the log: it says its mode
    itself.

  Measured on Nikola's machine (32 threads, a node mining the
  development network on the same machine throughout, `--randomx-bench
  --seconds 20`): 89 hashes a second in low memory, 587 and 588 over
  the table, which took 5 to 7 seconds to make. Held by
  `mining_table.rs` and a test in `vm.rs` of `cvn-randomx` (a machine
  over a table gives the hash it gives from the key's memory; a stretch
  of the table holds the checking engine's items; the rule for memory;
  the lines said; both ways of making a key's programs), by
  `a_worker_asks_for_a_miners_hash_and_its_block_is_stored_only_if_the_checking_agrees`
  (`miner_randomx_by_hand.rs`), by
  `the_speed_test_measures_the_way_a_miner_hashes_and_names_it`
  (`start_by_hand.rs`), and by two tests of the reading of free memory
  (`machine.rs` of `cvn-miner`). One test makes the whole table and
  compares its hashes with the checking engine's; it takes 2.1 GiB and
  is run by hand (`cargo test -p cvn-randomx --test mining_table --
  --ignored`). It passed on 10 December 2026.

  **Made faster on 11 December 2026, with no hash changed**, in four
  steps on Nikola's word. All figures are from his machine (Ryzen 9
  7950X3D, 32 threads) with a node mining the development network
  beside, old and new builds run in turn.

  | | one hash, one thread | `--randomx-bench --seconds 20` |
  |---|---|---|
  | as it stood (`a432cb9`) | 39.7 ms | 587 hashes a second (10 December) |
  | step 1 | 25.5 ms | 753 |
  | step 2, plain arithmetic | 14.8 ms | not measured |
  | step 2, with the processor's help | 10.9 ms | 1,326 and 1,397 |

  Where the time went was measured first: with the rounding left out a
  hash took 12 ms, and with the instructions left out 4, so the
  rounding of `float.rs` was more than half of it.

  Step 1, safe Rust alone:

  - `float.rs`: a result rounded to the nearest is given as it is,
    without working out what the rounding left out. A number too small
    to hold is found by comparing it, not by taking its bits apart.
  - `vm.rs`: an instruction changes a register where it is and no
    longer reads all eight first.

  Step 2:

  - **The choice the processor cannot guess is made without a turn.**
    Whether a result rounded up, down or towards nought has to be moved
    is as good as chance. The compiler made a jump of that choice in
    some builds and not in others, and the processor guessed the jump
    wrong half the time. This, and not the arithmetic, was most of the
    rounding's time, and it is why step 1's trials went up and down for
    no reason that showed in the code. `float.rs` now tells the compiler
    the choice cannot be guessed (`std::hint::select_unpredictable`).
    Safe Rust; it took the plain path from 25.5 to 14.8 ms by itself.
  - **The processor's `fma`** (`execute_with_fma` in `vm.rs`): what a
    rounding left out of a product is one instruction where it was a
    call to the C library. Both are exact, so the bits are the same.
  - **The processor's AES** (`by_the_processor` in `aes.rs`), which
    does the rounds the tables work out, for the scratchpad's filling
    and fingerprint and the making of programs.
  - **The table read is fetched ahead** (`Dataset::fetch_ahead`): where
    the next run will read is known a run before.

  The processor is asked whether it has `fma` and AES when a machine is
  made (`Help::found` in the new `processor.rs`), and where it has them
  not the plain code runs; a machine not of the x86_64 kind runs the
  plain code and fetches nothing ahead. **Only a miner's machine asks.**
  A machine that checks (`Vm::new`, which is what `Cache::hash` and the
  verifier use) has `Help::none()`: a node checks blocks with plain
  arithmetic as before, and so checks every hash its own miner finds
  before a block is made of it.

  **The `unsafe`:** three blocks, and the crate now refuses any other
  (`#![deny(unsafe_code)]` in `lib.rs`). One calls the loop built for
  `fma` (`Vm::execute`), one calls the AES routines built for AES
  (`carry_out` in `aes.rs`), one is the fetching ahead
  (`processor::fetch_ahead`). The first two are sound because a `Help`
  that says yes can be made only by asking the processor; the third
  because the instruction reads and writes nothing. Each says so where
  it stands. `lib.rs` no longer says nothing in the engine is `unsafe`.

  Held by: `tests/rounding_as_before.rs` (the new arithmetic against a
  copy of the old in all four modes, bit for bit; for results that are
  no number it does not ask which of their bit patterns comes out,
  which Rust does not lay down);
  `a_hash_is_the_same_whatever_is_asked_of_the_processor` (`vm.rs`);
  `the_processors_aes_gives_the_bytes_the_tables_give` and
  `bytes_that_are_not_whole_runs_of_64_are_refused_with_help_too`
  (`aes.rs`); and the whole-table test run by hand, which passed again
  on 11 December 2026 with the help on. The answer files of the Go
  program and `side_by_side.rs` pass as before.

  Tried and not kept: the two numbers of a float register kept apart
  in memory (no faster, measured three times in turn). Step 1's four
  discarded trials (the mode in a variable of the loop, reads without
  their checks, splitting in place of `fma`, a turn on the mode) were
  measured while the compiler's jump came and went, so their figures
  say nothing; the last of them is in fact how the code now stands.
  The reads without their checks were not tried again.

  Step 3, large pages and tying workers, as the Go program has them
  (`newMiningDataset`, `pinMiningThread`):

  - **The table in large pages.** A miner asks its machine for the
    table's memory in large pages first (`Machine::large_memory`, which
    `cvn_miner` fills with `machine::large_memory`: `VirtualAlloc` with
    `MEM_LARGE_PAGES` on Windows after switching on the right "Lock
    pages in memory" for the program, `mmap` with `MAP_HUGETLB` on
    Linux). Given none, it goes on to ordinary memory as before.
    `CVN_NO_LARGE_PAGES` skips the asking. The mode is then named
    "full memory, large pages", and "full-memory, large pages" by the
    speed test, as in Go. The program gives itself no right: an account
    has "Lock pages in memory" from an administrator or has it not.
  - **A worker tied to a processor thread.** `RandomX::settle_worker`
    (new, does nothing unless an engine says otherwise) is called once
    by each worker when it first mines with RandomX, and by each thread
    of the speed test; `Miner::settle_worker` ties the thread to
    processor thread `worker % threads` through `Machine::tie_thread`
    (`SetThreadAffinityMask`, `sched_setaffinity`). `CVN_NO_PINNING`
    turns it off. The speed test prints " Threads pinned to processor
    threads: yes" whenever that is not set, as Go does.
  - The engine itself got no `unsafe` for this: the table's memory is
    behind a trait (`Memory` in `dataset.rs`), and the calls to the
    system are in `machine.rs` of `cvn-miner`, where such calls already
    were. On Windows that is nine places: the tying, the size of a
    large page, the asking for memory, the two views of the memory as
    items, its giving back, the switching on of the right, and the two
    statements that the memory may go from thread to thread. Linux
    has the same less two (no right to switch on, no size to ask).

  **Step 3 made no difference that could be measured on this
  machine.** `--randomx-bench --seconds 20`, 32 threads, the same
  build with the settings changed, a node mining beside: neither
  1,342, 1,273 and 1,267; large pages alone 1,372; tying alone 1,342;
  both 1,381, 1,297 and 1,275. One thread, 15 seconds, twice each:
  neither 78 and 74, large pages 78 and 81, tying 76 and 78, both 78
  and 76. The spread from run to run is as large as any difference.
  The system did give the large pages (the mode says so, and
  `memory_in_large_pages_holds_the_items_asked_for` passed with them).
  Why it does not show: a hash reads the table 16,384 times and spends
  its ten thousandths of a second on four million instructions carried
  out one by one; the reading is a small part. The fast miner, whose
  instructions cost almost nothing, is where large pages count.

  **The 2 MiB each thread hashes in, in a large page too** (added the
  same day at Nikola's word; Go: with large pages given for the
  dataset, "each thread's working memory is requested in large pages
  too"). A table that got large pages has each thread that hashes over
  it ask once for its 2 MiB (`Machine::large_working_memory`,
  `machine::large_working_memory` of `cvn-miner`, the same call as for
  the table); given none, the thread takes ordinary memory and does
  not ask again. A machine can now work in memory lent to it
  (`Vm::over_in`; `Vm` has the kind of its memory as a parameter, and
  `Vm::over_with` and `Vm::into_scratchpad` are gone). One more
  `unsafe` place in `machine.rs`: the memory seen as bytes.
  Measured, 32 threads, 20 seconds, the two builds in turn: table
  alone 1,344, 1,319 and 1,312; table and working memory 1,383, 1,384
  and 1,375, about four in a hundred more each time. On one thread
  nothing: 85 and 86 against 85 and 85. Held by
  `a_thread_asks_once_for_the_large_memory_it_hashes_in` (`dataset.rs`),
  `memory_in_large_pages_to_hash_in_holds_the_bytes_asked_for`
  (`machine.rs`), and the whole-table test by hand, which now also
  looks that the thread asked once.

  Held by: `a_worker_is_tied_to_the_processor_thread_of_its_number_unless_told_not_to`,
  `large_pages_are_asked_for_first_and_ordinary_memory_is_tried_when_none_are_given`
  and, run by hand,
  `a_table_in_the_large_memory_the_machine_gives_is_used_and_named`
  (`mining_table.rs`); `a_table_is_not_made_in_memory_of_another_size`
  (`dataset.rs`); `a_thread_is_tied_to_the_processor_thread_asked_for`
  and `memory_in_large_pages_holds_the_items_asked_for` (`machine.rs`
  of `cvn-miner`); the speed test's lines and that each of its threads
  asks to be tied (`start_by_hand.rs`); and that a worker asks once,
  by its number, before its first hash
  (`a_worker_asks_for_a_miners_hash_and_its_block_is_stored_only_if_the_checking_agrees`).

  Step 4, programs made into the processor's own code, as the Go
  engine has them (`generateCode` of `vm_bytecode_jit_amd64.go` with
  `vm_run_full` of the `.s` file beside it), at Nikola's word ("how do
  we get the inbuilt miner to at least around 10kh/s", then "Yes, start
  step 4"). This is what the three steps before it left undone, and it
  is where the distance to the Go program's own miner lay.

  | `--randomx-bench --seconds 20`, a node mining beside | 32 threads | 1 thread |
  |---|---|---|
  | step 3, programs carried out one instruction at a time (`CVN_NO_JIT=1` on the new build) | 1,531 | 85 |
  | step 4, code memory changed over around every program (the first form, now the fallback) | 12,395, 12,409 and 11,946 | 682 |
  | step 4 with memory that can be written and run at once (tried, not kept) | 15,464 and 15,163 | 682 |
  | **step 4 as it stands, code memory seen at two places** | **15,389 and 15,413** | **690** |
  | the Go program's own miner, measured the same day | 13,840 | 700 |

  - **The new `made.rs` of `cvn-randomx`.** A program's 256
    instructions are written out once as x86-64 code, with the
    machine's registers in the processor's own (Go's allocation: r0 to
    r7 in r8 to r15, the F, E and A values in xmm0 to xmm11), and the
    processor runs that 2,048 times: the reading and writing of the
    working memory, the item of the table, the fetching ahead and the
    count are in the code too. Rounding is the processor's own, set by
    `CFROUND` in its setting for floats, so the arithmetic of
    `float.rs` is not used on this path at all. Every instruction is
    Go's bytes. Not as in Go: there is no assembly (what Go's entry
    code does is written out before and after the program, and the
    whole is one function of the System V kind, called so on Windows
    too); the processor's setting for floats is the caller's again
    after every program, where Go leaves it changed until the hash is
    done (number 9 of the list of what a reviewer saw); and stores of
    two floats do not ask for a boundary of 16 bytes. Go's padding of
    jumps for some Intel processors is left out: as Go has it written
    it pads nothing.
  - **Only over a table, and only on x86-64.** The checking engine
    (`Vm::new`, the verifier, `Cache::hash`) is given no such memory
    and carries every instruction out with plain arithmetic as before;
    a node still checks every hash its own miner finds that way before
    a block is made of it, and a table is still tried once against the
    low-memory form before it is used, now with made code. The
    low-memory form of a miner is not made faster by this.
  - **Memory the processor may run** is asked of the machine
    (`Machine::runnable_memory`, `machine::runnable_memory` of
    `cvn-miner`), 16 KiB for each thread, once, kept with the 2 MiB it
    hashes in. **No place in the program can ever be both written and
    run.** Go's can (`PageReadWriteExecute`). The memory is **seen at
    two places** (`TwoViews`: `CreateFileMappingW` and two
    `MapViewOfFile` on Windows, `memfd_create` and two `mmap` on
    Linux): at one it can be written and not run, at the other run and
    not written, and a program is written at the first and run at the
    second with nothing asked of the system in between. After writing,
    the processor is made to begin afresh (`cpuid`), as its makers ask
    of code written at one address and run at another. This form was
    built at Nikola's word ("Build two views") after the first form
    was measured: memory seen at one place that the system **changes
    over** before a program is written and again before it is run
    (`RunnableMemory`: `VirtualProtect`, `mprotect`). The changing
    over stops every thread for a moment, and with all 32 at it the
    machine did about a fifth fewer hashes (the table above; on one
    thread nothing shows). The changed-over form is kept for a system
    that will not give two views. What the two forms are worth against
    each other, plainly: with the changed-over form the code cannot be
    written from anywhere while it runs; with two views it can, by
    whoever knows the other address. Neither has a place that is both.
    A machine that gives no such memory at all is told of in one line
    and mines as in step 3, and so does a thread whose code the system
    will not have run.
  - **`CVN_NO_JIT`** (any value) has the miner ask for none. The Go
    program has no such setting: its machine code is in a build or not.
    Since 13 December 2026 it has the checking engine ask for none
    either (follow-up 45).

  **The `unsafe`:** one block more in the engine, the call into the
  code (`Made::call`), which makes four; and the word `unsafe` on the
  trait `Runnable`, which is no code but has whoever gives such memory
  say that what `start` points at is what `hold` was given. In
  `machine.rs` of `cvn-miner`, for each of the two forms of memory: the
  asking for it, the copying of the code into it (and for two views
  the `cpuid` after, for the other the changing over), its giving
  back, and the statement that it keeps the trait's promise. What the code may touch
  is settled when it is written, since it runs with no checks of its
  own: an address in the working memory is cut to 2 MiB by a constant,
  the stretch of the table it reads is looked at for length first
  (`Made::run` refuses memory of another size), a register's number is
  cut to the eight or four there are, and a jump goes only to the
  start of an instruction written before it. **This is a different
  kind of risk from the three blocks before it and should be weighed
  as such**: a wrong byte in `made.rs` is not a wrong hash caught by a
  test but a program that reads or writes where it should not, or
  stops dead (one of the three knock-outs below did exactly that). It
  is in the miner alone.

  Held by, in `made.rs`:
  `made_code_leaves_what_the_plain_machine_leaves_after_every_program`
  (six hashes, 48 programs; after each the registers, the rounding
  mode and all 2 MiB of working memory are the plain machine's, the
  hash is the checking engine's, every program was run as code, and
  among them were all 41 kinds of instruction and all four ways of
  rounding), `the_callers_rounding_is_as_it_was_after_made_code`,
  `a_machine_whose_code_is_refused_gives_the_hash_the_plain_way`,
  `nothing_is_run_on_memory_the_code_would_reach_out_of`,
  `the_longest_program_fits_the_memory_asked_for`; in `dataset.rs`
  `a_thread_asks_once_for_the_memory_its_programs_are_run_in`; in
  `miner.rs`
  `a_tables_threads_ask_for_memory_to_run_programs_in_unless_told_not_to`;
  in `machine.rs` of `cvn-miner`
  `memory_to_run_code_in_runs_what_it_holds_and_cannot_be_written_where_it_is_run`
  (both forms and what a miner is given: three functions held in turn
  each give their own number, so nothing stale is run) and
  `memory_seen_at_two_places_cannot_be_run_where_it_is_written`;
  and the two whole-table tests by hand. The first was seen to fail
  with each of three bytes of the generator changed in turn (the
  square root made a product, the rounding setting with one bit
  turned, a jump nine bytes short), and passes with them put back.
  The tests of the engine ask the system for runnable memory
  themselves (`tried_in` in `made.rs`, of the changed-over form, with
  `windows-sys` and `libc` for tests only), since the engine has no
  way to ask. So the 48 programs are held against the plain machine in
  that form; with two views the same generator's code is held by the
  miner's own trial of its table against the checking engine at every
  start, and by the speed test's figures above.

  Not known, beside what is said below: how many hashes other
  processors do; how many are done on Linux, where nobody has mined
  with this or run the speed test (what was built and tried there is
  said next); and a machine whose rules forbid a program to run memory
  it wrote, which should mine as in step 3 with the one line said, and
  was not to hand.

  **Linux, since 11 December 2026.** Until the commit of steps 1 to 4
  (`2895026`) was pushed, the Linux halves of all this had been
  compiled for no machine: the `mmap` with `MAP_HUGETLB` and the
  `sched_setaffinity` of step 3, the `memfd_create` with two `mmap`
  and the `mprotect` of step 4. GitHub's machines then built them and
  ran the tests (run 48724849716 of "Tests", every job passed): on
  x86-64 Ubuntu the form of the code, the lints with every warning an
  error, every test of the workspace and the release build; on ARM
  Ubuntu the engine's tests, where no machine code is made and the
  known hashes are held by the plain machine. So on x86-64 Linux the
  48 programs were held against the plain machine in the changed-over
  form (`tried_in` in `made.rs`), and memory seen at two places ran
  what it held and could not be written where it is run
  (`memory_to_run_code_in_runs_what_it_holds_and_cannot_be_written_where_it_is_run`
  in `machine.rs`). Not tried there: that such memory cannot be run
  where it is written (that test is the Windows one); large pages,
  where the test says nothing on a machine that gives none, and
  GitHub's are not known to give any; and a node mining.

  Not known: how a processor without `fma` or AES fares (none was to
  hand; the plain path is what it runs, and that is measured).

- **Nothing is refused as "not ported" any more.** Until 12 December
  2026 a pool (`--pool`), mining at a pool (`--pool-mine` and
  `mine_at_pool`) and paying out from a pool (`--pool-pay`) each ended
  the program with one line, "... is not in the Rust program yet". All
  three are ported, and the line is gone. The tools of test builds were
  never asked for and are not here.
- **The fast miner was not ported with the start of a node.** It came on
  7 December 2026: see "The fast miner" under "The miner".
- **The time of day is shown in UTC.** The Go program shows the
  machine's own time. Rust's library does not say how far the machine's
  time is from UTC, and no crate was added for it (follow-up 18).
- **The height of the terminal is not known**, for the same reason, so
  the window's list is twelve lines long, which is what the Go program
  shows when it cannot learn the height.
- **What the parts of the program have to tell is collected every tenth
  of a second and printed then.** The Go program writes each line as it
  happens. The lines are the same; two parts that speak within the same
  tenth of a second may come out in the other order.
- **The node's port is opened before the join check begins.** The Go
  program opens it on a goroutine started just before.
- **The settings file is looked at once a second** for a changed list of
  nodes. The Go program reads it each time the list is asked for.
- **A chain file that cannot be opened** ends the program with the Go
  program's sentence ("CRITICAL STORAGE FAULT: ...") and 2, without the
  lines Go's runtime prints after it about where in the program it
  happened. The reason inside the sentence is the storage library's own,
  and the two programs use different libraries.
- **A fault in the program is said in Rust's words** ("thread ...
  panicked at ..."), not in Go's ("panic: ... goroutine ..."). What
  follows is the Go program's: the whole program ends with 2, unless the
  fault was in the serving of one page, which ends that connection alone
  (`end_the_program_on_a_fault` in `cvn_miner`).
- **Which first block is shown when several machines hold another one**
  (number 104 in `PARITY.md`): the Go program shows whichever answered
  last, the Rust program the last in the order they were asked.
- **A port that is taken is told in Go's form with the system's own
  sentence.** On Windows that sentence is the same in both programs. On
  Linux Rust's library begins it with a capital letter where Go's does
  not, and the capital is made small; beyond that the wording is
  whatever the system gives each library.

Three more, asked for by Nikola by name on 4 December 2026. These are the
first places where the Rust program does better than the Go program on
purpose. The Go program still does as `PARITY.md` says under the same
numbers, and the answer files hold what it does.

- **A node that follows explorers alone moves over when its newest
  blocks are replaced** (number 78). The Go program asks for the page of
  ten blocks above its newest; if that does not join what it holds, it
  asks once for the page that ends at its own height and shows that page
  alone, and a branch no longer than its own is not taken, so nothing
  changes, round after round. The Rust program shows the lower page
  together with what it fetched above it, and goes on looking lower, a
  page at a time, until the explorer's blocks join what it holds: six
  pages for one explorer in one round, and never below the block
  following began from. Every header is still held to Bitcoin's proof of
  work, and a branch is taken only if it holds more work. (`ask_the_explorers`
  in `bitcoin_peers.rs`.)
- **A far end that showed itself a node and whose connection was over
  within two minutes is left alone** (number 58). The Go program calls
  it again within ten seconds, so anyone holds one of a node's eight
  connections most of the time for the price of one message, since the
  key messages are signed with is in the program. The Rust program
  leaves such an address alone like one that could not be called: two
  minutes for a stranger, and twice as long each time it happens again
  with no lasting connection between, up to an hour; twenty seconds each
  time for a seed or a node the owner named. A connection that lasted
  two minutes or more is called again at the next look, as before. What
  this does not stop: a far end that keeps talking, one small message
  every forty seconds, holds its place in both programs. That needs a
  node to have a key of its own, which waits until the Go program is
  frozen. (`run_uplink` and `Uplinks::ended_early` in `uplink.rs`.)
- **Two tables that only ever grew are pruned** (number 59). A moment
  before which an address is not called again is forgotten once it has
  passed; who is called, and when, is the same. An address that turned
  out to be the node itself is tried once more after an hour, and at
  most 200 are kept. How often an address's connections were over early
  is forgotten two hours after the last time. (`Uplinks::to_open` in
  `uplink.rs`.)

### The odd things mended on 5 December 2026

Most of the odd things in `PARITY.md` were mended in the Rust program on 5
December 2026, on Nikola's word. He named them: "25 with 26, 44, 45 and the
divisor of nought; 6, 46 and 47; 37; 42 and 43; 97 and 98; and 101", and
then "also fix all the oddities that have 'any' under 'when'". Asked where,
he chose for the rule mends (25, 26, 44, 45, the divisor of nought, 6, 46
and 47) "Rust, behind a height", and for all the others "Rust only". The Go
program and the answer files (`vectors\*.json`) were not touched: the Go
program still does as `PARITY.md` says, and the answer files hold what it
does. The table in `PARITY.md` gives the standing of each of the 108
numbers there were then (number 109 came with the backups). Below is what each mend does and where it is.

The rules behind a height. Two heights in a network's settings
(`network.rs`), `plain_sizes_from` and `published_randomx_from`. Both are
`None` on every published network, and a test holds that, so until a network
names one the Rust program judges every block as the Go program does. See
"Two rules a network switches on at a height" in `PARITY.md`. Since 12
December 2026 the development network names height 1 for these and for
the root of a block's transactions (follow-up 36).

- **A transfer whose size came written as anything but `0` is refused from
  a height a network names** (numbers 6, 46, 47). The Go program reads
  `-0`, `0.0`, `1e-400`, `null` and a number of thousands of digits as
  nought and takes the transfer. The reader now notes such a size; from
  `plain_sizes_from` a block that carries one is refused, a waiting one is
  refused for the next block's height, and a miner leaves one out
  (`size_is_refused_at`; `admit_sound` and `select_for_block` in
  `waiting.rs`).
- **A block's proof is worked out from a height a network names the way
  published RandomX makes a key's programs** (numbers 25, 26, 44, 45 and
  the divisor of nought). The Go engine differs from published RandomX in
  the places those numbers name. `Maker::Published` in `superscalar.rs` of `cvn-randomx`
  is written beside `Maker::AsGo`, and the block's height chooses between
  them. It draws a divisor again for nought, so the divisor that stops the
  Go program dead cannot happen that way. Numbers 26, 44 and 45 are
  written from published RandomX's source, and no key is known that
  reaches them.

A rule of the Rust program's own, added on 6 December 2026 on Nikola's
word, behind a third height in the same place, `transactions_root_from`,
`None` on every published network:

- **The digest of a block's transactions in its header is made from the
  root of a tree of them, from a height a network names.** The Go
  program's digest is a hash of every transaction's digest set end to
  end, so showing that one transaction is in a block takes the digest of
  every other. With the root it takes nine hashes for a full block, which
  is what a wallet that keeps no chain (a light client) needs.
  `transactions_root.rs` in `cvn-core` makes the root and the path and
  checks a path; `transactions_digest` in `block.rs` chooses by the
  block's height, and `transaction_path` there makes the path for a
  block. The tree is RFC 6962's and not Bitcoin's. The miner, the work
  server, the store's check and the chain all reach the digest through
  that one function, so nothing else changed. See "A rule of the Rust
  program's own" in `PARITY.md` for the exact form, how it was checked,
  and what a light client still needs.

  Read by four reviewers the same day. What they found and what was
  done: the miner and the work server had never run with the rule on
  (three tests added in `rule_heights.rs` of `cvn-node`; each of the two
  that hold a place failed when that place was broken); `holds` took a
  content digest of any form (it now refuses one that is not 64
  lower-case hex digits); a test of an endless path measured time and
  could fail on a busy machine (it now counts hashes); two blocks were
  held only to being "not sound" (now to the exact verdict); no block of
  an odd count was on a chain (one of three is); the script that worked
  out the answers was not in the repository (`tools\root_answers.py`);
  and the notes spoke of a block of 501 transactions, where a block
  holds 500 at most, its reward among them. 26 faults: 25 caught by the
  tests, one did not build.

  The whole of it together with the root, on 6 December 2026: `cargo
  fmt` clean, no word from the lints, 1,339 tests passed, none failed, 4
  left for when they are asked for, and the network's first block shown
  the same by both programs, byte for byte.

The chain and the store.

- **The store refuses a block that is not dated after its parent, or that
  claims more difficulty than the rule gives** (number 20). The Go store
  checks neither. `plan_store` in `chain.rs` of `cvn-core`, with the new
  refusals `NotDatedAfterParent` and `WrongDifficulty`. Where the block the
  difficulty rule reads cannot be read, the store does not hold the block
  to the figure, so a node with a damaged file can still put its own
  blocks back.
- **A parent that is there and cannot be read is this node's own damage**
  (number 27), where the Go program says the block is not judged
  (`judge_block` in `chain.rs`). A parent that is not held is still not
  judged.
- **A block refused for a coin that cannot be read says so** (number 28),
  where the Go store says "coin does not exist". `plan_store` notes the
  first such coin, and `StoreError::CoinCannotBeRead` counts as the node's
  own damage.
- **A branch is measured only from a block this node holds** (number 24).
  The Go program trusts its caller. `measure_branch` now gives no work and
  no proof if the hash given is empty or is not the block held at that
  height.
- **`.` is no amount** (number 9; `parse_cvn` in `amount.rs`), and **the
  check of a signature by itself takes only the form the transfer format
  takes** (number 11; `verify_signature` in `signature.rs`). The first has
  no caller in the program; the second has one, which already required
  that form.

Addresses and tables (`cvn-net`).

- **An address is counted under a name with no zone, and the room, the
  moment and the files of standing are kept right** (numbers 32 to 36, 38,
  39, 41). The zone is taken off an IPv6 address, so a link-local address is
  counted whole and every other IPv6 address by its first 64 bits
  (`address_key` in `room.rs`). An address that takes nothing from the room
  is not written into the table (`take_for`). A count of room stops at the
  largest number (all in `room.rs`). A moment too large to count is dated
  far ahead and never long past (`Moment::from_unix`). The file of
  refusals counts each address once and shuts out neither `0.0.0.0` nor
  `127.0.0.1` nor `::/64` (`take_refusals` in `standing.rs`). A host is
  asked for blocks once (`http_gateways`), and the newest moment of a node
  named twice is kept (`take`, both in `known.rs`).
- **A node the owner named by name is looked up, and its numbers are never
  refused** (number 37). `numbers_of_a_name`, `Privacy::look_up_owner_named`
  and `set_owner_lists` in `private.rs`. The lookup is on a thread of its
  own, at the start, when the settings file changes and every ten minutes;
  a name that fails keeps what was known, and a late answer for older lists
  is dropped. The Go program refuses by number, so the name never matches.
  `Program.look_up` in `run.rs` is handed in by `cvn-miner`.
- **An entry of another node's list that names loopback or has a zone is
  passed over** (number 40), unless the node was itself given a loopback
  address to live at, which several nodes on one machine are
  (`listed_peer_address` in `hosts.rs`). The Go program acts on a loopback
  entry.

How blocks and transfers travel.

- **A source that says "busy" or whose answer was lost is kept, and an
  announcer that gives way is not noted as having announced** (numbers 48,
  49). `wire_chain_status` in `asks.rs`; `follow_announced_block` in
  `relay.rs`. A node says someone subscribed only when the connection was
  taken (number 60, `register_subscriber`).
- **On a connection a node opened, an empty message uses none of the
  allowance, and a block or transfer that cannot be read, and a message not
  signed, each cost a point** (numbers 54, 55). `serve_uplink` and
  `flag_malformed_far_end` in `uplink.rs`. The Go program counts them for
  nothing on such a connection. Only the point is added: the owner is not
  told "not signed" there.
- **The time a seed last answered is kept whole, a node named again is noted
  afresh, and the port of a web address is read** (numbers 53, 56, 57).
  `last_seed_answer` and `Privacy::is_trusted_address` in `private.rs`;
  `note_candidates` in `uplink.rs`. An owner-named host at another port,
  written as a web address, is trusted only as it was written.
- **A block's identifier is asked the older way only after "not found"**
  (number 62; `Asker::block_hash` in `sync.rs`).
- **A pass remembers no source for delivering when the chain grew from a
  neighbour's blocks, and sets a source aside in the pass that finds its
  chain breaks a rule** (numbers 63, 64). `settle_with`, and
  `Ending::sent_a_block_not_valid` in `pass.rs`. The set-aside is only for
  a block that breaks a rule while standing on the block held below it.
  A source asked down its own connection is still spared if it left a
  question unanswered, as in Go.
- **A block with no identifier is a block that fails, and records of work
  that run backwards end the pass without blame** (numbers 65, 66). `follow`
  in `pass.rs`; the second says one sentence (`Said::KeepingUncounted`) and
  no branch wins by such records.

The router and Bitcoin.

- **By UPnP only an answer from the router's own address is believed, a
  description that points at another machine is not followed, and what
  stands between the tags must be an address that can be an outside
  address** (numbers 42, 43). `discover_gateway`, `is_believed`,
  `control_url_from_description` and `external_ip` in `upnp.rs`. With no
  gateway known the Go rule is kept. The fetches follow no redirect.
- **What a waiting node tells its owner goes by one reading of the clock**
  (number 79; `AnchorWait::look` in `anchor_wait.rs`).
- **A computer on the Bitcoin network is read as Bitcoin writes** (number
  80): a second greeting is not acknowledged again, a reply of headers is
  taken only if laid out as Bitcoin lays one out, and a count is written as
  Bitcoin writes one of any size. **A height too large for 64 bits is no
  answer** (number 81). `BitcoinPeer::greet`, `headers_of_reply`,
  `write_count` and `anchor_from_source` in `bitcoin_peers.rs`.

What arrives and what waits (`cvn-node`).

- **Whether waiting transfers are settled is asked again, and a new
  transfer is checked against the coins it spends** (numbers 67, 68, 69,
  93). `admit_sound` asks again which are settled, only when the table is
  full, at most once per height; the check of a new transfer is handed only
  the coins it spends; on a network without lanes the transfer that waited
  longest goes first (the paid lane of a sweeping network still orders
  equal fees by identifier, as in Go); a refused transfer is judged once
  and the answer is handed on (`waiting.rs`, `fill_block_from_candidates`).
- **A block placed on the newest block is passed on once, the placing says
  only what it did, and a parent counts as held only at the height below**
  (numbers 87, 88, 89, 91, 92). `arrivals.rs`, with
  `process_incoming_network_block`, `newest_block_changed_meanwhile`,
  `place_wire_block` and `keep_for_its_parent`. A block whose newest block
  changed meanwhile asks for a pass unless the chain holds it already.
- **An announced block that could not be placed is unmarked, but not while
  a pass runs or the node is behind, and a refused address is not counted
  against** (numbers 90, 94). `place_and_tell`; `Relay::forget_announced_block_arrived`
  in `relay.rs`; `Standing::note_fault` in `standing.rs`. A block kept for
  its parent that was asked for is told how it ended. A seed's sentence has
  a ten-minute moment of its own.

The pages and the work server.

- **The pages answer as they should** (numbers 70, 71, 73, 74, 75).
  A coin whose amount no node writes, or with no address, is passed over
  for the balances (`Balances::recount`); the balance of an address is found
  with spaces round it; the refusal for coin lists keeps its JSON label and
  has no `nosniff`; and a page that only reads answers 405 with
  `Allow: GET, HEAD` to anything else (`pages.rs`). Every caller found uses
  `GET`.
- **The work server counts places and refusals as it should** (numbers 82,
  83, 84). Giving back the place of an address that holds none changes no
  count; a refusal that has not ended survives a fresh count
  (`MinerLimits` in `work_server.rs`). A request for work before a login is
  answered "log in first" and the connection closed (`WorkServer::converse`).

The start of a node.

- **What the owner types is read and kept more carefully** (numbers 95 to
  101, 107). `--network` given twice with different networks ends the
  program; `--seeds` on a network with seeds of its own is said not to be
  used; a name with other capitals is said not to be read; blank entries in
  the list of nodes are dropped; a host that looks like an IPv4 number and
  is none is not a pool's address (`chosen.rs`). A setting that is no text
  is written back as its owner wrote it (`go_json.rs`, `run.rs`). A settings
  file with a mistake is copied before `--generate-wallet` writes over it
  (`generate_wallet`). A chain file another program holds is waited for, and
  the owner is told after five seconds and then once a minute
  (`open_chain_file`).
- **A Windows console has its colours switched on, a person is watching only
  at a terminal, and the processors are the fewer of two counts** (numbers
  102, 106, 108). `switch_colours_on`, `a_person_is_watching` (through
  `IsTerminal`) and `cores` in `machine.rs` of `cvn-miner`.

Not mended, and why. Number 29: calling a sound block this node's damage
because a damaged coin was in sight would stop a node on a sound block; the
check of the file at the start is the place for it. Number 30: reading the
records before the tie-break would cost a read of the disk for every losing
rival. Number 50: knowing whether the node holds a block by its identifier
needs a table from identifier to height in the chain file and a new question
of the chain, more than a mend. Number 72: the empty
`Access-Control-Allow-Origin` is what stops a web page open in the miner's
own browser reading the mining address off the node's small page; `*` would
let it. Number 77: only the name of an answer, and the one place that acts
on it already treats an empty run of headers as nothing. Number 84 in two of
its three parts (a nonce in capital hex taken as written, and `null`
answered "unknown method"): harmless. Number 105: nothing to mend, since
the Rust program already clears nothing there. Numbers 1, 2, 4, 5, 7, 8, 12,
14 to 19, 22, 51, 52, 61 and 103 wait until the Go program is frozen, since
each changes what nodes say to each other or accept from each other. Numbers
3, 10, 13, 21, 23, 31, 76, 85 and 86 are kept as harmless or never reached.
Number 104 was a fixed order in the Rust program from the start.

## Not ported from the files above

Nothing is left here. The last was the limit on how many large blocks are
read at once (`largeBlockDecodes` in `decode_limits.go`), ported on
6 December 2026: a block's message of more than 256 KiB from another node
waits for one of four places before it is read
(`decode_block_from_peer` in `wire.rs` of `cvn-core`), and gives the place
back however the reading ends. A block refused unread for its lists takes
no place, as in the Go program. The places are shared by the whole
program, as the Go program's are. Six tests hold it
(`tests\large_blocks.rs`). Of six faults put in on purpose, five were
caught by a failing test. The sixth, a place that is never given back,
makes the tests wait for ever and had to be stopped by hand: it shows,
but as a run that does not end, not as a failing test. No test shows
that the place is held until the reading has ended, since nothing
outside can see into the reading; the code lets the place go by name
after the reading (`drop(place)`), so that it cannot be let go sooner
without the line being moved. The two Go tests of large messages arriving together
(`frame_room.rs` in the tests of `cvn-net`) still hold a kept message by
keeping the node busy, not by taking the places.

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
| `file_check.rs` | `backup_test.go`, `backup_replay_test.go` | 5 |
| `backups.rs` | `backup_test.go` (added when backups were ported) | 11 |
| `full_check.rs` | `backup_replay_test.go` (added when backups were ported) | 16 |

A test node there is a chain in a file with a second copy of the chain in
memory beside it (`node.rs`). The copy in memory does the mining, so a sound
block can be made after the file has been damaged. Damage is written
straight into the file's tables, as the Go tests write into the database:
the records are the same JSON under the same names. "Nothing changed" is
asked of every table of the file, where the Go helper compares the coins,
the newest block and the stored height.

Ten of the 38 leave a part of the Go test out, each for the same reason:
the part needs something not ported yet.

- Eight left out the full check of a file, or a backup made and put back:
  the quick check was made in its place, of the node's own file after the
  node had stopped. They were given those parts back when backups were
  ported (see "Backups of the chain").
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

- **452 used a part that was not ported when they were counted**: the
  network between nodes, the pool, waiting transfers, backups and the
  full check of a file, the miner, recovery words. They were sorted by a
  script that follows what each test calls. Many have been translated
  since, with the piece each belongs to, and are counted in that piece's
  section under "Networking"; the script has not been run again.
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
tests now hold the same pages to the Rust program. The pages were copies,
kept in `vectors\pages`, taken from the Go repository at commit `d8f13c2`.
They were taken first at `4c47f2e` and again when both pages were mended
the same night; the tests passed against both. Since 16 December 2026 they
are this repository's own pages, at its top, and the tests read them there.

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
  waiting once the block is put back. There were no waiting transfers in
  Rust when it was translated, and a comment stands where each check was.
  Both checks are made now in the translation of the same test in
  `crates\cvn-node\tests\go_waiting\held_fifth.rs`.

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

Networking was the largest part of the Go program to port: about 6,900
lines in twelve files, against about 2,600 for everything storage needed.
It was ported in pieces, each checked before the next was begun. Every
piece in the table is done.

| Piece | Go files | Lines | State |
|---|---|---|---|
| Asking the router to open ports | `nat_traversal.go` | 346 | Ported, with a fallback added |
| A message on the wire: frames, the message key, the room large messages share, the allowance of messages | `gossip_mesh.go` (part), `security_harness.go` | about 500 | Ported |
| What a node remembers of the addresses it deals with: points, refusals, who delivered a block | `peer_standing.go`, `peer_cache.go`, `own_address.go`, and the list of peers in `decode_limits.go` | about 1,100 | Ported |
| How a block and a transfer travel, and questions down an open connection | `block_relay.go`, `chain_ask.go`, `gossip_mesh.go` (rest) | about 2,100 | Ported |
| Private and public nodes, and the outbound relay | `private_node.go`, `relay_uplink.go` | about 870 | Ported |
| Catching up with the network, and checking downloaded blocks on several cores | `sync_pass.go`, `proof_ahead.go` | about 1,600 | Ported, in two halves |
| What a node answers over HTTP | `http_api.go`, `block_races.go`, and the balances of `database_core.go` | about 600 | Ported |
| Where Bitcoin's headers come from | `bitcoin_peers.go`, and following a run of headers in `bitcoin_headers.go` | about 700 | Ported: following a run of headers, fetching them from the Bitcoin network and from block explorers, and the wait for the block a network starts from |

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
  reads are the Go program's, character for character (but for numbers 42
  and 43 in `PARITY.md`, mended on 5 December 2026).
- **Added, and not in the Go program:** when UPnP gives nothing, the router
  is asked by PCP (RFC 6887) and, if it does not speak that, by NAT-PMP
  (RFC 6886). Both were written from the two standards, whose message
  layouts were read again for this and are quoted in the tests.

Where UPnP works nothing is different from the Go program, but for numbers
42 and 43 in `PARITY.md` (mended on 5 December 2026): the other two ways
are not tried at all. This is the first improvement made during the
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

After private and public nodes and the connections a node keeps, run once
more after the last fault was taken out again and the reviewer's two
findings were mended: 487 tests pass in both builds, 3 more run only when
asked for; lint and format are clean.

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

### Private and public nodes, and the connections a node keeps: what was ported

Two more files of `cvn-net`. None of it is a rule of the chain. It decides
who learns a miner's address, and whether a node behind a home router is
sent blocks at all.

- **`private.rs`**: whether a node is private or public and what follows:
  what it says of itself, its hello and the list it gives, which nodes
  have answered a call and so may be passed on, whom it calls back, whom
  it trusts, and whom a private node may call. With it `Neighbours`, which
  puts this together with the nodes a node remembers.
- **`uplink.rs`**: the connections a node opens and keeps. Whom it opens
  one to, how long a node that could not be called is left alone, and the
  connection itself: what the node says when it opens, the hello every
  fifteen seconds, and what it makes of each message that comes down.

**The rest of the node now has answers for networking's questions about
other nodes.** The piece before asked them through `Node` in `chain.rs`,
and its tests answered with stand-ins. `Neighbours` has a function of the
same name for each, with the program's own rules behind it, and the tests
of this piece use it. What `Node` still asks that nothing answers yet is
about the chain: placing a block, checking a transfer, false work.

**Changed in a file of the piece before:** a read on a connection now
looks every tenth of a second whether this end has closed the connection
(`ReadUntil` in `wire.rs`, `Line::close`). The first run against the Go
program's answers showed why: a private node closes a stranger's
connection when a seed answers again, and on Windows the read that was
waiting on that connection did not end. The same held for a connection
that makes way for another when every place is taken, in the piece pushed
before. In the Go program closing a connection ends a waiting read at
once.

Not ported with it: reading the owner's own list of nodes from
`miner_config.json`, which is handed in; starting a node as private or
public and the loop that looks every twenty seconds whether the seeds are
quiet, which are the node's; and the count of large messages that were
not kept.

### Private and public nodes, and the connections a node keeps: how it was checked

- **2,266 answers of the Go program, none differing.** A Go tool
  (`node\answer_key_uplink_test.go`, built only when asked for) wrote down
  1,188 answers about the rules: 22 ways of starting a node, what a node
  says of itself in 16 settings, 14 hellos and 10 lists, 33 addresses
  under each of 7 settings (trusted or not, and whether a public node, a
  private node and a private node with quiet seeds may call it), 9 lists
  passed on, and 58 events of calling back in 7 runs. And 1,078 answers
  from 18 conversations with a Go node on a connection that node opened
  itself, the tool playing the node that was called: every message that
  came up, and what the node held after each. Four tests put the same to
  the Rust code (`tests\uplink.rs`). The conversations wait in real time
  and are held side by side, so the test takes about twenty seconds.
- **The first run found three differences, all from one fault in the Rust
  code**, the read that did not end, above. Mended; none differ now.
- **31 tests at the limits and on real connections, worked out by hand**
  from the Go code (`tests\uplink_by_hand.rs`): thirty minutes and ten
  minutes to the nanosecond, the ninety seconds counted from a whole
  second, 400 answers and 400 calls, eight connections, ten minutes and
  200 for the nodes another node named, and what the Go tool could not
  record because all its connections are to this machine. One test takes
  the 45 seconds it is about.
- **17 of the Go program's own tests, translated** (`tests\go_private`)
  by a helper, from six Go test files: 16 in full and 1 in part. The one
  in part leaves out two checks of the part that catches up, which is not
  ported, and which error a refused call gave. Three tests of the piece
  before that were in part, because these rules were stand-ins or the
  connection a node opens was not ported, are in full here. Every line was read. The helper changed one figure in each test
  to see it fail.
- **138 faults were put in on purpose**, one at a time. 123 were caught at
  once.
- **Eleven showed gaps in the tests, and each was closed** by a test
  worked out by hand: an address with no host trusted when the owner's
  list has an entry with none; a node shut out while a connection to it
  is open still heard; the newest block told to a far end that did not
  say it understands announcements; an announcement with an identifier
  that is none followed; a seed's answer down an open connection not
  counted as a seed's answer, twice; the far end not remembered, or not
  forgotten, four ways; and a connection not closed at its end while a
  table still names it. All eleven are caught now.
- **One was caught by the 45-second test**, which is left out of the run
  of every fault for its length and was run by itself.
- **Three cannot be seen from outside.** A read ends when this end closes
  a connection for two reasons, either of which is enough on this system:
  the read looks at a mark the closing sets, and the read asks again
  every tenth of a second and is refused on a connection that was shut
  down. Taking either away changes nothing a test can see. The third
  makes a read overrun its moment by less than a tenth of a second.
- **Six odd things the Go program does were found and kept** (numbers 52
  to 57 in `PARITY.md`).

### Private and public nodes, and the connections a node keeps: read by a reviewer

One reviewer read the two files, and what changed in `wire.rs`,
`line.rs`, `mesh.rs` and `chain.rs`, beside the Go originals, function by
function, without running anything.

- **No difference in the rules.** Every figure, every comparison at a
  limit, all ten sentences to the character, the order of the checks on
  a connection a node opened, and the order of its eight kinds of
  message are the Go program's. It found no lock that can stop the
  program and nothing a stranger's message can crash.
- **Acted on: a message was held back to be sent with the next.** Go's
  library sets every connection to send what is written at once. Rust's
  does not, so the tail of a block waited for the far end to acknowledge
  its head, up to a fifth of a second on each hop. Every connection is
  set so now (`Line::open`), with a test.
- **Acted on: the owner's own list could not be taken back.** With none
  listed the Go program goes back to the seeds; the Rust code kept the
  old list. It goes back now, and the owner's lists can be handed over in
  one go so that the two places they are kept cannot disagree
  (`Neighbours::set_owner_lists`), with a test.
- **Measured: how long a read waits after this end closes a
  connection.** The reviewer thought it might be half a second on
  Windows. It is 33 thousandths of a second on this machine.
- **Noted in `PARITY.md` as not the same:** a call does not leave from
  the address a node was told to live at; looking a name up is not under
  the call's time limit; who answered and who was called back go by the
  machine's clock; no connection is kept alive by the system.
- **Noted and left** (follow-up 11): a connection a node opened is noted
  as ended by plain code after its loop, so one whose thread came to a
  sudden end would stay noted as open and keep one of the eight places.
- **Four more odd things the Go program does, found by reading and kept**
  (numbers 58 to 61 in `PARITY.md`). Two of them are worth mending: one
  message lets a stranger hold one of a node's eight connections, and two
  tables grow for as long as a node runs.
- **Not compared by it:** the tests, the files reviewed with earlier
  pieces beyond following a call, and how a real node joins these parts
  together, since there is none yet.

### Catching up with the network, first half: what was ported

Catching up is ported in two halves. This is the first: whom a node asks
and how it asks. The second is the pass itself, which changes the chain.

One more file of `cvn-net`, **`sync.rs`**:

- the sources a node sets aside, excuses once, and remembers for having
  delivered;
- the nodes a pass may ask, in the order of how far they are trusted, and
  which of them is chosen;
- the search for where two chains part;
- how much of its own chain a node may replace, and the bookkeeping of a
  first download that nobody but the seeds has vouched for yet;
- when a pass may be started;
- the nodes an owner names with `--connect`, and the blocks a node sends
  in one answer;
- the three requests over HTTP, with the older ways of asking.

The tables are handed the moment, as before. What the rest of the node
knows (who answered a call, whom the node may call, who is shut out, the
nodes it remembers) is handed to the one function that needs it, so this
file leans on nothing but the questions put down an open connection
(`asks.rs`).

Not ported with it, and coming with the second half: the pass, the
download when a node starts, settling a first download, the reading and
writing of one figure in the chain file, and working proofs out on
several cores (`proof_ahead.go`).

### Catching up with the network, first half: how it was checked

- **1,446 answers of the Go program, none differing.** A Go tool
  (`node\answer_key_sync_test.go`, built only when asked for) wrote down:
  22 things an owner might name, 14 answers full of blocks, 315 figures
  of how much of its chain a node may replace, 16 heights kept from an
  earlier run, 51 events of setting sources aside and remembering them,
  the nodes to ask under 12 settings, the node chosen in 14, where two
  chains part in 28, the seeds that hold a block in 9, and what the Go
  program makes of 66 answers over HTTP. For those the tool was the other
  node: small web servers on this machine. Six tests put the same to the
  Rust code, with a web server of their own (`tests\sync.rs`).
- **Every one agreed at the first run.** So nothing had yet shown that
  these tests can fail; the faults below did.
- **17 tests at the limits, worked out by hand** from the Go code
  (`tests\sync_by_hand.rs`): ten minutes, a day, thirty seconds and three
  seconds, each to the nanosecond or the second the Go program counts in.
- **91 faults were put in on purpose.** 82 were caught at once. One made
  the faulty code itself go round for ever, which no test can do more
  than notice; the run's time limit did.
- **Eight showed gaps in the tests, and each was closed.** Two by asking
  the Go program four more questions (an address with a stroke after it,
  three ways; an answer one byte too long whose beginning is a whole
  answer). Six by tests worked out by hand: a seed left out on this
  machine only at the download port; the first kind of node asked whoever
  is shut out; a height this node holds no block at; a network with no
  limit; a seed that is this node itself; and 512 blocks in one answer.
  All eight are caught now.
- **The Go program's own tests of this piece** are nearly all tests of
  the pass, and are translated with the second half.

### Catching up with the network, first half: read by a reviewer

One reviewer read the file beside the Go original, and the source of the
web library the Rust code uses, without running anything.

- **The deciding and the bookkeeping are the same in every case it
  traced**, and so is the reading of a record, byte for byte, against the
  Go program's reader of a stream.
- **Acted on, a fault a stranger could use: an answer that sends the node
  elsewhere, with its body cut short, brought the thread that asked to a
  sudden end**, inside the web library. Anyone who says hello is asked
  how high their chain is, so anyone could send it. The reviewer worked
  the answer out from the library's source; a test written from that
  showed it. Such an answer is no longer followed at all, and comes back
  as the answer it is. The Go program follows one; no Go node sends one.
- **Acted on: a node that sent its record and held the line open was
  waited on for the whole of the time a request may take.** The Go
  program stops reading at the end of the record. So does the Rust code
  now, and it reads nothing of an answer that is not "done". A test
  showed six seconds before and none after.
- **Acted on: the machine's settings for a web proxy are no longer
  used.** The library applied them by rules of its own, to requests on
  this machine too.
- **Noted in `PARITY.md` as not the same:** redirects, the proxy, and an
  answer in pieces whose last piece is cut short.
- **One more odd thing of the Go program, kept** (number 62).
- **For the second half:** the reviewer notes that a pass which came to a
  sudden end would leave "a pass is running" set for good, unless that is
  given back whatever happens. It will be.
- **Not compared by it:** the Go libraries themselves, which were not on
  hand; it reasoned about them from memory, and the Go program's answers
  are what holds the Rust to them.

### Catching up with the network, second half: what was ported

The second half is the pass itself, which changes the chain. It is a crate
of its own, **`cvn-node`**, because it is the first code that needs the
rules, the chain file and networking together.

- **`keeper.rs`**: the chain a node keeps. One lock holds the chain still
  while it is changed, as the Go program's does. Placing one block on the
  newest block is here, and so is what a node says when a block is not
  stored, when blocks cannot be taken off, and when its own file is in the
  way.
- **`pass.rs`**: one pass, from choosing a source to what becomes of it;
  what starts a pass; and the pass that follows a block that was dropped.
- **`download.rs`**: the download when a node starts, settling it, and one
  look of the watchdog for a node that is ahead.
- **`own_damage.rs`**: the ten minutes a node waits after trouble with its
  own file, and the sentences it says.
- **`proofs.rs`**: proofs of work worked out on several cores ahead of the
  rules, and the answers kept for repeat checks.
- **`said.rs`**: every sentence of a pass, as the Go program words it.

What the pass asks of the rest of the node is one small list (`Others`):
which nodes may be asked, the three questions, and what follows when
blocks come off or go on. The node that answers it for real is not written
yet. The tests answer it over HTTP against web servers that play other
nodes, through the code of the first half.

Two things were changed in crates ported earlier, to carry this one:

- **The chain file can be shared between threads as it is** (`cvn-store`).
  A reading never waits for a write, and writes are made one at a time.
  Before, whoever shared it had to put a lock round all of it, and a
  reading would have waited behind a long write. Nothing about what is
  read or written changed. The Go program's database behaves the same
  way.
- **The height a download began from is kept in the chain file**, under
  the name the Go program uses.

Not ported with it: the node that joins this to networking; what becomes
of a block that arrives from another node, beyond placing it on the newest
block; and what the rest of the node does when blocks come off or go on.

### Catching up with the network, second half: how it was checked

- **983 answers of the Go program, none differing.** A Go tool
  (`node\answer_key_pass_test.go`, built only when asked for) played 48
  cases, 58 steps in all, with the Go node against web servers of its own
  making, and wrote down with each case everything needed to play it
  again: the blocks the node held, each other node's blocks and how it
  answered, the blocks a neighbour handed the node meanwhile, and what
  was spoilt in the node's own file. One test plays every case against
  the Rust node (`tests\pass.rs`), over HTTP, and compares after each
  step: the newest block, the work, every sentence the owner was told,
  which nodes were set aside, excused and remembered, the bookkeeping of
  a download, the waits after own damage, and how often each other node
  was asked for what.
- **Every answer agreed at the first run.** So nothing had yet shown that
  this test can fail; the faults below did.
- **What the cases are**: a source that is ahead, one that lies, one that
  is no better; a branch with more work, one that claims more than it
  proves, one that proves more and then breaks a rule; a source that
  stops answering, shares no block, sends nothing, sends blocks of other
  heights, or changes its mind; the limit on replacing blocks, with a
  download open, settled, and begun part-way; an older node that knows
  none of the small requests; two seeds, a node that delivered before,
  a node the owner named; a download of 640 blocks; a block arriving
  while chains are compared, while a branch is measured, while blocks
  are on their way, and while the chain is being changed; a coin that
  cannot be read, blocks that cannot be taken off, work that cannot be
  counted; and seven downloads, settled and not.
- **49 of the Go program's own tests, translated** (`tests\go_pass`), by a
  helper under the rules of `TRANSLATING.md`, and read afterwards. 4 are
  left out, each for a part of the node that was not ported then: a
  connection to a node that cannot be called, backups (translated since,
  with the backups, in `cvn-store`), the table of blocks kept for a
  parent, and passing a block on. Several are in part, each named where
  the missing check stood: what a node does with the sender of a block
  (shutting an address out, and the check of a block's work on arrival)
  comes with the piece after this one.
- **13 more of the Go program's own tests, of the first half**
  (`crates\cvn-net\tests\go_sync`): 8 in full, and the parts about
  sources of 5 tests that earlier folders hold in part. One is left out:
  it is of the mining hold.
- **238 faults put in on purpose, one at a time**, in `pass.rs`,
  `keeper.rs`, `own_damage.rs`, `download.rs` and `proofs.rs`. 196 were
  caught at the first run. 40 were not, and 2 were written so that they
  did not build. Tests were added in two rounds, 22 of them by a helper
  on 4 December 2026, each worked out from the Go code: what a pass does
  with a block the node already holds, with one it finds sound and
  cannot store, and with one that breaks a rule and is dated just ahead;
  when the bar of a download is drawn; what a download does pass after
  pass while a seed claims better; who is asked to vouch; and when a
  look for a lag is taken. Now 237 are caught. The one that is not
  changes nothing: a nonce below nought is refused two lines further on
  with the same outcome. Two of the new tests hold something the Go
  program does that a real node cannot meet (an answer filed under a key
  and a blob run together, and nodes the owner named being asked to
  vouch though no pass lists them); they are kept, and say so.
- **45 tests at the limits, worked out by hand** from the Go code
  (`tests\by_hand.rs`, `tests\proofs_by_hand.rs`, and one more in
  `crates\cvn-net\tests\sync_by_hand.rs`): the ten minutes after own
  damage to the nanosecond; a block dated 120, 121, 240 and 241 seconds
  ahead; the five minutes a pass may take; one pass at a time; a pass
  that comes to a sudden end; the watchdog at two and three blocks; a
  node asked down its own connection; and proofs worked out ahead. The
  proofs are tried with an engine that answers at once, since what is
  tested is when a proof is worked out and what is kept, not RandomX.

### Catching up with the network, second half: read by a reviewer

One reviewer read the crate beside the Go original, line by line, without
running anything.

- **It found no place where the Rust pass ends with another chain,
  another verdict on its source, or another sentence than the Go pass.**
  It worked out the order in which the Go function's four deferred calls
  run, and found the Rust order the same. All 41 sentences match to the
  character, the signs included.
- **Acted on: a reading of the chain waited behind a write.** A node
  asked how high its chain is while it took thousands of blocks off would
  have answered late, where the Go node answers at once from what it held
  before. The chain file is now shared without a lock round it (above).
- **Acted on: the rest of the node was told of blocks taken off with the
  chain held still.** The Go program does that on a thread of its own, so
  that putting transfers back can wait for the chain. So does the Rust
  code now.
- **Acted on: whether a source is still set aside was judged by one
  moment for the whole choosing.** The Go program looks at its clock at
  each node. Asking nodes that are not there takes seconds apiece, so a
  source whose ten minutes ended meanwhile was passed over until the next
  pass. A test worked out by hand holds it now, to the nanosecond.
- **Acted on: what the owner is to be told had no limit** until something
  takes it. 1,024 sentences are kept now, the oldest let go first.
- **Acted on: the first proof of a group is worked out before the other
  cores join in**, so that a key the engine has no memory for costs one
  failed try and not one for every core.
- **Noted in `PARITY.md` as not the same:** on a file that cannot be read
  at all, the Rust node puts one request fewer to the other node before
  both keep their chain.
- **Left as it is:** a pass can be run without what follows it
  (`run_one_pass`). The tests need it, and inside the crate only the
  function that does start what follows calls it.
- **Not read by it:** the pieces ported earlier, which it read only to
  follow the pass; and the tests.

### The transfers a node keeps waiting: what was ported

A transfer waits in a node from the moment the node takes it until a
block carries it. This is the part of `tx_rules.go` headed "Mempool",
and it went into `cvn-node` beside the chain a node keeps, since letting
a transfer in reads the coins of that chain.

- **`waiting.rs`**: the table of waiting transfers. One door lets a
  transfer in. It holds who makes way when the table is full, which
  transfer takes the place of others that spend the same coin, what is
  dropped after two hours, and which transfers a miner puts in a block,
  with the choice kept for five seconds for one newest block.
- **In `keeper.rs`**: the table joined to the chain. A transfer is let in
  against the coins as they stand (`admit_transfer`). A stored block
  takes its transfers out of the table. The transfers of blocks that are
  taken off go back through the same door, on a thread of their own, as
  in the Go program.

The moment is handed in and the coins are asked for through a function,
so the table can be tried without a chain file and without waiting two
hours.

Not ported with it: taking a transfer from another node or from a wallet
(the HTTP side and the node), passing it on, and the block a miner
builds round the transfers it chose (the miner).

### The transfers a node keeps waiting: how it was checked

- **408 answers of the Go program and 400 choices, none differing.** A Go
  tool (`node\answer_key_waiting_test.go`, built only when asked for)
  made 400 tables of made-up waiting transfers, 3,325 transfers in all,
  and wrote down what the Go miner chose from each. It also played six
  scripts of 102 events on small chains (transfers offered, time
  passing, blocks stored and taken off) and wrote down after each event
  what the node said and what it held. Two tests play both against the
  Rust table alone, and a third plays the scripts against a whole node
  with its chain file (`tests\waiting.rs`).
- **23 of the Go program's own tests, translated** (`tests\go_waiting`),
  by a helper under the rules of `TRANSLATING.md`, and read afterwards.
  Left out are the tests of the reward a miner writes into its own
  block, of the wallet and its gifts and renewals, of the node's web
  pages and of the pool: each needs a part that is not ported, and is
  named at the top of `tests\go_waiting\main.rs`.
- **11 tests at the limits, worked out by hand** from the Go code
  (`tests\waiting_by_hand.rs`): two hours to the nanosecond; a fifth of
  the table rounded down; two transfers that arrived at the very same
  moment; five seconds to the nanosecond; and a transfer exactly as
  large as a block's room. Six more were added for what the faults and
  the reviewer below turned up, 17 in all.
- **90 faults put in on purpose, one at a time** (lines of `waiting.rs`
  and of `keeper.rs`). 84 were caught at once, 3 of them only by the Go
  program's own tests. 1 did not build as written and was caught once it
  was written so that it does. 3 showed gaps in the tests, which are
  closed and seen caught: nothing tried a transfer that takes the place
  of two waiting ones and pays more than either but not more than both,
  and nothing told apart the height of the next block from the height of
  the newest, neither when a transfer is let in nor when a miner asks.
  2 make no difference and cannot be caught: asking for a choice from an
  empty table gives the empty choice with or without the line that says
  so, and a transfer cannot go into a block twice because its coins are
  noted as taken the first time.

### The transfers a node keeps waiting: read by a reviewer

One reviewer read the table and its joining to the chain beside the Go
original, without running anything.

- **It found the deciding the same**: the checks at the door and their
  order, every sentence a transfer is refused with, taking the place of
  waiting transfers, making room, the two hours, and the lanes of a
  block with every tie between two transfers.
- **Acted on: coins were read one at a time, each from the file as it
  then stood.** The Go program reads them inside one view of its
  database. With a block stored in the middle, the Rust node could have
  read one coin from before the block and another from after it, and so
  let in a transfer that is valid in neither state, or refused one with
  the wrong words. The chain file now gives one look at the coins
  (`StoredChain::with_coins`), and the table asks through it. A test
  stores a block in the middle of a look and finds the look unchanged.
- **Acted on: a file whose coins cannot be looked at emptied the
  table.** Every waiting transfer was taken for invalid and dropped when
  a miner asked. The Go program drops nothing then and gives the miner
  nothing, and refuses a new transfer with "coin database missing". So
  does the Rust code now.
- **Acted on: the height of the next block was counted from the height
  the node keeps**, where the Go program counts from the newest block as
  it reads it, which is nought if that block cannot be read.
- **Acted on: the five seconds of a miner's choice began when it was
  asked for**, where the Go program counts from when it was made.
- **Acted on: a machine that refused one more thread would have stopped
  the node** in the middle of taking blocks off. The work is now done at
  once by the thread that asked.
- **Written down in `PARITY.md` as not the same:** "node is not ready"
  is never said, and the moment a transfer arrived is read before the
  table is locked.
- **12 more faults** were then put in: the 4 above again against the new
  tests, the one that did not build, and 7 for these mends. All 12 were
  caught.
- **Not settled by reading, and left:** the texts of the errors for an
  address and a signature, which the answer files of the rules hold.
- **Not read by it:** the tests, and `waiting.json`.

### What a node answers over HTTP: what was ported

The pages other nodes, wallets and the block explorer read, and the web
server that serves them. It went into `cvn-node`, beside the chain the
pages are read from.

- **`pages.rs`**: every page of `http_api.go`, and which path leads to
  which page.
- **`web.rs`**: a web server. The Go program uses the one in its
  library. No Rust library answers as that one does in every case, and a
  node that answered a stranger's odd request differently could be told
  apart from the others, or break a client that had come to rely on what
  it got. So the server is written by hand, to do what the Go library's
  does as far as a request for these pages can reach: the same refusals
  in the same words, the same rules for keeping a connection, and the
  same bytes in an answer. It is about 1,250 lines and uses no library
  but the standard one.
- **`urls.rs`**: reading the address in a request as the Go library
  reads it (the path and its escapes, the question, tidying a path).
- **`balances.rs`**: what every address holds, kept beside the chain as
  the Go program keeps it: a block with only its reward is added, and at
  other times every coin is counted afresh.
- **`races.rs`**: the count of heights at which two blocks competed.

The chain a node keeps (`keeper.rs`) now brings the balances up to date
when it stores a block or takes blocks off. The chain file gives every
coin that can be read in one look (`readable_coins`).

Two things the pages need from the rest of the node, which is not
written yet, are asked for through the small list the pass already uses
(`Others`): whether an address is refused, and passing a transfer on to
other nodes. The seeds' addresses and the miner's address are handed in.

Not ported with it: starting the two servers on a node's ports with the
second port Windows may need (`serveSyncAPI`: the node's), the pages of a
node that runs a pool, and the block explorer's own page, which is a file
beside the program in both.

### What a node answers over HTTP: how it was checked

- **607 answers of the Go program, none differing.** A Go tool
  (`node\answer_key_pages_test.go`, built only when asked for) put 359
  requests to the Go program's pages and wrote down the status, headers
  and body of each answer. It sent 248 more down a real connection to
  the Go library's web server with the program's limits, and wrote down
  every byte that came back. Between them it changed what the node held
  54 times and wrote each change down. One test gives a Rust node the
  same chain, makes the same changes, puts the 359 to the Rust pages
  and sends the other 248 down a real connection to the Rust web
  server (`tests\pages.rs`). Of what comes back down a connection every
  byte must be the same but the date.
- **What was asked**: every page with the methods it expects and those
  it does not; dozens of untidy or oddly written paths and questions;
  transfers that are taken, refused, cut short, too large,
  and handed in from an address that is refused; the coin lists of one
  caller until it is refused; balances of every size, from one unit to
  eighteen digits, written straight into the file; coins written as no
  node writes them; the pages before and after a block, a block with a
  transfer, and blocks taken off; and down a connection: requests that
  are no requests, lines too long by one byte, bodies in pieces well and
  badly written, two and three requests in a row, old programs, and
  answers of 2,048 and 2,049 bytes.
- **The first 411 answers agreed at the first run.** 140 more were
  asked because a rule had been written with no answer to hold it, or
  because a fault put in on purpose had gone unseen. They found four
  differences, all mended: a lone `?` was sent on with a
  path that was tidied; bytes past ASCII were written in capitals where
  a request is sent on to; an old program that asked both to be kept on
  the line and to hang up was hung up on; and a body said to be very
  long and cut short left the connection open. The last 56 are the
  cases a reviewer named (below).
- **209 faults put in on purpose, one at a time**, in `pages.rs`,
  `web.rs`, `urls.rs`, `balances.rs`, `races.rs` and `keeper.rs`. The
  list was made before the web server was written again from the Go
  library's source, so 25 of its faults no longer found their line; they
  were pointed at the new code (as 28 faults, three of them needing a
  second place). 205 were caught by the tests as they stood. Three
  showed gaps, and a test was added for each: an old caller that asks to
  be kept on the line and is answered without a length, a plus sign in
  a path (a space only in a question), and a caller that ends its
  request among the header lines. One changes nothing: a request line of
  two parts is refused a step later with the same answer.
- **21 of the Go program's own tests, translated** (`tests\go_pages`),
  by a helper under the rules of `TRANSLATING.md`, and read afterwards.
  15 in full and 6 in part. 12 are left out: 10 need the wallet, which
  is not ported, and 2 are in `cvn-core\tests\go_sweep` already. The
  helper put one wrong figure into each translated test in turn, and
  each failed on it.
- **18 tests at the limits, worked out by hand** from the Go code and
  the Go library's (`tests\pages_by_hand.rs`), with a clock the test
  sets and limits of time a fraction of a second long: the allowance of
  coin lists to the half second; the four lists made at once; the ten
  seconds between fresh counts; a block counted once; a block that takes
  the place of another; the balances of a file that is opened; races to
  the 4,097th height; a caller that stops in the middle of a request, a
  body that stops coming, and a connection left idle; the one limit the
  Go program does not have; the date; a body in pieces that arrives a
  part at a time; a refusal said at once; and a caller that does not
  take its answer.

### What a node answers over HTTP: read by a reviewer

One reviewer read the pages, the web server and the reading of addresses
beside the Go program and beside the Go library's own source, which is on
this machine, without running anything. It found nothing in the pages
themselves, in the count of races or in the balances. In the web server it
found one fault that would have brought a connection down, four ways a
stranger could tie the server up, and seventeen cases in which it did not
do as the Go library does. None was a case the answer file asked: the
tool sends each request in one piece and then hangs up its side.

- **Acted on: a body in pieces that arrived after its head brought the
  connection's thread down.** The server looked for the line of a piece
  where it had been before more was read. A wallet that sent a transfer
  in pieces over a slow line would have had no answer. The reading was
  written again, and a test sends a body in pieces a part at a time.
- **Acted on: four ways to tie the server up.** What had been read from a
  connection was never let go of while more kept coming; it is now. A
  body in pieces could carry any amount of notes beside its data; it may
  now carry as much as the Go library allows and no more. The time for an
  answer was counted afresh at every write; it is now one moment for the
  whole answer, and the answer is handed over a piece at a time so that
  the moment is looked at. A system that would hand over no more callers
  was asked again without a pause; the server now waits as the Go library
  does. A connection also took two of the system's handles and now takes
  one.
- **Acted on: a list of an address's coins, and a fresh count of the
  balances, loaded every coin into memory at once.** They are now shown
  one at a time, as the Go program reads them.
- **Acted on: the seventeen cases**, each from the Go library's source:
  what is wrong with a request is said as soon as it is met and not when
  all of it has come; no more than 500 headers; empty lines after a POST
  are passed over; a question of more than 10,000 parts is not read; a
  body in pieces may not say that a length or an encoding will follow
  it; the lines after the last piece are read as headers are; the size of
  a piece is read to the letter; an older caller is not told that the
  connection ends; a body shorter than it says ends the connection if no
  page read it and does not if one did; a request to be joined through
  never has its body read; a host with two colons, a bracket inside it or
  a zone without a name is no host; a header that goes on over a line of
  blanks keeps a blank at its end; a first header line that begins with a
  blank is told apart by its length; the name of this machine is compared
  as the Go program compares it, a long s for an s; an address that is
  bytes and no letters is nobody's; and a place for a coin list is kept
  until the list has been sent.
- **Each of these now has an answer of the Go program**, 56 more
  requests in all, and all agree. One of them could not be kept: a caller
  that is refused while it is still sending may or may not read the
  refusal from the Go program, depending on the moment, and a smaller
  request was asked in its place.
- **Written down in `PARITY.md` as not the same:** after every refusal
  the Rust server waits up to half a second for the caller to hang up,
  where the Go library does so only after a request that is too large.
- **Not settled by reading, and asked of the Go program since:** the
  longest line of a piece, and a version the server does not speak with
  an encoding it does not know.
- **Left as it is:** of two coins of one transaction and one amount the
  Rust list always gives the lower first, where the Go program's sort may
  give either once an address has more than twelve coins.
- **Not read by it:** `pages.json`, and how a transfer is read and let
  in, which earlier pieces cover.

### Following Bitcoin's headers: what was ported

The first part of the piece "where Bitcoin's headers come from": what a
node does with headers once it has them. It is rules and no networking,
so it went into `cvn-core` (`bitcoin_chain.rs`): a chain of checked
headers from a starting block, the checks on each header that is to
follow, taking the branch with more work, and the blocks a node names
when it asks for more. This is `bitcoinHeaderChain` of
`bitcoin_headers.go`, which the earlier port of that file had left out.

Fetching the headers from computers on the Bitcoin network and from block
explorers (`bitcoin_peers.go`), waiting for the block a network starts
from (`anchor_wait.go`), and watching for a second first block
(`genesis_watch.go`) came next: see "Where Bitcoin's headers come from"
below.

### Following Bitcoin's headers: how it was checked

- **96 answers of the Go program, none differing.** A Go tool
  (`node\answer_key_bitcoin_test.go`, built only when asked for) made a
  small Bitcoin of its own, with a period of eight blocks, the same every
  time it is run. It wrote down what the Go program says of 14 starting
  blocks, and what it did with 56 runs of headers in 11 scripts, and
  what it holds at 26 heights afterwards. Two tests show the Rust chain
  the same (`crates\cvn-core\tests\bitcoin_following.rs`).
- **What the runs are**: headers that follow; headers held already;
  headers that begin beyond the newest, or with some of another chain,
  or come in the wrong order; one of the wrong length; one that names
  another block, states the wrong target (at an ordinary block and at
  the first of a period), does not carry its work, or is dated at the
  middle one of those before it, a second later, two hours ahead of the
  clock and a second more; branches of fewer blocks, as many, and more;
  a branch of fewer blocks and more work; a branch that is good until it
  breaks a rule; a slow period at the easiest target; and a target that
  moves three times.
- **Every answer agreed at the first run**, so the faults below are what
  shows that the test can fail.
- **29 faults put in on purpose, one at a time.** 26 were caught at
  once. 2 showed that no run tried a period slower than the rules allow
  for; two scripts were added and both are caught. 1 makes no
  difference: looking again at headers that are held already finds them
  good again.
- **The Go program's own three tests of this part** are translated
  (`tests\go_bitcoin`), and pass. The reviewer read it with the rest of
  the piece.

### Where Bitcoin's headers come from: what was ported

The rest of the piece: fetching the headers, waiting for the block a
network starts from, and watching that block afterwards.

In `cvn-net` (`bitcoin_peers.rs`): a message as Bitcoin writes one, the
greeting and the question for headers, a connection to a computer on the
Bitcoin network, and the follower that keeps three of them and asks the
explorers when they bring nothing new. With it the part of
`anchor_wait.go` that asks explorers for one block and takes the header
two of them agree on. What lies outside the program is one trait,
`BitcoinSources`: where computers are found, which explorers there are,
and how one is asked. `TheInternet` is the real thing; the tests hand in
their own.

In `cvn-node`: `anchor_wait.rs` is settling the anchor before a node
starts (`resolveGenesisAnchor`, with `argumentValue`), reading the anchor
file, and the wait itself, one look at a time, with each thing the owner
is told as a value. `genesis_watch.rs` is the watch: whether Bitcoin has
replaced the block a node started from, whether the seeds hold another
first block, and one round of both.

Three small things were added to `cvn-core` for it: the starting block's
header as a constant, `use_anchor_header_with_limit` (the Go tests follow
a small Bitcoin by changing a variable; here the limit is handed in), and
a reader of a list of records for a page of blocks (`json.rs`).

Not done:

- **Asking an explorer over `https://`** was not done when this was
  written. It is now: see "Built on Nikola's word on 4 December 2026"
  below.
- **The loops are the node's.** Waiting between looks is here
  (`wait_for_genesis_anchor`); the watch's five minutes between rounds,
  and showing its warnings, come with the node that joins the pieces.
- **The time of day** before some of the lines a waiting node prints is
  the caller's to write. The Go program writes it in the machine's own
  time zone.

### Where Bitcoin's headers come from: how it was checked

- **360 answers of the Go program, none differing.** Two Go tools
  (`node\answer_key_fetch_test.go` and `node\answer_key_anchor_test.go`,
  built only when asked for) played a computer on the Bitcoin network and
  block explorers on this machine and wrote down what the Go program
  did. Seven tests show the fetching the same
  (`crates\cvn-net\tests\fetching.rs`), and two the wait and the
  settling of an anchor (`crates\cvn-node\tests\anchor_wait.rs`).
- **How the follower is held.** The computer that stands in for the Rust
  code answers with the very bytes the Go tool's computer answered with,
  and only if it is asked what that one was asked: a question that
  differs by a byte fails the test. The explorer must be asked for the
  same paths in the same order. So the 47 rounds hold not only where a
  follower ends up but what it asks on the way.
- **How the wait is held.** The Go node printed; its tool cut what was
  printed into phases, wrote each time of day as `<time>`, and gave a
  line printed many times running once. The Rust wait is put through the
  same phases with the same chains and the same answers from explorers,
  and must print the same. Where the Go tool let a real minute pass, the
  clock handed to the Rust code is moved on. A line said twice within a
  minute would be hidden by the Go tool's way of writing, so the Rust
  test counts for itself that nothing is said twice.
- **Every answer agreed at the first run** of both files, so the faults
  put in on purpose (below) are what shows that the tests can fail.
- **The Go program's own tests, translated**: the three of
  `bitcoin_headers_test.go` about following (`cvn-core`,
  `tests\go_bitcoin`), and four about fetching and about explorers that
  agree (`cvn-net`, `tests\go_bitcoin_peers`). A helper translated the
  four; every line was read.
- **By hand, what the answers do not reach**
  (`cvn-net\tests\fetching_by_hand.rs`, 33 tests, 25 of them by a
  helper; and fourteen at the end of `cvn-node\tests\anchor_wait.rs`):
  each wait is one span
  and is kept to; three connections are kept of eight that answer; the
  real fetch from an explorer over a connection on this machine (a good
  answer, one that is not good, one too long, one in pieces, one cut
  short, none at all); a slow explorer is not waited for once two agree;
  the two intervals of a waiting node, which the Go program's printing
  cannot show; the seeds compared; and the watch's round.
- **151 faults put in on purpose, one at a time**, in `bitcoin_peers.rs`,
  `anchor_wait.rs` and `genesis_watch.rs`. 137 were caught at the first
  run. 13 showed gaps, and each now has a test: one more computer for the
  Go tool to play (an acknowledgement and nineteen other messages, which
  is no greeting), and twelve tests worked out from the Go code (a height
  that is the starting block's own, when the names are looked up again,
  an explorer that is not asked once another had everything, a hash that
  is no hash, an answer that is neither done nor a fault, a file of blank
  space, how a date is written, Bitcoin at the height not counting as
  short of it, explorers that give no height not counting as near, and
  the lines to the Bitcoin network being closed). A second run shows all
  13 caught. One cannot be caught here: that calling a computer has a
  limit of time. A call that hangs needs an address that swallows what
  it is sent, and no test reaches past this machine.
- **Not checked against the Go program**: `genesisWarning`, the line
  about seeds on another first block. The Go function asks the seeds
  over the network and reads the chain file, and seeds on this machine
  are left out by the program itself. Its sentence was typed into the
  test from the Go file.

### Where Bitcoin's headers come from: read by a reviewer

One reviewer read the three Rust files against the Go files, statement by
statement, with the tests and the two Go tools. It ran small Go and Rust
programs of its own and changed nothing.

One real difference, mended:

- **A height too large for 64 bits with something after it.** Go reads a
  number from the left and stops where it grows too large, so
  `99999999999999999999x` is "too large" and comes back as the largest
  number there is. The Rust code looked at every byte first and called
  it no number, which gives nought. It showed only where one block is
  asked of several explorers: a waiting node would have said the
  explorers did not answer where the Go node says Bitcoin has reached
  the height, and the watch would not have counted an anchor as settled.
  The Rust code now reads as Go does. Ten texts and two look-ups were
  added to the Go tool for it, and the Rust code agrees with all of them.

Five places where a wrong figure would have gone unnoticed, each now held
by a test worked out from the Go file:

- how much of an explorer's answer is asked for (4,096 bytes of a small
  answer, 256 KiB of a page), which no recorded answer was long enough to
  reach;
- the three hours a block's date may be from the clock, which the
  recorded scripts tried only with blocks dated decades away;
- the waits and the figures at the head of `bitcoin_peers.go`, which no
  test compared with the Go program's;
- "once a minute", which the recorded minute held from one side only;
- that the names are not looked up while twice as many addresses are
  left as connections are missing.

Two things it noted that are kept as they are and written down: the
threads that look names up are not stopped when the five seconds are
over (a name that is never answered leaves one behind at each look-up, at
most once a minute), and the Go program reads its own first block twice
when it warns of seeds on another, where the Rust code is handed it once.

It found everything else the same, and said what it had looked at: the
messages and counts, the greeting and the question for headers with
their limits, who is kept and who is closed, a follower's round and who
is said to have been reached, the reading of a page of blocks with the
Go reader's habits, texts that are not valid text, the anchor settled
before a start, the vote among explorers, the three moments a minute is
measured at in one look, every printed sentence character for character,
the date, both warnings, and that nothing a stranger sends can stop the
program or make it wait or hold memory without limit.

### The miner: what was ported

What a miner decides before it tries a nonce, and the miner that is part
of the program. Both are in `cvn-node`.

`miner.rs`: the block a miner builds (`buildBlockContents`, and the form a
pool uses to divide the reward), the date it gives the block, whether it
must wait for its clock, whether it holds back while the rest of the
network may have moved on, the words the owner is told that in, and what
the miner's window shows. This is `mining_readiness.go` and the second
half of `builtin_miner.go`. The rule for holding back and one look of the
check are here; asking the other nodes how far they are is handed in, and
the loop that looks every five seconds is the node's.

`built_in_miner.rs`: one worker (`miningWorker`), step for step, and how
many threads mining may use (`miningThreads`).

Two small things were added below it: `next_difficulty_from` in
`cvn-core` and `next_difficulty_after` in `cvn-store`, which give the
difficulty of a block built on a block the miner holds in its hand. The
Go miner asks for exactly that, and not for the difficulty on whatever
the newest block has become since.

Not done:

- **The fast miner** (`fast_miner.go`), which starts the CVN edition of
  XMRig beside the node and stands the built-in miner down, was not done
  with the miner. It was done on 7 December 2026: see "The fast miner"
  below. The built-in miner still mines with the checking engine, which
  is thousands of times too slow to earn anything (follow-up 2).
- **The work server** (`stratum.go`), through which miners of other
  makes are given work, came next: see below.
- **Starting the workers** (`startBuiltInMiner`) is the node's.

### The fast miner (7 December 2026)

Nikola asked for it on 7 December 2026, after mining on the development
network with the built-in miner at 88 hashes a second: the Go program,
when it found the CVN edition of XMRig in a folder `xmrig-cvn` beside
it, ran that and showed it in its own window, and the Rust program
should do the same. This changes what was decided on 6 December 2026
(follow-up 32, "Mining after the change-over"): the miner built into
the node stays the safe, slow one, and the program now starts the fast
one itself where it is found. (The built-in miner did not stay so: see
"Made faster" under the built-in miner, 10 and 11 December 2026.) Running XMRig by hand against the work
server still works as before.

What it does, which is what the Go program does:

- **Nobody has to choose.** With nothing said, a file `xmrig`
  (`xmrig.exe` on Windows) in `xmrig-cvn` beside the program, one folder
  further down, or beside the program itself is the choice. `--miner`,
  `CVN_MINER` and `"miner"` in the settings file say otherwise, and
  `--xmrig-path` and `"xmrig_path"` point to one kept elsewhere. Only
  beside the program is looked, never in the folder it was started from.
- **Only the CVN edition is started.** The program found is run with
  `--version` and must answer with a first line that begins `XMRig-CVN`.
  One that is not found, cannot be asked or is another edition is said
  so in one line, and the built-in miner mines.
- **It is started with the Go program's command line**: the work server
  at `127.0.0.1` and its port, the mining address, `rx/0`, no donation,
  no colours, a speed line every ten seconds, `--keepalive`, and `-t N`
  when `--threads` asks for fewer than the machine has.
- **What it prints never reaches the screen.** Its speed is read from
  its speed lines and shown in the miner's window for 45 seconds after
  each. Lines about large pages, the dataset, the processor tuning,
  errors, failures and refusals go into the window's list under
  `[FAST MINER]`. Stale jobs are not shown, and neither are its retries
  while the node hands out no work.
- **It is kept running.** Stopped, it is started again after five
  seconds. One that has not connected within 40 seconds is stopped; time
  in which the node would let no miner in (catching up, held back, or
  its newest block dated ahead of the clock) does not count. After three
  runs in a row of under a minute, or five stops in ten minutes, the
  built-in miner takes over and the owner is told.
- **It never outlives the node.** On Windows it is put in a job the
  system closes when the node ends for any reason; on Linux the system
  is asked to stop it when the node ends. This is the only new `unsafe`
  code, and it is in `cvn-miner\src\machine.rs` with the rest of what is
  asked of the system; `cvn-node` still has none.

Where it is not the Go program's, and why:

- **Why a program could not be started is told in Rust's words.** The
  sentence around it is the Go program's; the reason inside it comes
  from the system through Rust's library and reads differently from
  Go's (`exit status 3` is the same; a file that is no program is not).
- **A started miner is looked at every 50 milliseconds** until it has
  connected, where the Go program looks every 250. The 40 seconds are
  counted the same.
- **A speed written in sixteens** (`0x1p4`) is read by Go and not here.
  XMRig writes none.
- **The settings file is the one read at the start.** The Go program
  reads it again when it starts the miner, a moment later.
- **A node told to end ends its fast miner.** The Go program has no such
  switch; here tests use it.
- **On Windows the job is given the handle Rust already holds** for the
  miner, where the Go program opens the process again by its number.

How it was checked:

- **Nine of the Go program's tests, translated** (`tests\go_miner`):
  what is read from XMRig's lines, which edition is accepted, the
  command line, the retries that are not shown, a miner that connects
  and reports a speed, one that never connects, one that fails every
  time, one that keeps stopping, and the time to connect that waits
  while the node lets no miner in. As in Go, the test program is started
  a second time to play XMRig. The last of the nine is in part: what the
  node says of itself is stood in for.
- **Two tests by hand** (`tests\start_by_hand.rs`, `tests\go_miner`): a
  file beside the program that says it is the CVN edition is started,
  the built-in miner stands by, and after three failed starts takes
  over; and a program found is asked which edition it is wherever the
  owner pointed.
- **The CVN edition itself answers `--version` as expected**
  (`XMRig-CVN 6.26.0`, the copy in `E:\cvn_node\xmrig-cvn`).
- **Tried on the development network, on Windows, on 7 December 2026.**
  Nikola stopped his node, copied `E:\cvn_node\xmrig-cvn` beside a
  release build of commit `bfbf1c5` in `E:\cvn_devnet`, and started the
  node with nothing said about which miner to use. The program found the
  CVN edition of XMRig (6.26.0), started it, and showed its speed in the
  miner's own window: about 17,000 hashes a second, where the built-in
  miner had given 88. Blocks 10886 to 10895 were found by it and stored,
  and at block 10896 his node and two of the seeds (207.148.67.11 and
  64.177.44.185) named the same newest block.
- **Not tried: on Linux**, where the project has run the Rust program on
  no machine of its own; a run of hours; and a fast miner that fails on
  a real network.

Found on the way, and mended in a change of its own: the watcher of the
settings file took its first look from its own thread, so a change made
to the file in the moment before that thread ran was taken for how the
file stood at the start and never read. On a busy machine the test of it
failed about one run in two, and before this change every run. The first
look is now taken before the thread is started.

### The miner: how it was checked

- **2,783 answers of the Go program, none differing.** A Go tool
  (`node\answer_key_miner_test.go`, built only when asked for) wrote down
  what the Go miner decides: dates, waits, holds, what its window shows,
  what the owner is told of a hold, and on four small chains the blocks
  it builds (with nothing waiting, with transfers that pay fees, with a
  reward too small to be a coin, with the vault paying out, and divided
  as a pool divides) and 238 dates. Five tests show the Rust miner the
  same (`crates\cvn-node\tests\miner.rs`). A block is compared as the
  text the Go program writes for it, character for character.
- **Every answer agreed at the first run.**
- **16 of the Go program's own tests, translated** (`tests\go_miner`), by
  a helper: the hold, the window, the dates a miner chooses (with the
  simulation that shows choosing dates pays nobody more than its share),
  and the fees in a block. Tests of the pool wait for the pool; those of
  the fast miner came with it (see "The fast miner").
- **40 tests worked out by hand from the Go code**: 32 by a helper
  (`tests\miner_by_hand.rs`) on one look of the readiness check, asking
  the other nodes, the number of threads, and a worker on a small chain
  mined with the fast hash (it mines, stands by for each of four
  reasons, counts its hashes, two workers make one line of blocks, a
  worker stops when told); and 6 more on a network that mines with
  RandomX (`tests\miner_randomx_by_hand.rs`), with engines that stand in
  for RandomX: a nonce is four bytes, a block is built afresh after ten
  seconds, a hash the engine cannot give is waited out, what a worker
  hashes is what its node checks, a height whose block was refused is
  given back, and a block is given up within four hashes of the newest
  block changing.
- **72 faults put in on purpose, one at a time**, in `miner.rs` and
  `built_in_miner.rs`. 67 are caught by a failing test, and 2 by a test
  that never ends under the fault (a worker that mines while it is held
  back, or while the chain is being changed, is waited on for ever by
  the test that watches it stand by). 3 change nothing: the last reason
  of a hold kept when the hold ends (the next hold is told of anyway);
  the second look at whether a height is claimed (the claim itself fails
  a line later); and as many threads as the machine has asked for by
  name (which is all of them either way). Two of the 67 were caught only
  after the tests on a network that mines with RandomX were written.
- **Not tested yet**, by the reviewer's reckoning: a worker with
  transfers waiting or a vault that pays out (the block it would build
  is tested, but through the same calls copied into a test, not through
  the worker); a worker's date when a halving can be claimed; and
  another block taking the newest block's place at the same height
  while a worker has just found one.

### The miner: read by a reviewer

One reviewer read the two Rust files against the Go files, statement by
statement. It changed nothing and ran nothing. Two differences, both
mended:

- **The height the network was heard at was two figures.** The Go
  program keeps one, which a pass that compares chains and the miner's
  readiness check both write, and which the download's progress and the
  miner's window both read. The Rust code kept one in the node and
  another in the miner's hold, so the window would have said "CATCHING
  UP with the network" where the Go window says how far the node has
  got. A hold now shares the node's figure (`MiningHold::sharing`), and
  a test holds the two to be one.
- **A worker read the newest block without waiting for the chain to
  stand still.** The Go worker takes the read side of the lock that
  holds the chain still, so it stops while a block from elsewhere is
  being checked and stored. The Rust worker went on hashing on the old
  block, and could have said it had found a block that was then
  refused. It now reads as the Go worker does, and so does the work
  server.

It named seven lines no test held. Four have tests now (above). Three do
not, and are written down under "Not tested yet".

### The work server: what was ported

The server that miners of other makes connect to (`stratum.go`), as a
node that mines for itself runs it: a line of JSON for each request, a
login that names the address to pay, work handed out and pushed when the
newest block changes, a nonce handed in and checked as any block is, and
the limits on connections and on answers without the work, which the Go
program keeps in `pool.go` and applies to every miner that is not on the
node's own machine. It is `work_server.rs` of `cvn-node`.

Three readers were added to the JSON code of `cvn-core` for it: a request
with its number and what it hands over kept as written, texts read from
an object with faults passed over (the Go program does not look whether
that reading went well), and a value written again without blank space
as Go writes one.

Not done:

- (Done on 12 December 2026: what a pool adds, a miner's own difficulty,
  shares, and the reward divided in the block. See "Running a pool and
  mining at one".)
- **The figures the Go tests change** (how long a connection has to log
  in, how often a miner may be built fresh work, the limits on answers
  without the work) are fixed when a server is made.
- **Starting it** on a network's port is here (`WorkServer::start`); the
  port itself is not yet among the settings the Rust code keeps for a
  network, and is handed in.

### The work server: how it was checked

- **760 answers of the Go program, none differing.** A Go tool
  (`node\answer_key_work_test.go`, written by a helper to a plan, built
  only when asked for) held conversations with the Go server on this
  machine, on a chain that mines with RandomX: 13 scripts of 276 steps,
  with every line the server sent, whether it hung up, how many miners
  were connected, the node's height and what the owner was told after
  each; and 552 calls to the limits. One test plays 12 of the scripts
  (208 steps) and all the calls against the Rust server
  (`crates\cvn-node\tests\work_server.rs`), finding its own nonces with
  the checking engine, and takes about a minute. The mining blob changes
  with the clock, so it is written as `<blob>` with its length and its
  two ends; everything else is compared byte for byte.
- **What the scripts are**: a miner that logs in, hands in a nonce
  without the work and one with it, and is pushed work for the next
  block; sixteen forms of a login and eleven of a request's number;
  lines that are no request, too long, or two at once; requests before a
  login; logging in twice; work asked for more often than once a second;
  nonces for jobs that are unknown, malformed or forgotten; thirty
  nonces without the work; a node that is not ready; two miners; and a
  connection that does not log in in time.
- **Every step agreed at the first run.** The helper spoilt the answer
  file once to see the test fail, which it did in 44 places.
- **One script is not played**: a node that is catching up. No test can
  yet put a node into that state from outside.
- **4 of the Go program's own tests, translated**
  (`tests\go_work_server`): a miner of another make finds a block, a
  miner without an address is refused, the server runs only on a network
  that mines with RandomX, and the work value is read last byte first.
- **29 tests worked out by hand from the Go code**
  (`tests\work_server_by_hand.rs`), most by a helper, for what the
  recorded conversations cannot show: a request sent without its newline
  and a connection that sends nothing or keeps talking without logging
  in; a request's number sent back byte for byte; the limits in a real
  conversation, from another address of this machine (32 connections,
  three answers without the work) and at their edges; a node that is
  catching up, and one whose newest block is dated ahead of its clock;
  work pushed within a second of a new block and again after fifteen
  seconds; the eight jobs that are remembered; where the server
  listens and what it says of that; and the words of a refused login
  and of a block found.
- **65 faults put in on purpose, one at a time**, in `work_server.rs`.
  58 of the first 63 were caught at the first run. Of the five that
  were not, three have a test now and are caught: a host that keeps its
  place in the table after its last connection has gone, work handed
  out while the newest block is dated ahead of the clock, and the time
  to log in beginning again with every line. One was a fault that
  changed nothing as it was written (it took nought jobs off a list of
  eight); it was put again as the number of jobs kept being seven and
  being nine, and a new test catches both. The last changes nothing
  anyone can see: a carriage return left at the end of a line is blank
  space to the reader of a request. So 63 are caught and 2 change
  nothing.
- **One test failed once under load, and was the test's own fault.** Two
  tests read the count of miners the instant a login was answered. The
  server answers and only then counts, as the Go server does, so on a
  busy machine the count could be read a moment early. It happened once,
  when the staged files were run by themselves before a commit. Both
  tests now wait for the count.

### The work server: read by a reviewer

One reviewer read the Rust server against the Go server and Go's own
library, and ran small Go programs to see what the library does. Four
differences, all at the edges:

- **A request sent without its newline.** When the time for reading runs
  out, Go's line reader hands over what it has, and the Go server
  answers it; the Rust server hung up. So a miner that sends a login
  without a newline and waits is logged in by the Go node after thirty
  seconds. Mended: what has come of a line is a line when the reading
  stops.
- **A request's number with bytes that are no text** is sent back as it
  came by the Go server; the Rust server put a replacement character in
  its place. Mended: the number is sent back byte for byte.
- **An address good on one network link only** (IPv6, with a zone) is
  counted for itself under the limits by the Go server, zone and all.
  The Rust server counted all of them on a link as one. Mended, but for
  one thing: the Go program writes the zone as the link's name, the Rust
  code as its number. Since 5 December 2026 (number 32) the Rust server
  keeps no zone: a link-local address is counted whole and every other IPv6
  address by its first 64 bits.
- **Listening on `::`, on an empty host, or on a name** is the Go
  library's doing in the Go program: `::` takes callers over IPv4 as
  well on every system, an empty host means every address, and a name
  is taken to its IPv4 address first. The Rust library leaves these to
  the system. Not mended, and written down in `PARITY.md`: on Windows a
  Rust node told `--mining-listen ::` takes callers over IPv6 only. A
  caller over IPv4 to a listener that takes both is now named as the Go
  program names it.

It also named what the recorded conversations cannot show: the limits in
a real conversation (every caller there is this machine, which is never
limited), a node that is catching up, work pushed after fifteen seconds,
and a half line when the time runs out. Tests for these were then
written by hand (above).

### Recovery words and the saved key: what was ported

The first part of the wallet, and the one that stands by itself
(`recovery_words.go`): a private key written as 24 words and read back,
what a person may type where a wallet asks for a key (the words, the key
in hex, or the password of a key saved on the computer), and the file a
saved key is kept in. It is `recovery.rs` of `cvn-core`, with the word
list in `recovery_wordlist.rs`, which a script made from the Go file and
which is held to the published list's hash.

Not done:

- **The lock itself** was not done when this was written. It is now:
  see "Built on Nikola's word on 4 December 2026" below.
- **Making a new key**, which needs dice of a kind that is safe for keys.
- **The rest of the wallet** (`wallet.go`): its commands, and talking to
  a node. Done on 5 December 2026: see "The text wallet".

### Recovery words and the saved key: how it was checked

- **About 3,300 answers of the Go program.** A Go tool
  (`node\answer_key_recovery_test.go`, written by a helper to a plan,
  built only when asked for) wrote down what the Go program makes of 92
  keys, 2,362 sets of words (every one of the 2,048 words in the last
  place among them), 51 things a person may type with no key saved, 666
  with one saved, 36 keys saved, 31 files written and 129 files read.
  Eleven tests ask the Rust code the same
  (`crates\cvn-core\tests\recovery.rs`). Texts that are not valid text
  cannot be handed to the Rust functions; 27 such entries are counted and
  passed over. Where the Go answer came from the real lock, the test
  hands the Rust code a stand-in that is no lock, and compares what
  surrounds it.
- **Two differences were found by it, and mended.** A private key at or
  above the order of the curve: Go's library takes it modulo the order
  when it works out the public key, so such a key opens the address of a
  smaller one (the order and one opens the address of the key 1), and
  the Go wallet takes it; the Rust code refused it. It now does as Go
  does (`public_key_as_go`). Such a key cannot sign in either program.
  And a text shown in quotes: Go writes characters that cannot be
  printed as escapes, not only control characters; the Rust code showed
  a zero-width space or a soft hyphen as it was. It now writes spaces
  other than the plain one, characters that only steer the layout, and
  private-use characters as Go does.
- **One difference is left, and written down**: a code that stands for
  no character at all is written as an escape by Go, by its own table of
  the year, and is shown as it is by the Rust code, which has no such
  table. It can only show in the sentence that refuses a word.
- **8 of the Go program's 9 tests of this part, translated**
  (`tests\go_recovery`). The ninth makes a new key. Where a Go test
  locks and opens a key, the translation uses the stand-in, so that an
  edited file not opening is not shown yet: that is the lock's doing.
- **43 faults put in on purpose, one at a time**, in `recovery.rs` and
  in the quoting of a text in `amount.rs`. 40 were caught at the first
  run. One has a test now and is caught: no text at all taken for hex
  (the Go function refuses it in its first line, and nothing that calls
  it ever hands it no text). Two change nothing: the key nought goes on
  to the function that works out a public key, which refuses it just
  the same; and an address has no blank space round it to take off.

### Recovery words and the saved key: read by a reviewer

One reviewer read the Rust code against the Go code and Go's library, and
ran Go and Rust programs of its own with made-up keys: every character
there is through Go's quoting and through the Rust list, every blank
space, every small letter, 35 files of a saved key through Go's reader,
and keys at and above the order of the curve. It found no difference a
person could meet, and said so of each function.

Three things it asked to have written down:

- **A lock that cannot be made at all** gives Go's library's own words in
  the Go program, and "the key could not be locked" or "that is not the
  password" here, since the lock that is handed in answers only yes or
  no. In Go it happens only where the library is set to refuse the lock
  outright.
- **The twenty letters** that Go's table of small letters and Rust's
  differ on (see "What may differ" in `PARITY.md`) show in the refusal
  of a word too: such a letter is shown in its small form by one program
  and as an escape by the other. No key is taken or refused differently.
- **One line that cannot be reached** answers otherwise than Go's would.

Four things no test held, each with a test now, worked out from the Go
code (`tests\recovery.rs`, at the end): that the lock is handed the
file's own salt, nonce, rounds and address, each in its place (the
stand-in locks had looked at none of them); that what a lock opens to is
a key only if it is 32 bytes; that with a saved key that cannot be opened
for any reason, a text long enough is still taken as a key; and both ends
of every run of characters that are written as escapes.

### A block or a transfer from another node: what was ported

What a node does with a block or a transfer once networking has let it
in: `processWireBlockFrom`, `placeWireBlock` and
`ProcessIncomingNetworkBlock` of `blockchain_core.go`, the wait for a
parent in `block_relay.go`, `blockCarriesBadWork` of
`security_harness.go`, and the checker that takes transfers from other
nodes. It is `arrivals.rs` of `cvn-node`. With it the two questions
networking asks of a node about a block (`block_carries_bad_work`,
`block_arrived`) and the one about a transfer (`transfer_arrived`) have
their answers.

Added for it elsewhere:

- `cvn-core`, `chain.rs`: the difficulty asked of a block that stands on
  the newest block or beside it, where it can be said for certain
  (`difficulty_asked_of`), and whether its work is false
  (`work_is_false`). They are the two halves of `blockCarriesBadWork`,
  the first read with the chain held still and the second not.
- `cvn-store`: the same two for a chain file, and `tip_id`, which reads
  the newest block's identifier from the small record of total work as
  the Go program's `latestTipID` does, and from the block only without
  it.
- `cvn-net`, `mesh.rs`: holding a sender to a block and to a transfer
  through the mesh's own table, with what the owner is told kept by the
  mesh.
- `cvn-node`: three sentences (`Said::Race`, `TipSwitch`, `AskedBlock`).

Not done:

- **Starting it.** `Arrivals` is handed its chain, its table of races
  and networking. The piece after this one makes all three and joins
  them (`joined.rs`, below), and there the node's `Others::block_stored`
  calls `Arrivals::block_stored`, so that a rival that wins, a block the
  node's own miner found and a block a miner of another make handed in
  are passed on as the Go store passes them on.

### A block or a transfer from another node: how it was checked

- **1,547 answers of the Go program, none differing.** A Go tool
  (`node\answer_key_arrive_test.go`, written by a helper to a plan,
  built only when asked for) played 36 scripts of 91 steps on small
  chains, two of them on a chain that mines with RandomX, and wrote down
  after every step the newest block, whether the sender is refused or
  has a good record, the races counted, whether a pass was asked for or
  a block noted as missed, what was passed on, what is kept for a
  parent, and what the owner was told; and 57 answers to
  `blockCarriesBadWork`. One test replays them
  (`crates\cvn-node\tests\arrivals.rs`) with the real tables of
  networking behind a stand-in that sends nothing. The file was written
  twice and came out the same. The helper spoilt one answer to see the
  test fail, which it did.
- **Every answer agreed at the first run.** The answers did show one
  thing the plan had wrong: the Go store passes on every block it
  stores, so a rival that takes the newest block's place is passed on.
  `Arrivals::block_stored` was written for that, and the test calls it.
- **How a test finds the chain being changed.** No test can set that by
  hand, as the Go tests do. A pass is started against a stand-in node,
  and what is to be tried is tried from inside that node's answer, or
  with a clock that holds the pass at the moment it has paused the node.
- **15 of the Go program's own tests, translated** (`tests\go_arrivals`),
  by a helper. Eight of them had been translated before with this part
  stood in for or left out, and are in full here. No Go test tries the
  path a transfer takes.
- **23 tests worked out by hand from the Go code**
  (`tests\arrivals_by_hand.rs`): through a real mesh (a sound block, a
  block that breaks a rule, five transfers that are not sound, a block
  that overtook its parent, and a mesh that is gone); a wait for a
  parent that runs out after eight seconds; the second door asked by
  itself; a stored block with and without a transaction; what is done
  while a pass changes the chain; a rival this node cannot check; a
  chain of the first block alone; three edges of the check for bad
  work; the sentences to the letter; and the newest block's identifier
  read from the record of work.
- **68 faults put in on purpose, one at a time**, in `arrivals.rs` and
  in the functions added to `cvn-core` and `cvn-store`. The Go program's
  own tests caught 12 of the first 62; the recorded answers 33 more;
  the tests by hand were then written for the rest. 65 are caught.
  Three cannot be reached from outside: a rival found sound that the
  disk then refuses to store, a pass that begins between the look at the
  newest block and the check with the chain held still, and a file that
  can no longer be read at all when a block's work is judged.

### A block or a transfer from another node: read by a reviewer

One reviewer read the Rust code beside the Go code, both ways, and ran
the tests and a few programs of its own. It found no difference in what
a sound node decides: what is placed, refused, noted as missed, asked
for, held against a sender or passed on. Mended from it:

- **The newest block's identifier was read from the whole block.** The
  Go program reads it from the small record of total work
  (`latestTipID`), because a block kept for its parent asks every 25
  milliseconds, and reading and decoding a full block that often costs
  real time: with 64 blocks kept, about 2,500 whole blocks a second, and
  a stranger can bring that about. The Rust code now reads the record
  (`tip_id`). With it a file whose record names another block is gone by
  as the Go program goes by it.
- **The check of a refused transfer was made with the table of standing
  locked**, so everyone asking about an address waited for a signature
  to be checked. It is now made first, with nothing held, as in the Go
  program.
- **Where the file cannot be read at all**, the Rust code said a block's
  work was false only by its difficulty and identifier. The Go program
  still judges what needs no key block: the fast hash, a nonce out of
  range, a difficulty below the least allowed. So does the Rust code
  now.
- **How long checking and storing took** was read after the block had
  been measured. It is read before, as in the Go program.

Written down and not mended: the Go program takes the chain's lock for
writing in three places where it only reads the newest block, and the
Rust code takes it for reading, which changes no outcome; the four
sentences about a block that was asked for go to the log in the Go
program and the two about a race and a switch to the screen, and `Said`
keeps no mark of which; and what a machine does that will not start one
more thread (see `PARITY.md`).

It named the lines no test held. Three tests were written for them: the
sentences to the letter, the newest block's identifier, and a newest
block or a parent that cannot be read. Left without a test: the second
look at whether the chain is being changed, made with the chain held
still; the three faults named above; and a transfer passed on through a
real mesh.

### The node joined to its networking: what was ported

The Go program keeps everything in tables any part of it can reach. The
Rust code keeps the chain in one crate and networking in another, and
each asks the other through a short list of questions. `joined.rs` of
`cvn-node` answers both lists with one type: what networking asks of the
node (its chain, what to make of a block or a transfer that came, and the
rules of a private node), and what the node asks about the other nodes
(whom a pass may ask, the asking itself over HTTP or down a connection,
who is refused, and passing a stored block or a transfer on). Each answer
is one call to the part that knows, and says which Go function it stands
for.

`join` builds a node's parts from a chain file and what its owner chose
(private or public, serving the network or not, the nodes named with
`--connect`, the list in the settings file) and ties them together: the
keeper of the chain, the mesh, what arrives, the table of races, and
what is known of the nodes around. It sets what `main.go` sets between
"Private or public" and the first question a node asks.

Nothing is started by it: no port is opened, nobody is called, no file
is read and no loop runs. That is the start of a node (below).

### The node joined to its networking: how it was checked

There is nothing here to ask the Go program: it has no such seam. What
each part does was held to the Go program piece by piece. What is held
here is that the parts are joined.

- **15 tests of whole nodes in one program**
  (`crates\cvn-node\tests\joined.rs`). Each node has a chain file, a
  keeper, a mesh, its arrivals and the pages other nodes download from,
  and lives at a loopback address of its own (127.77.x.y) on two ports
  no network uses, as the nodes of the Go program's own tests of several
  nodes do. A block one node stores reaches the other and is placed, in
  both directions; a node that is behind catches up from its seed over
  HTTP; a node catches up down a connection from a node that serves
  no pages; a node on another branch follows the branch with more work
  when a block of it arrives; a transfer handed to one node's pages
  reaches the other; a stranger that sends a block that breaks a rule is
  refused, and a seed that sends the same block is not; and each
  remaining answer is tried by itself (the chain, the rules of a private
  node, a call back, whom a pass is told of, an answer from a seed, a
  node named while the node runs).
- **Every one of these passed the first time the parts were joined**,
  but for two expectations of the tests themselves, about where a call
  is seen to come from and about a node on this machine not being
  remembered.
- **49 faults put in on purpose, one at a time.** All 49 are caught.
  The first run caught 42: six had no test that noticed, and a test was
  written for each; one fault did not build as it was first written.
- **What the tests live with**: they cannot run twice at once on one
  machine, since the addresses and ports are fixed. (When they were
  written a Rust node's calls did not leave from the address it was
  given, so every node was seen at 127.0.0.1. Since 4 December 2026 they
  do, and each node is told apart by its own address.)

### The node joined to its networking: read by a reviewer

One reviewer read every answer beside the Go code that asks the same
thing, and `join` beside `main.go`. It found no answer that differs for
a node as it starts. Mended from it:

- **Which nodes heard from a pass asks.** Only sixteen are asked in a
  pass. The Go program reads its table in an order that changes with
  every reading; the Rust code had them in the order of their addresses,
  so with more than sixteen heard from it would have asked the same
  sixteen every time. The order is now drawn afresh each time.
- **Who is never refused** was settled once, when the node was joined.
  The Go program asks whom the owner named each time, and reads the
  settings file again when it changes. So does the Rust code now, and a
  test holds it.

Written down for the piece that starts a node (follow-up 17): the count
of the seeds' silence, the files of refusals and good records, the
router's outside address, the settings file read again, and the two
clocks.

It named the answers no test held. Tests were written for whom a pass is
told of (the nodes heard from, one that is refused, a private node), an
answer from a seed, and a node asked down its connection that gave no
answer. Left without a test: the second tier of a pass by itself (the
nodes that delivered before and the remembered ones; `Sources::tiers`
has tests of its own), every answer once the mesh is gone, and what
`join` does with `serves`, with the network's further download addresses
and with nodes remembered from earlier runs.

### The start of a node: what was ported

`main.go` reads what the owner chose, refuses what cannot be, starts the
node's parts in an order, and then keeps a window drawn. The Rust code
for it is `start\` in `cvn-node`. A sixth crate, `cvn-miner`, holds the
program itself, `cvn_miner`, which does no more than hand that code the
machine it runs on (the command line, the environment, the folder, the
screen, the clock, the RandomX engine, the internet) and end the program
when a part of it fails. A test hands the same code stand-ins
for all of those, so everything up to the program's last line runs in
tests, and several nodes run in one test at loopback addresses of their
own.

- `go_json.rs` reads the settings file as Go's library reads a text into
  a map, mistake for mistake: the same sentence and the same count of
  bytes read for a file that is not JSON. It follows Go 1.27 step by
  step (number 103 in `PARITY.md`). A file nested as deep as Go allows,
  ten thousand lists inside one another, is read and let go without the
  stack running out.
- `chosen.rs`: the network asked for, the seeds, the mining address and
  where it is saved, which miner, whether to mine, a pool and a pool's
  address, private or public, the backups' figures.
- `places.rs`: a network's ports and file names, and what is shown of a
  network's start.
- `join_check.rs`: the rule for joining a network that is running, and
  the waiting.
- `voice.rs`: where a line goes: the screen, the log with the date
  before it, or the log and the window's list.
- `window.rs`: the miner window: its figures, its averages, its lines.
- `run.rs`: the order of the checks before a node is started (`decide`);
  the start (`start`): the chain file, the files of refusals and of good
  records, the ports, the join check; and what runs while the node
  does: telling the owner what the parts have to tell, saving the known
  nodes, finding nodes, keeping connections, the privacy watch, the lag
  watchdog, the look at whether to mine, the key made ready ahead, the
  ten-minute clean-up, the files of standing, the router, the settings
  file read again, the watch on the first block, mining, and the window.
- `listen.rs` in `cvn-net`: a port opened as Go's library opens one. With
  no address named, which is so on every published network, that is
  every address of the machine, IPv4 and IPv6 with one socket.
- `machine.rs` in `cvn-miner`: whether somebody is watching, and how many
  processors there are, asked as Go's library asks until 5 December 2026
  (numbers 106 and 108 in `PARITY.md`, mended in the Rust program since).
  These are the only lines outside tests that call the
  system directly, in three small `unsafe` blocks: the two crates they
  come from, `windows-sys` and `libc`, were already among those the
  port builds with.

What follow-up 17 asked of this piece is done: the count of how long the
seeds have been quiet begins again just before the first question goes
out; the files of refusals and of good records are read; the router's
outside address is noted as the node's own; the settings file is looked
at once a second and a changed list handed over, each entry trimmed; and
the keeper is given the machine's own clock.

### What networking was owed (follow-up 11)

Done with the start, because the start is what uses them:

- **What a connection held is given back if the thread that serves it
  ends by a fault**: its room for large messages, its place, its count
  against the address, its entries in the tables of who asked what. A
  connection the node opened is noted as ended in the same case, with
  what it had learned by then: a far end that had shown itself a node is
  treated as one, and a feed that was live is said to have closed. (In
  the program itself a fault ends the program, as in Go. This is for
  whoever uses the crate without that.)
- **The list of what the owner is to be told** is kept to a thousand
  things, the newest.
- **The three sentences** are said: "Block #N was announced by X; asking
  for it." each time a block is asked for; a large message that found no
  room, counted every time and told once a minute; and "Nothing heard
  from X for 90 seconds; ...". The answer tool for connections a node
  opens had left the first of them out of `uplink.json` while the Rust
  program did not say it; it keeps it now (two lines more in the file).
- **The ten-minute clean-up** (`pruneNetworkTables`): allowances not
  used for half an hour, refusals that ran out, nodes set aside whose
  time ended, and the pages' own allowances of coin lists.
- **The RandomX key made ready ahead** (`warmNextVerifyKey`), with no
  more than two keys' memory held at any moment, counting the one being
  made.

### The start of a node: how it was checked

- **The Go program's answers.** `answer_key_start_test.go` asks the Go
  program and writes `vectors\start.json`: 97 settings files with what
  is read from each and what is said of each; 60 command lines with what
  each of ten questions makes of them; 77 texts given as a pool's
  address; 17 choices of network; 48 runs of the program itself that end
  before a node is started, with the screen, the log and the answer of
  each; the rule for joining and nine runs of it; the window's figures
  and 17 drawings of it. It was written twice and came out the same,
  byte for byte. `tests\start.rs` holds the Rust code to all of it, in
  ten tests.
- **By hand**, where the Go program cannot be asked without a node being
  started: `tests\start_by_hand.rs`, 29 tests. Among them: a seed opens
  its ports and says what the Go program says; a miner alone mines and
  its window shows it; a miner catches up from its seed and its blocks
  reach the seed; a node on a network that names no address listens on
  every address of the machine; a port that is taken; a chain file of
  another network, one that is no chain file, and one another program
  holds; the files an earlier run left; the settings file read again;
  the key made ready ahead. `tests\window_beat.rs` (4 tests) holds the
  beat of the window, and `tests\every_address.rs` (2) the pages on a
  port of every address.
- **In networking**: `tests\told_and_ended.rs` of `cvn-net` (10 tests)
  for the three sentences, the limit on the list and what is given back
  after a fault; `tests\janitor.rs` for the clean-up; four tests in
  `listen.rs` and two in `verifier.rs` beside the code; three in
  `cvn-miner`.
- **The program itself.** `cvn_miner --network devnet --show-genesis`
  prints what the Go program prints, byte for byte.
- **Broken on purpose.** Small faults were put into the code one at a time on a
  spare copy of the tree, 251 in all: 193 in the start itself and in
  what networking was owed, and 58 more after the review, in what was
  mended. The tests caught 249. Of the two they did not, one changes
  nothing that can be seen: the first block's pay written as a count of
  units, where the first block pays nought on every network and nought
  is written the same either way. The other takes the pages' allowances
  out of the ten-minute clean-up, a loop no test watches (see "What the
  checks do not show"). The first run of the first list had found two
  faults no test caught, five under which a test waited for ever, and
  three that did not build. A test was written for the one of the two
  that can be seen; every test that starts a node or waits to join now
  gives up after a limit and fails; and the three were written again.
  The second list found two more that no test caught (what the window
  shows after a look at whether to mine, and an IPv4 caller's address
  as the owner is told it), and each has its test now.

### The start of a node: read by a reviewer

One reviewer read the start beside `main.go`, `join_check.go`,
`dashboard.go` and what they call, and the networking that was changed
with it. It found the order of the checks, every answer and every
sentence the same, the settings reader the same as Go 1.27's, and no
place where two threads wait for each other. It found thirteen things.
All but the last part of the thirteenth are mended:

1. **A node of a published network did not listen on every address.**
   With no address named, Rust's library looked the empty name up: on
   Linux nothing was opened and the node ended, on Windows one address
   of the machine was opened and not the machine's own. This was the
   serious one, and no test saw it, because every test names an address.
   Mended in `listen.rs`, for the node's port, the pages and the work
   server, with tests. Two things that follow from one socket for both
   kinds were then looked for and closed: a caller over IPv4 arrives
   written inside an IPv6 address and is taken for the IPv4 address it
   is (the mesh did so already; the pages now do), and pages on every
   address stop when told.
2. **A fault in one thread left the node half running.** Mended: the
   program ends with 2, as the Go program does.
3. **Three RandomX keys' memory could be held for a moment**, 768 MiB
   where the seeds are allowed 800 for everything. Mended: the one being
   made ahead is counted, as in the Go program.
4. **A settings file nested very deep** was read, and then the stack ran
   out as the value was let go. Mended, and tried at the depth Go
   allows.
5. **The window kept a slower beat** (four seconds and the time a
   drawing takes) and could wait while the seeds were asked. Mended: it
   is drawn by the clock, and reads what the last look saw.
6. **The first clearing of the screen** cleared the lines of the start
   four seconds early. The Go program's clears nothing (number 105 in
   `PARITY.md`); nor does the Rust program's now.
7. **Whether somebody is watching** was asked the way Rust asks. Mended
   (number 106); on 5 December 2026 that was mended again, on purpose
   (see "The odd things mended on 5 December 2026").
8. **Two tables stayed locked while their files were written.** Mended:
   the text is taken with the table held and written with it let go.
9. **What a connection this node opened had learned was lost at a
   fault.** Mended (above).
10. **The pages' allowances of coin lists** were not gone through every
    ten minutes. Mended.
11. **Two sentences**: a pool's address that is none got the Rust
    program's sentence where the Go program has its own, and a port that
    was taken was told in Rust's words. Mended; the first needed the Go
    program's reading of a pool's address, which is ported with its
    answers.
12. **The count of processors** was Rust's. Mended (number 108); on 5
    December 2026 that was mended again, on purpose (see "The odd things
    mended on 5 December 2026").
13. **Weak tests.** One accepted either of two answers; one could not
    fail; one asserted nothing on a machine started a minute ago; none
    held the room given back after a fault, the sentence about the work
    server, or the key made ready ahead. All are mended or written. What
    is still in no test is under "What the checks do not show".

### The odd things mended: how it was checked

- **How the work was done.** Each mend was made by a helper working from a
  written brief, in batches: the rules behind a height (by the lead, in a
  copy of the tree that was then merged); the chain and the store;
  addresses and tables; how blocks travel; the router and Bitcoin; what
  arrives and what waits; the pages and the work server; the start of a
  node. One helper worked in the tree at a time. None touched the Go
  program or the answer files.
- **The replays of the Go program's answers changed only at the cases that
  now differ.** Each such case asserts the new answer, names the number, and
  keeps the Go answer beside it; every other answer is still compared. The
  main replays that differ: `amounts.json` (`.`, number 9); `signatures.json`
  and `edges.json` (the odd forms, number 11); `replaced_chain.json`
  (events 54 and 80, numbers 24 and 20, and the last two events are played
  again, see below); `wire.json` and `standing.json` (numbers 32 to 36, 41,
  94); `relay.json` (48, 49); `uplink.json` (55, 57); `pass.json` (63, 64); `waiting.json` (69: 46 of the 100 fills);
  `arrivals.json` (90, 94); `pages.json` (70, 71, 73, 74, 75); `work.json`
  (82, 83, 84); `fetching.json` (80, 81); `start.json` (97, 98, 99, 107).
- **A test worked out by hand for each mend**, and most of them were seen to
  fail with the mend undone. The undoing was done by editing, then the mend
  was put back and everything run again. In the addresses batch every
  by-hand test and every mended replay failed; in the chain and store batch
  all eight by-hand tests and three replays failed; in the router and
  Bitcoin batch all fifteen by-hand tests and three replays failed. In the
  batch of how blocks travel, the tests for 60, 62, 64 and 65 were seen to
  fail; 48 and 66 were not undone then, and both were seen to fail when the
  faults were put in (below). In the batch of what arrives and what
  waits every mend but 68, 93 and the second half of 92 had a test that
  failed without it. In the pages batch the tests and the pages replay
  failed with all the mends undone together, not one at a time. In the start
  batch the tests for 99, 107, the miner mining the published way from the
  height its network names, and the names looked up the way the program was
  handed were seen to fail; the rest assert sentences or functions that do
  not exist without the mend, and were not broken one by one.
- **The published RandomX hashes.** The test for the published way holds the
  official value and, for the key number 25 names, the hashes from the
  second outside review's run of published RandomX (`83cf7e10...` for the
  input `abc` and `84c67c7f...` for the empty input, with the published
  settings). Numbers 26, 44 and 45 have no such test.
- **The full run.** The first full run after the mends, before the seven
  corrections below, passed 1,154 tests, with `cargo clippy` and
  `cargo fmt --check` clean. After the corrections: After the corrections, and with the five tests the faults below
  asked for, the whole of it passed 1,167 tests, none failed and 4 are
  marked not to run unless asked for, with `cargo clippy` and
  `cargo fmt --check` clean; and `cvn_miner --network devnet
  --show-genesis` gave the Go program's answer, 957 bytes, to the byte.
- **Faults put in on purpose.** 167 faults were put into the mended lines
  of a spare copy of the tree, one at a time, and the tests of that piece
  run each time (`break_mends2.py`, which is not in the tree). 150 were
  caught at once. Two had been aimed at the wrong tests, and were caught
  when aimed right: one of number 24, run against the store's tests where
  the test is in `cvn-core`, and one of number 90 that named the wrong
  crate. Five showed that a test was missing. Each was written and seen to
  fail with its fault: a verifier whose first question is asked the
  published way (number 25, `published_maker.rs`); `Proofs::wanted`
  marking a block's proof published from the height its network names,
  and the engine asked that way (`rule_heights.rs` of `cvn-node`); the
  lookup of a name itself, asked for `localhost` (number 37); a far end's
  list with loopback entries, read on a connection the node opened
  (number 40); and a full table that asks afresh about a waiting transfer
  once for a height (number 67). Ten are caught by no test and are left.
  Eight are in the published maker at the places of numbers 26, 44 and
  45, which no known key reaches. One is a key remade for the other maker
  not being kept in place of the old one, which changes how often a key
  is made and no hash. One is the second half of number 92, which ends
  the same either way. Three numbers were left out of the list: 68 and
  93, which cannot be seen from outside, and 102, which needs a real
  console. Every fault of the rule for sizes (numbers 6, 46 and 47) was
  caught.

### The odd things mended: read by two reviewers

Two reviewers read everything that was changed, one the rules and the chain
and the other the networking and the node. Neither found a mend that
breaks a promise. The reviewer of the networking and the node ran nothing
and worked from the changes and the Go callers. What they found, most
serious first, and what was done:

1. **Number 90 unmarked a block the pass would fetch anyway.** While a pass
   runs, or the node is behind, an announced block was dropped and
   unmarked, so each address that announced it later was asked for a whole
   copy. Mended: the block stays marked wherever it is left to a pass. That
   is while a pass changes the chain, and when a pass was asked for because
   the block does not stand on the newest block (above the next height, at
   the next height on another parent, or at the same height on another
   branch). It is still unmarked when it is not sound, is dated ahead, is
   below the newest block, or the newest block changed meanwhile. A pass
   that begins and ends between the look and the check is argued in a
   comment and has no test.
2. **Number 37 looked names up only at the start and when the settings file
   changed.** A lookup that failed at boot was never tried again. Mended:
   the names are looked up again every ten minutes.
3. **Number 42 still followed redirects.** A forged answer could point at
   any path on the router, and a redirect from there could leave it. Mended: the fetches
   follow no redirect. The other half is left (below).
4. **Number 32 put all link-local IPv6 miners under one name.** Mended: a
   link-local address is counted whole and every other IPv6 address by its
   first 64 bits. The work server names a caller from a number that carries
   no zone, so the rule covers a link-local address without a zone too:
   `fe80::1` is counted as `fe80::1`, where the Go program counts it under
   `fe80::/64`. `looks_like_limit_key` in `hosts.rs` takes such a name, or a
   refusal of a link-local address would not be read back from its file.
   One machine of a local network can take many link-local addresses and so
   many places; in the Go program it can too, where they come with a zone.
5. **Number 64 could set aside an honest source.** If a source replaced
   two or more of its newest blocks between two fetches, the first block of
   the next fetch did not attach and the source was set aside. Mended: a
   source is set aside only for a block that breaks a rule while standing on
   the block held below it.
6. **The size note did not survive a node's own writing evenly.** A size
   written `0.0`, `1e-400` or `null` is written back as `0`, so a node that
   took such a transfer held it flagged and its peers held it plain, and a
   comment said a node writes `0` for every such size. Mended: the note is
   cleared when a transfer is let in to wait and would be written back as
   `0`, the comment is corrected, and a test judges a block read from bytes.
7. **`chains.rs` skipped the last two events of the replaced chain.** The
   replay stopped after event 80 (number 20), and event 82, the only block
   not held that is offered below the newest, lost its check. Mended: the
   replay plays events 81 and 82 again. Event 81 is held to the Rust
   program's answer (not judged, and the store says it does not attach),
   where the Go program judged it sound and stored it: that follows from
   number 20, since the block of event 80 is no longer stored. Event 82 is
   compared with the Go program's answer in full. After each the chain is
   checked unchanged, in place of the Go program's totals.

Found right, by reading: with no height named, the size reader parses as
before and `Maker::AsGo` is unchanged in all four places; the divisor redraw,
the limit of 512 and the commit failure of `Maker::Published` match the
reference, and the choice of maker goes by the block's height in every
caller; the store's two new checks repeat the verdict's on the same records,
and every store in the node follows a sound verdict; 24, 27, 28, 63, 65 and
66 set no honest source aside; 41 and 94 only make the node more lenient;
54, 55, 57, 62, 80, 81, 74, 87, 88, 89, 67, 97, 98 and 101 hold, and for 74
every caller found uses `GET`; and the reasoning for leaving number 72 holds
(a page in the owner's browser could read `miner_address` if `*` were sent).

Left as they are, and why:

- **Number 40 on a mixed one-machine network.** A Rust node not given a
  loopback address to live at passes over `127.0.0.x` entries that a Go
  node would greet. Nobody is penalised; only a mixed local test network
  sees it.
- **Number 42 with a VPN as the default route.** The router's answer comes
  from an address other than the system's gateway, so it is not believed
  and nothing is mapped by UPnP, where the Go program believed it. Not
  tried on a real router.
- **Test engines that wrap a real `Verifier` do not hand on
  `hash_published`** (`Recording`, `Shared`, `SomeProofsChecked`,
  `SplitEngine` and the `Engine`s in `arrivals.rs`, `work_server.rs` and
  `proof_ahead.rs`). Harmless today; a later test that names a height
  through one would test the Go way.
- **`Proofs::wanted` choosing the published way by height had no test.**
  It has one since the faults were put in (see "how it was checked"
  above).
- **Whether the `cvn-node` and `cvn-net` tests still held with numbers 20,
  24, 27 and 28 mended**, since the batch that mended them did not run
  them, was an open question of the reviewer of the rules. The full run
  answers it.

### A real run on the development network, 5 December 2026

On Nikola's word ("go ahead with this even running cvn_miner on devnet as
no miner is running right now") `cvn_miner` was run as a node on devnet for
the first time, in a folder of its own, with `--no-mining` and with
`CVN_DISABLE_UPNP` set so that no router was asked. The Go program at commit
`9d14634` was then run the same way in another folder, one after the other,
since both use the network's ports. Devnet stood still at block 10,590 the
whole time: its newest block was from 3 December and nobody was mining.

What the Rust node did:

- It followed Bitcoin's headers from block 975744 to block 977797 by
  itself, in about eight seconds, and came to the network's first block.
- It opened a connection to each of the six seeds and to the pool's server,
  and downloaded the chain from a seed, checking every block and every proof
  of work: 512 blocks in about nine and a half seconds.
- It was ended without warning after three minutes, at block 8,705 or a
  little above. Started again on the file that left, it went on from block
  9,089 and was level with the network in 29 seconds.
- Level with the network, 42 of the 43 pages asked of it and of a seed were
  the same to the byte, headers and all: the newest block in short, the
  blocks from fourteen heights, the identifier at fourteen heights, what is
  answered for heights that are not there, and the coins and the balance of
  two addresses. The one that differs, `/block`, holds a count of rival
  blocks each node keeps for itself since it started.
- Asked `POST /tip`, it answered 405 where the seed answers 200: number 74.
- It held about 550 MB, two keys' memory and the chain.
- Started a third time with nothing to download, it said so, and thirty
  seconds later that the checking engine for the next daily key was ready,
  as the Go node did.

Set beside the Go node's two runs, line for line with the times and the
addresses taken out, the two programs said the same things in the same
words. Lines that several threads say at once came in another order, as they
do from one run of the Go program to the next. Both wrote the same file of
nodes remembered. What differed:

- **Two lines of a first start are not said.** On a new chain file the Go
  node says "[UTXO REINDEX] Rebuilt unspent output set from 1 canonical
  blocks." and "[CHAIN WORK] Total-work records rebuilt through block #0."
  (each after a small picture): two repairs it makes once to a file that
  lacks their note. The Rust
  chain file is made whole and has no such repairs, so the Rust node says
  neither. Left as it is: saying them would be untrue.
- **The time of day** is UTC in the Rust node's lines and the machine's own
  in the Go node's (follow-up 18).
- **The Go node is about three times as fast at checking the chain**: all
  10,590 blocks in 73 seconds, against three and a half minutes. The fast
  form of RandomX is not ported.
- **The Go node made a backup** two minutes after it started. The Rust
  node said it makes none (ported since: see the backups).

What this run did not show, because nobody was mining and nothing was sent:
a block arriving live and being passed on, a rival block, a pass that
replaces blocks, a transfer handed in, another node calling this one, a
miner at the work server, and mining itself. No block made by the Rust
program has been offered to a Go node.

### Backups of the chain: what was ported

All of `backup.go` and `backup_replay.go`, on 5 December 2026, on Nikola's
word ("What I would do next: backups ... go ahead with this"). The quick
check of a file (`check.rs`) was there already.

- **A backup made while the node runs** (`write_backup` in `backup.rs` of
  `cvn-store`; Go: `writeBackup`). The chain is copied as it stands at one
  moment into `backups\<chain file's name>_block.writing`, the copy is given
  the quick check, and only then is it given a backup's name:
  `cvn_devnet_block00010590_20261205-074217.db`, the height in eight digits
  and the time in UTC. The newest seven are kept, or as many as
  `--backup-keep` says.
- **The copy itself** (`StoredChain::snapshot_to`). One reading of the
  database, which sees the chain at one moment whatever is being written,
  copies every record of the seven tables into a new file.
- **When one is due** (`backup_is_due`, `list_backups`): when the newest
  backup in the folder is older than the interval, going by the files and
  not by a timer, so a node restarted often still makes one a day.
- **The schedule** (`BackupSchedule` in `start\backups.rs` of `cvn-node`;
  Go: `runBackupSchedule`): a look two minutes after the node starts and
  every ten minutes after, and no backup while a pass is changing the
  chain. The owner is told of each one made, and of each that failed and
  why.
- **The full check** (`replay.rs` of `cvn-store`; Go: `replayChainFile`):
  an empty chain is started beside the node's own, the file's blocks are
  judged and stored on it one by one with every rule and every proof of
  work, and what they make is held against what the file records: every
  coin, the vault after every block, the total work through every block,
  the coins each block spent and the coins each sweep touched, and no
  record that belongs to no block.
- **Putting a backup back** (`restore_backup`; Go: `restoreBackup`): refused
  while a node holds the chain file, asked before the full check and again
  after it; the backup's fingerprint is taken before the check and the copy
  is held to it; the file it replaces is kept as
  `<chain file>.replaced-<time>`, and is put back under its own name if the
  copy fails.
- **The three commands** (`run_backup_command`): `--check-backup FILE`,
  `--check-backup-fully FILE` and `--restore-backup FILE`, at the place in
  the start where the Go program takes them, with its sentences and its
  ends (0, or 1 when the file is not usable).

Where it differs from the Go program, each forced by the kind of file or
by Rust itself:

- **A backup made by one program cannot be read by the other.** The Go
  program's chain file is a bbolt file and the Rust program's is a redb
  file. An owner who changes programs downloads the chain again, or keeps
  the old program to read the old backups.
- **The copy is written record by record.** Go writes the database's own
  pages (`tx.WriteTo`). Either way the copy is the chain at one moment. The
  copy is not the same size as the chain file it was taken from.
- **Nothing refuses the full check "while a chain is open in this
  program".** Go's chain is one set of global settings, which the check
  borrows; here the scratch chain is a value of its own. For the same
  reason nothing is set to "catching up" while it runs.
- **A fault inside the full check** is reported as "the full check could not
  be run", as in Go, without the stack Go prints. The commands do their
  checking on a thread named "backup check", which is one of the few the
  program does not end on a fault in.
- **Whether the file to be checked is one of the check's own scratch
  files** is asked of the file system, as Go asks it (`os.SameFile`), since
  the second outside review (part 3, F-04). Before, both names were made
  whole and compared, and a second hard link to the same file was not told
  apart.
- **Whether a node holds the chain file** is asked by opening it for
  reading, and the answer comes at once; Go opens it for writing and waits
  two seconds.
- **The time in a backup's name** is read before the copy is taken. Go
  reads its clock after the copy has passed its check, some seconds later
  on a long chain.
- **The newest block's time in the sentence of a report** is UTC
  (follow-up 18).
- **Two backups last changed at the same moment** are listed in the order
  of their names. Go's sort leaves their order open.
- **A name that is no text, in the sentence about a record no block
  makes**, is written as Go's `%q` writes it for control characters and
  bytes that are no UTF-8; a character that is neither, and that Go does
  not count as printable, is written as it is.
- **The files are not made private to their owner.** Go makes the folder
  with 0700 and the files with 0600 where the system has such rights. A
  backup is a copy of public data.
- **A chain file its node never closed is checked from a mended copy.** No
  node is ever stopped, in either program: it is ended (Ctrl+C, its window
  closed, the power). The Go program's kind of file does not mind. A redb
  file that was not closed cannot be read until it has been walked from end
  to end and mended, which changes it; a node does that when it starts. So
  the chain file of every node that has run is in that state, and a check,
  which must change nothing, could not read it. The quick check, the full
  check and a restore now copy such a file beside it
  (`FILE.checking-NUMBER`), mend the copy as a node would, read the copy and
  remove it (`open_chain_file` in `check.rs`). The file itself is not
  changed, and what is said is what the Go program says. It costs room for
  a second copy of the file while the check runs; when the copy cannot be
  made the file is said to be one that "was not closed by the node that
  wrote it, so it is read from a copy, and the copy could not be made". A
  copy left by a check that was cut off is cleared away by the next check
  of the same file, whether a node has closed the file since or not (part
  3, F-03 of the second outside review); so two programs that check one
  such file at the same moment can take each other's copy away, and one of
  them then calls the file damaged when it is not. Within one program each
  reading has a copy of its own (`-2`, `-3` and so on after the name), and
  none takes another's. A
  backup is never in that state: it is closed before it is given a backup's
  name. The real run found this, in two steps: the first wording called
  such a file "not a chain file, or damaged"; the second said it was not
  closed and told the owner to start the node on it once and stop it,
  which cannot be done, since stopping a node is ending it. See follow-up
  26.
- **All seven tables must be in the file.** The Go program asks for three
  (blocks, the node's notes, coins) and reads a missing one of the others
  as empty, because its chain files from before a table was added must
  still pass. No such redb files exist: a node makes all seven when it
  opens a file and a backup holds all seven. A file that lacks one was
  altered by hand, and is refused where the Go program would go on.
- **Two lines the Go program prints in every full check are not said.**
  Its scratch chain is a new chain file, so it says "[UTXO REINDEX] Rebuilt
  unspent output set from 1 canonical blocks." and "[CHAIN WORK]
  Total-work records rebuilt through block #0." after "Working the chain
  out again...". They are the two lines of a first start (see the real run
  above), left unsaid for the same reason.
- **A command that falls over outside the full check ends with 2**, as a Go
  program that panics does. The fault is said as Rust says it. No file is
  known that makes one fall over.
- **More hours between backups than the Go program can count** are still
  that many hours (number 109 in `PARITY.md`).
- **The full check works its proofs of work out on every core.** The Go
  program's full check repeats every block's proof on one core, which its
  RandomX makes quick enough. The Rust engine is right and slow (follow-up
  2): on one core the full check of the development network's 10,590
  blocks took 1 hour 34 minutes 31 seconds, against the Go program's
  4 minutes 17 seconds, and a restore as long, since it makes the same
  check first. On Nikola's word of 5 December 2026 ("I recommend letting
  the full check work the proofs on every core - please do") the full
  check, and the check a restore makes, now hand the next blocks of the
  file to the keeper of proofs (`Proofs` in `proofs.rs` of `cvn-node`)
  before those blocks are judged, as a node catching up does: four blocks
  for every core mining may use (all of them, or as many as `--threads`
  says), their proofs worked out together and kept. Nothing about what is
  checked changes. Every block is still judged one after another, by
  every rule. What is kept is a hash, filed under its key and its blob,
  and never a verdict; a proof that was not ready is worked out as
  before. `cvn-store` knows only a trait for it (`ProofsAhead` in
  `replay.rs`), and a check handed nothing runs on one core. The threads
  that work proofs out bear the check's name ("backup check"), so a fault
  in one is the check's answer and does not end the program. On this
  machine's 32 cores the same full check took 3 minutes 3 seconds and a
  restore 3 minutes 2 seconds. The time falls with the number of cores: a
  machine with four would take about eight times as long, and one with a
  single core gains nothing. By the same reckoning a year of blocks, one
  every 45 seconds, would take about three and a half hours on this
  machine where it would have taken more than four days. A faster RandomX
  engine (follow-up 2) is still what mends it at its root.

### Backups of the chain: how it was checked

- **The Go program's own tests, translated.** All of `backup_test.go` and
  `backup_replay_test.go` (`backups.rs`, `full_check.rs` and
  `file_check.rs` in `go_storage\` of `cvn-store`), the backup tests of
  `damaged_file_test.go`, and the eight tests of `held_fifth_test.go`,
  `small_coin_sweep_test.go`, `small_coin_outside_review_test.go`,
  `small_coin_review_test.go` and `reward_outputs_test.go` that make a
  backup of a chain with sweeps and small coins in it
  (`sweeps_in_a_backup.rs`). The eight tests of storage that had left the
  backup or the full check out were given those parts back, and so was the
  one test of the node that ended with a backup (in `go_pages` and in
  `go_waiting`). Left out on purpose: the part that a chain open in the
  same program refuses the full check, and the checks that the Go
  program's global settings are put back afterwards. There are no such
  settings here. No translated test found a difference between the two
  programs.
- **Answers from the Go program** (`vectors\backups.json`, made by the
  answer tool `answer_key_backup_test.go`, which is not part of the Go
  program): the sentence of a report for twelve files, what a backup is
  called for a height and a moment, and which files of a folder are a
  network's backups, in what order, and when another is due
  (`backups_answers.rs`).
- **Tests by hand of the commands and the schedule** (`start_by_hand.rs`
  of `cvn-node`): what each of the three commands prints and ends with,
  for a good file, a file that is no chain, an empty file, a file that is
  not there, another network's file, a first block not known on this
  machine, and a network whose start is refused; a command that falls
  over ending with 2 (the screen is made to fall over, since no file is
  known that does it); the schedule making a
  backup when one is due, to the fraction of a second, keeping the newest,
  saying why when it cannot, and making none while a pass is changing the
  chain.
- **Tests by hand of the proofs worked out ahead**, four of them. In
  `full_check.rs` of `go_storage`: the full check hands the next few
  blocks over before it judges them, as many as it is told, each block
  once and in order, and none when it is told fewer than two at a time.
  In `proofs_by_hand.rs` of `cvn-node`: a full check with the keeper of
  proofs asks the engine for every proof once, where a check without it
  asks twice, on threads that bear the name given; with one core nothing
  is worked out ahead; and a fault in a thread that
  works proofs out is the check's answer, "the full check could not be
  run". In `start_by_hand.rs`: the command hands the check as many cores
  as mining may use, and prints what it printed before.
- **Faults put in on purpose.** 71 faults, one at a time, in the three
  files of `cvn-store`, in `backups.rs` and `run.rs` of `cvn-node`, and in
  `cvn_miner`'s `main.rs`; the tests were then run. The first run of 67
  caught 44. The 23 that got through were lines no test held, most of them
  unheld by the Go program's tests as well: tests were written for them
  (in `backups.rs` and `full_check.rs` of `go_storage`, and in
  `start_by_hand.rs`), and each was seen to fail with its fault. Twelve
  more were put into the lines that work proofs out on every core
  (`replay.rs`, `proofs.rs` and `backups.rs`), and all twelve were caught
  at the first run. On the finished tree 81 of the 83 are caught. The two
  that are not are in the
  full check: a vault figure that is wrong, and one that is missing, are
  let through there. No test can see either, in either program, because
  the quick check is made first and refuses both.
- **The gate**, on the finished tree, 5 December 2026: `cargo fmt` clean,
  `cargo clippy` on everything with no warning, 1,233 tests passed, none
  failed, 4 left out as before, and `cvn_miner --network devnet
  --show-genesis` byte for byte what the Go program prints (957 bytes).
  The gate was run three times that evening. The second run had one test
  fail that the other two passed, in a part this work does not touch
  (follow-up 27). It was run once more with the proofs worked out on
  every core: `cargo fmt` clean, 1,237 tests passed, none failed, 4 left
  out, and the same 957 bytes. `cargo clippy` gave one warning in that
  run, of a long type in a new test; it was mended, and clippy and that
  test program were run again, clean.
- **A real backup on the development network**, in the folder of the real
  run above, on 5 December 2026:
  - The chain file left by the node that had been ended was refused by the
    quick check as "not a chain file, or damaged". That was wrong, and is
    mended (see above). With the mend the same file, as the ended node
    left it, passes the quick check in a third of a second with the
    figures below, and is byte for byte what it was before the check.
  - Started again, the node made a backup two minutes and seven seconds
    later and said so in the Go node's words:
    `backups\cvn_devnet_block00010590_20261205-081016.db`. The backup is
    17.8 MB; the chain file it was taken from is 35.7 MB, and the Go
    node's backup of the same chain is 32.4 MB.
  - While the node ran, the quick check of its chain file said the file
    "is in use by a running node", and `--restore-backup` said "a node is
    running on cvn_devnet.db. Stop it first; nothing was changed".
  - The quick check of the backup said: "block #10590 (3 December 2026
    18:03), 529500 CVN held by addresses, 0 CVN in the vault". The Go
    program said the same of its own backup of the same chain, figure for
    figure, with the time in the machine's own (4 December 2026 05:03).
  - The Go program's full check of its backup took 4 minutes 17 seconds.
    The Rust program's full check of the backup its node made took 1 hour
    34 minutes 31 seconds on one core, passed, said the same figures, and
    left no scratch file.
  - With its proofs worked out on every core (32 on this machine), the
    full check of the same backup took 3 minutes 3 seconds with nothing
    else running, and 3 minutes 28 seconds while a fault run kept the
    machine busy. It passed, said the same figures, said how far it had
    got every thirty seconds as before, and left no scratch file. A
    restore into a folder with no chain file in it took 3 minutes 2
    seconds, and the file it put in place is byte for byte the backup.
  - `--restore-backup` on one core, in a folder of its own with a copy of
    the chain file and of the backup, took 1 hour 33 minutes. It said the three
    lines the Go program says, kept the file it replaced as
    `cvn_devnet.db.replaced-20261205-100032`, byte for byte what it was,
    and put in place a file that is byte for byte the backup. That file
    passed the quick check, and a node started on it at block #10590,
    joined the six seeds and found nothing to download.
  - A second restore, in the node's own folder, was ended by hand part
    way through its check. The chain file was byte for byte what it had
    been, and one scratch file (`cvn_devnet.db.fullcheck-NUMBER`) was
    left, of the kind the next full check clears away.
  - Not tried on the development network: the full check of a file its
    node never closed (the tests hold it, on a short chain), a restore
    over a chain file with later blocks than the backup, and a backup
    made while blocks were arriving, since none arrived.

### Backups of the chain: read by a reviewer

One reviewer read the finished code against `backup.go` and
`backup_replay.go`, sentence by sentence and step by step. It found no file
that the Rust program takes and the Go program refuses, no fault in the
copy, and no file left behind or held open on any path. What it found, and
what was done:

- **Acted on: four sentences of the quick check had a colon the Go
  program's have not** ("FILE: is empty" for "FILE is empty", and the same
  for a file that cannot be read, is in use, or is no chain file). The
  quick check was ported earlier and nothing printed its sentences until
  now. Found by the lead's reading at the same time.
- **Acted on: whether a backup is due was judged by whole seconds.** The
  Go program holds its clock, to the nanosecond, against the newest
  backup's time. A look comes a day after the last backup to within a
  second, so by whole seconds it was often found a fraction too young and
  put off ten minutes. It is judged to the nanosecond now.
- **Acted on: a command that fell over ended with 1.** A Go program that
  panics ends with 2. So does this now.
- **Written down: more hours than 2,562,047 between backups.** The Go
  program's count comes round (number 109 in `PARITY.md`); the Rust
  program's does not.
- **Written down: a file missing one of the seven tables** is refused,
  where the Go program reads a missing table as empty (above).
- **Written down: the two lines the Go program prints in every full
  check** (above).
- **Left: the year of a block dated before the year 1** would be written
  with one nought fewer than Go writes it, in the sentence of a report. No
  block is dated so.
- **Left: a drive on which a file's whole name cannot be had** though the
  file can be read (some network drives): the full check says the file
  cannot be read. It was not tried.

The reading of a file its node never closed from a mended copy
(`open_chain_file`) was written after the reviewer's reading, when the real
run showed the need. No reviewer has read it. It is held by one test, by
four faults put in on purpose, all caught, and by the real file of the node
that was ended on the development network.

The working out of proofs on every core was written after that too. One
reviewer read it on 5 December 2026, by reading alone, against its claim:
that nothing has changed about which files the full check takes and which
it refuses, or about what it says. It found no file that is taken now and
was refused before, or the other way round; no way for a made-up file to
stop or hang the check through the new lines; no thread that can fall over
during a check without bearing the check's name, and no other user of the
keeper of proofs whose threads bear it; and no new test that would still
pass without the lines it holds. It read the Go program as well: its full
check works no proof out ahead (`prepareProofs` is called from
`sync_pass.go` alone). Written down from that reading:

- **A fault of the engine on a thread that works proofs out** is said as
  "the full check could not be run: a scoped thread panicked", and not in
  the engine's own words. No file is known that makes an engine fall over.
- **Each block of the file is read and taken apart twice**, once to be
  handed over and once to be judged. It costs little beside a proof.
- **Four blocks for every core are held in memory together.** A block in a
  file is held to no size until it is judged, so a made-up file of very
  large blocks takes more memory in the check than it did, though never
  more than a few times the size of the file itself. The check is of a
  file its owner chose.

### The text wallet: what was ported

The whole of the text wallet (`--wallet`), on Nikola's word of 5 December
2026: "Port the text wallet first. That is where coin choosing, sending,
combining, renewing and giving are written, once." It is `wallet.go`,
`giving.go`, `combine.go`, `renew.go`, `renew_record.go`, the two
`secret_input` files, and what the wallet uses of `tx_rules.go` and
`app.go`.

Where it went:

- **What needs no file and no connection is in `cvn-core`**: what may be
  typed as a gift and what it comes to (`giving.rs`), which coins are
  combined and which renewed (`choosing.rs`), what is made of the notes of
  renewals (`renewals.rs`), and a date told to a person (`calendar.rs`).
  A window wallet will use the same, so it is written once.
- **The wallet itself is the crate `cvn-wallet`**: what it asks of nodes
  (`nodes.rs`), what it does with a key (`actions.rs`), the file of its
  notes (`record.rs`), the file of a saved key (`keys.rs`), and the menu
  (`text.rs`). It opens no connection: it is handed the way to ask a
  node, so every test hands it a table instead.
- **The way to a node is in `cvn-net`** (`wallet_web.rs`, and
  `web_proxy.rs` for a plain web proxy), and `start\wallet.rs` of
  `cvn-node` puts the two together.
- **Typing that is not shown** is `hide_typing` in `machine.rs` of
  `cvn-miner`, beside the other things that touch the machine.

The lock file gained the crate `cvn-wallet` and no crate from outside.

The window wallet (the rest of `app.go`) came next, as a program of its
own in a workspace of its own, built on `cvn-wallet`: see "The wallet in
a window" below.

### The text wallet: how it was checked

- **The Go menu, played 351 times.** A Go tool
  (`node\answer_key_wallet_menu_test.go`, built only when asked for) runs
  the Go program's own menu on what a person types, with two stand-in
  nodes, and writes down every byte printed, every question put to a
  node in its order, every transfer handed in and every file left. One
  test plays the same in the Rust wallet and compares 4,665 answers
  (`crates\cvn-wallet\tests\menu_answers.rs`). It also holds that typing
  is hidden at every question for a key, the words or a password, and at
  no other. The numbers of scripts and of answers are fixed in the test,
  so that a script passed over shows.
- **About 3,100 answers on giving and on choosing coins** (`wallet.json`,
  ten tests in `crates\cvn-core\tests\wallet_answers.rs`).
- **What a web proxy is sent**, byte for byte, in 37 cases of 61 requests
  (`wallet_proxy.json`, written by
  `node\answer_key_wallet_proxy_test.go`), and eleven tests beside it of
  what Go's client cannot be asked: a proxy that never answers, an answer
  that trickles in past the time, a head without end, pieces that are not
  well made (`crates\cvn-net\tests\wallet_proxy_answers.rs`). They ask a
  stand-in on this machine over a real connection.
- **What is typed in bytes that are no text**: four tests, with 28 texts
  whose blank space Go takes off in ways worked out by running Go
  (`crates\cvn-core\tests\typed_bytes.rs`), and eight scripts of the menu.
- **29 of the Go program's tests of the wallet, translated**: 12 in
  `cvn-core\tests\go_wallet`, 8 in `cvn-wallet\tests\go_wallet`, and 9 in
  `cvn-node\tests\go_waiting`, where a wallet asks a node's own pages
  over a real connection on this machine and its transfers go into that
  node's waiting transfers. Seven were left out: five are the window
  wallet's, translated since (see "The wallet in a window"), and two
  call a private step that the menu's scripts go through instead. A
  helper translated the nine on a chain; each was
  shown to fail when one figure in it is changed, and one was read
  against the Go test line for line.
- **26 tests worked out by hand** (`crates\cvn-wallet\tests\by_hand.rs`)
  for what the Go tool cannot show: the limits at their exact byte, the
  three days and the thirty at their exact second, a terminal that hides,
  and the real way to a node reading no more than it is asked for.
- **The two programs side by side on the development network**, on 5
  December 2026, reading only: with no node to ask, a balance of a real
  address, and sending, combining and renewing as far as a key made for
  the run that holds nothing. The screens were the same to the byte
  (1,592, 1,878 and 4,639 bytes). No transfer was handed to a real node.
- **124 faults put in on purpose, one at a time**, in the wallet's own
  files, in what `cvn-core` gained for it, in the way to a node and in
  the request to a proxy. 120 were caught at the first run. The other
  four were in the way to a node through a proxy, and each is caught
  now: Go's client was asked five cases more (a page said to be
  elsewhere with the place left empty, a body sent after a status that
  has none, twice, and an answer in pieces that breaks off after its
  last piece, twice), and one test was worked out by hand, for a wallet
  sent on a tenth time by the node on this machine after a proxy sent it
  on nine times. The Rust code was right in all four; no test had held
  it.
- **The whole of it together**, on 6 December 2026: `cargo fmt` clean,
  no word from the lints, 1,321 tests passed, none failed, 4 left for
  when they are asked for, and the network's first block shown the same
  by both programs, byte for byte.

Found by the checking, and written under "Odd things" in `PARITY.md`:
number 110 (the Go menu goes on without end when what is typed ends) and
number 111 (the menu shows no address after a settings file with a
setting that is no text was written over; mended on 6 December 2026,
see "The wallet: odd things settled on 6 December 2026"). Follow-up 10, on the order of
coins of one amount, was settled with this part.

### The text wallet: read by a reviewer

One reviewer read the finished wallet against the Go files, and the web
library's own code. It found nothing that loses coins or a key, or sends
what was not agreed to. What it found, and what was done:

- **Behind a web proxy the Rust wallet asked for a tunnel to each seed**,
  where Go's client asks the proxy for the page. Behind a proxy that
  gives tunnels to port 443 alone, the Rust wallet would have reached no
  seed. Mended: the request is written by hand (`web_proxy.rs`) and held
  to what Go's client sends.
- **Typed bytes that are no text were all made one character**, so a key
  saved by the Go wallet under such a password would not open in the Rust
  wallet, and two such passwords were one. Mended: what is typed is kept
  as bytes from the terminal to the lock.
- **An address typed for a balance with a control character after a `#`**
  was not asked for, where Go asks as far as the `#`. Mended.
- **The day a renewal was sent is told in UTC**, in local time by Go.
  Kept, and written in `PARITY.md` (follow-up 18).
- **A height too large for a whole number** follows Go on Intel's
  processors only. Written in `PARITY.md`.

Of the tests it called weak:

- **No test saw whether typing was hidden.** Mended, in a test of its own
  and in every script.
- **One comparison could never fail**, and the scripts were counted with
  "at least". Mended: both numbers are exact.
- **The real way to a node was tried only for how much it reads.** The
  tests through a proxy now try the time limits, the nine times a wallet
  is sent on, a transfer that is not handed in again elsewhere, and the
  type and length a transfer is sent with.
- **Two things it had meant to try and did not** are scripts now, and
  both programs do the same: a list of coins that holds `null`, and a
  file of notes that is empty.
- **Left as they are, and written under "What the checks do not show"**:
  the Go menu tool writes down no headers and no file modes; the replay
  writes some of its starting notes with the Rust wallet's own writer
  and reads what was left with the Rust wallet's own readers; and that
  the two files are written for their owner alone is checked nowhere,
  since the tests run on Windows.

### The wallet in a window: what was built

The Go program's wallet in a window, on Nikola's word of 5 December 2026:
"Then build the window with Tauri, as a program of its own in a workspace
of its own. The node and miner stay as lean as they are, and none of the
wallet's crates enter their `Cargo.lock`", and of 6 December: "Yes, build
it". It is the rest of `app.go`, `wails_desktop.go`, and the screen in
`frontend\src`.

Where it went:

- **What the screen asks is in `cvn-wallet`** (`window.rs`): the seven
  calls of the Go program's `App`, call for call and sentence for
  sentence. It draws nothing and opens no connection, so it is held to
  the Go program without a window. Sending, giving, combining and
  renewing are the text wallet's own (`actions.rs`), so they are still
  written once. How the text wallet finds this machine's address was
  given a form both wallets call (`machine_address_from` in `text.rs`).
- **The program is `wallet-window`**, built with Tauri 2 under the name
  `cvn_wallet`. `src-tauri\src\main.rs` hands each of the seven calls on
  and opens the window, as `wails_desktop.go` does. `machine.rs` reads
  what the owner chose before the window opens (the network, the seeds,
  the settings file) by calling the node's own code for it, and makes a
  wallet for each question, which holds nothing afterwards: a key typed
  for a transfer is let go of when the answer is given. It is not wiped
  from memory, in this program or in the Go one.
- **The screen is the Go program's** (`src\App.svelte`), with one line
  changed: where the seven calls come from. (Since 10 December 2026 it
  differs in two things more, on Nikola's word: number 135 in
  `PARITY.md`.) That is `src\calls.js`,
  which hands each call to the command of the same name. The Go screen's
  `style.css` and `assets` were not copied: nothing in that screen uses
  them.
- **The screen is built into the program.** `dist` holds the screen as
  Vite built it and is kept in the repository, so `cargo build` alone
  makes the program, and no build fetches its screen from a port of the
  machine. The screen may load nothing from outside the program and ask
  nothing but the program (the content policy in `tauri.conf.json`).
  `npm run build` also notes the sum of every file the screen was built
  from and of every file it built (`stamp.mjs`, `built_from.json`), and
  a test works the sums out again, so a screen changed and not built
  again fails `cargo test`.

What it cost in crates: the window's lock file names 451 crates, 309 of
them not in the node's. The node's lock file did not change, and names
145 as before. A test in the window program holds every crate the two
share to the version the node's lock file gives it
(`the_window_is_built_from_the_crates_the_node_was_tried_with`), since
what the wallet sends a node was tried at those versions.

One sentence of `cvn-core` changed: a key that is no key for the curve is
now refused beginning with the Go program's words, "failed to compute
asymmetric ecdsa mathematical signatures: " (`signature.rs`). The
window's scripts showed it.

Not done: an installer (`bundle` is switched off in `tauri.conf.json`),
a build for Linux or macOS, and the change-over from the Go program's
window. Nikola's word of 6 December 2026 is that the installer is made
at the end, when everything is ported and the Rust program is ready to
take over (follow-up 28). It does not make the
wallet a light client: the window asks a node for everything it shows,
as the Go window does.

### The wallet in a window: how it was checked

- **The Go window's seven calls, played 232 times.** A Go tool
  (`node\answer_key_wallet_window_test.go`, built only when asked for)
  calls the seven functions of the Go program's `App` as its screen
  calls them, with two stand-in nodes, and writes down what each call
  gave back, every question put to a node in its order, every transfer
  handed in and every file left. One test makes the same 426 calls of
  the Rust wallet and compares 2,529 answers
  (`crates\cvn-wallet\tests\window_answers.rs`). The numbers of scripts,
  of calls and of answers are fixed in the test, so that a script passed
  over shows. Two answers are compared without a library's words, and
  that it is two is fixed too: one of a key that cannot sign, one of a
  file the system would not move.
- **The same 426 calls through the program's own commands.** A second
  replay, in the window program (`src-tauri\src\wiring.rs`), builds the
  program as `main` builds it, on Tauri's stand-in for a window, and
  makes each call as the screen makes it: the command's name and a JSON
  body of named arguments. So an amount and a fee swapped on the way
  from the screen to the wallet would show. Two answers are passed
  over, and that it is two is fixed: the day a renewal was sent, in
  scripts whose machine is not at UTC (see `PARITY.md`).
- **The screen's names.** A test reads `src\calls.js` as text and holds
  each of its seven functions to one table: the command it calls and the
  names it hands over, in the Go program's order. The second replay
  builds its calls from that same table. It also holds that the screen
  takes in those seven functions and no other.
- **What is read before the window opens**: ten tests in `machine.rs`.
  The network asked for and its seeds, from the command line and from
  the environment; no window on a network that is none, on one named
  twice, on seeds that cannot be read, or on a settings file with a
  mistake in it; the node on this machine asked first; an address on the
  command line told without the status page being asked; and the
  wallet's files looked for in the folder the program was started in.
- **Five of the Go program's own tests of the window, translated**
  (`crates\cvn-node\tests\go_waiting\wallet_window.rs`), where the wallet
  asks a node's own pages over a real connection on this machine and its
  transfers go into that node's waiting transfers: a gift only when both
  fields are filled, the figures before a gift, what is typed as a
  gift's address never shown back, renewing and combining free unless a
  fee is named, and the question before a renewal is sent again. A
  helper translated them; each was shown to fail when one figure or word
  in it is changed, and two were read against the Go tests line for
  line. With them 34 of the Go program's tests of the wallet are
  translated, and two are left out.
- **74 faults put into `window.rs` on purpose, one at a time.** 68 were
  caught at the first run. The other six are caught now: six scripts
  were added to the Go tool for them (a fee of spaces, an address that
  needs Go's escapes, a hash with spaces round it, a skip that must not
  renew everything, notes that cannot be written, and a second try that
  a node refuses in the words of nothing due).
  The Rust code was right in all six; no script had held it. Two more
  faults were written and struck from the list, since they change no
  answer: the spaces round a recipient are taken off a second time
  further in.
- **20 faults put into the wiring**, in `main.rs`, `machine.rs` and
  `calls.js`: arguments swapped, one call handed to another, a call
  left out, a name changed in the screen's file, the command line not
  handed on, the folder, the seeds and the order of the nodes. All 20
  were caught.
- **The program itself, started once**, on 6 December 2026, with a
  stand-in for a node on this machine and the web view driven from
  outside. The screen showed the newest block and the machine's address,
  asked for the balance, each of the seven calls came back with an
  answer, and the screen was refused an address outside the program. No
  real node was asked and no transfer was sent.
- **The two screens compared**: `src\App.svelte` differs from the Go
  program's in the one line, and `index.html` and `main.js` in nothing.
  The screen was built a second time into another folder and came out
  the same as the one kept, byte for byte.
- **The whole of it together**, on 6 December 2026, after the review's
  mends: `cargo fmt` clean, no word from the lints, 1,327 tests passed,
  none failed, 4 left for when they are asked for, and the network's
  first block shown the same by both programs, byte for byte. In the
  window program, which is built and tried apart: `cargo fmt` clean, no
  word from the lints, 16 tests passed, none failed, and a build for
  release made.

### The wallet in a window: read by a reviewer

One reviewer read the finished window against `app.go`, `main.go`,
`wails_desktop.go` and the Go screen, and read Tauri's own code for what
its settings do. It found nothing that loses coins or a key, sends what
was not agreed to, or lets a page that is not the wallet's own screen
call the wallet; no typed text that makes the program fail; and the
seven calls the same as the Go program's in every trim, every order of
checks and every sentence. What it found, and what was done:

- **The screen the program carries was not the screen the tests read.**
  `cargo build` packs whatever `dist` holds, and every test read
  `src`. A screen changed and not built again, with an amount and a fee
  the wrong way round, would have passed every test. Mended with two
  tests: the sums of `built_from.json` worked out again, and the built
  file itself read for its seven calls, each name given the argument in
  its place. Each was shown to fail, on a changed `calls.js` and on two
  names swapped in the built file.
- **No test held the settings a wallet's safety rests on.** Mended: one
  test holds that the program shows the screen built into it and no
  other, that there is no address to fetch a screen from, the content
  policy to the letter, that no capability is given (so no page from
  elsewhere may call the seven commands, and the screen may call none
  of Tauri's own), and that a release build does not open the web
  view's tools.
- **Two answers of the second replay were passed over whole**, where
  only the day in them differs. Mended: the day alone is cut out, and
  the rest of the sentence is compared.
- **An answer that a node could not be reached was cut to its end**, so
  the address a transfer was to be sent from, which follows, was not
  compared there. Mended in the stand-ins all three replays share.
- **The lines said before the window opens were held loosely.** Mended:
  two tests hold them to the Go program's to the letter.
- **A comment said a typed key is gone** when the answer is given. It is
  let go of, not wiped, as in the Go program. The comment says so now.
- **Differences not yet written down**: a line more for seeds that are
  passed over, a point alone as a fee, the sentence when no window can
  be opened, the commands the Go build runs in place of its window, and
  a fault while a call is answered. All are in `PARITY.md` now, with
  two odd things both programs do (numbers 113 and 114).
- **Left as they are, and written under "What the checks do not show"**:
  the program's own start (`main`) is run by no test, and a build for
  trying has the web view's tools.

### The wallet: odd things settled on 6 December 2026

Nikola was asked about numbers 110, 111 and 113 of `PARITY.md`, and said
to mend them.

- **Number 110** was mended when the text wallet was ported: the wallet
  closes when what is typed comes to an end. It stays.
- **Number 111.** The wallet reads this machine's address as the node
  reads it (`machine_address_from` in `text.rs`, which the menu and the
  window both call): a setting that is no text is passed over, and the
  address beside it stands. The Go program's answers are not changed.
  The replays say where the Rust wallet is expected to differ, and count
  it so that it cannot grow unseen: four lines in three scripts of the
  menu, and one answer of the window, in the replay of `window.rs` and
  again through the real commands.
- **Number 113.** When the wallet cannot open it shows the lines it said
  in a small window of the system's own (`not_opened.rs` in the window
  program, by the call `MessageBoxW` of Windows), and ends with 1 when
  that is closed. It is shown where the start is refused (a network
  that is none, two networks named, seeds that cannot be read, a
  settings file with a mistake in it) and where the wallet's own window
  cannot be opened. The crate that makes the call, `windows-sys` 0.61.2,
  was in the window's lock file already, under Tauri: the file holds
  its 480 crates still, and one line more that names it. The node's
  lock file is untouched. On another system than Windows nothing is
  shown, as before.

How number 113 was checked: the build for release was started twice
where it must refuse, with a network that is none and with a settings
file cut off in its first line. Both times a small window with the
wallet's name came up, its text was read back from the system and held
every line the program says, and the program ended with 1 when the
window was closed. Five faults were put into the new code one at a time
(the lines left out, a nought kept inside the text, no nought at its
end, and each of the two places in `main` ending without telling why),
and each was caught. `main` is still run by no test; one test reads it,
and holds that wherever it ends the program the line before tells why.

Not tried: a machine on which the wallet's own window cannot be opened
(one without the web view). The small window asks nothing of the web
view, so it should show there; nobody has seen it.

The worktree `E:\cvn_rust_rules` and its branch `rule-mends` were
removed the same day, on Nikola's word. The branch was wholly inside
`first-parts`, and the folder held earlier drafts of what `first-parts`
holds in full.

The whole of it together after these mends, on 6 December 2026:
`cargo fmt` clean, no word from the lints, 1,327 tests passed, none
failed, 4 left for when they are asked for, and the network's first
block shown the same by both programs, byte for byte. In the window
program, which is built and tried apart: `cargo fmt` clean, no word from
the lints, 21 tests passed, none failed, and a build for release made
with its lock file held.

### The pool's record: what was ported

On Nikola's word of 11 December 2026 the pool is ported in five steps,
each a commit: the record of shares and its copies, the pool's reading of
the chain, paying out, mining at a pool, and the pool's pages. A node
mines for itself unless its owner asks otherwise, and joining a pool is
to be easy for those who would rather. He said of the record that it need
not be ported exactly as it is in the Go program. This is the first step.

`crates\cvn-pool` is the eighth crate. It holds the record a pool keeps
(`pool_ledger.go`) and the copies of it (`pool_backup.go`, but for the
schedule and the two commands, which come with the program that runs a
pool):

- `lib.rs`: the record. A share and its weight; the window a reward is
  shared over (`window_work`); the division (`split`), exact, rounded
  down, with the units left over to the address with the most work; the
  blocks the pool found, waiting, counted or lost; counting a block once
  and crediting every address in one writing (`decide`); what each
  address has earned and is owed; forgetting the shares no block could
  reach; the pool's speed; and the record as the pool's page shows it
  (`view`). The numbers are the Go program's: two blocks to a window,
  four windows kept, ten minutes for the speed, two million shares at
  most, the newest two hundred decided blocks in memory.
- `coding.rs`: how an entry is written in the file.
- `check.rs`: the check that a file is a whole record and adds up
  (`checkPoolRecordFile`), with the Go program's sentences.
- `backup.rs`: a checked snapshot named after its moment, the newest
  kept, when another is due, and putting a copy back.

**Not the Go program's file.** The Go program keeps its pool's record as
JSON in a bbolt file. This one is a redb file, as this program's chain
file is, with five tables (`shares`, `blocks`, `accounts`, `coins`,
`meta`), and each entry in a form of its own: one byte for the form, then
the fields in a fixed order, numbers eight bytes highest first and texts
with their length before them. An entry that does not read to its very
end is one that cannot be read. Neither program reads the other's
record. A pool that changes from the Go program to this one therefore
begins a new record. Nikola's word on 11 December 2026: nobody will run
the Go program's pool, since the Go program is to be frozen, so nothing
is carried over and the Rust program does all the paying. The file says of itself that it
is a pool's record (`kind` in `meta`), and a file of this program's that
does not say so, a chain file for one, is refused and not written into.

**Not as the Go program does**, each with its number in `PARITY.md`:

- A record in which anything cannot be read is not opened (140).
- A copy is put back the way a chain file is: copied beside the record
  and held to its fingerprint first, the old record kept under a name no
  file bears; and no new record is begun where a restore was cut off
  (141).
- A block already in the record is not recorded again (142), and a share
  without an address is refused (143).
- Two sums that could wrap round do not (144), and a hundred and first
  copy in one second writes over nothing (145).

**Not yet, and where it comes:**

- Payments. The table of them, what the check asks of them, and "how
  far the chain was read" came with the reading of the chain (the next
  section). Preparing, signing and sending a payment come with paying
  out.
- The schedule of copies (one an hour, and one after payments), and the
  commands `--check-pool-backup` and `--restore-pool-backup`: with the
  program that runs a pool. (They came on 12 December 2026.)
- The division kept until the next share (`divided`, of
  `pool_inblock.go`): with mining at a pool. (It came on 12 December
  2026.)
- A block counted with no identifier for its reward leaves the record
  owing more than its coins, and its check then fails. The Go program's
  `decide` does the same, and its caller can give none (number 146). In
  this program the caller does not (the next section).

Two things were opened up in `cvn-store` for it, and nothing there does
otherwise than before: opening a file to be read without changing it now
takes how the file and its program are named (`open_file_to_read`, which
`open_chain_file` calls with "chain file" and "node"), and `beside`,
`same_file` and `free_suffix` of `backup.rs` can be called from outside
the crate.

### The pool's record: how it was checked

22 tests in `crates\cvn-pool`, written before the code. None could fail
first for a mend, as there was no Rust pool to mend: they were written
from the Go program's rules and from the six odd things above, and passed
when the code was there.

- `tests\record.rs`, 14: a share is found again when the record is opened
  again and the next takes the next place; a share must carry work and an
  address; a reward is divided over exactly the window, the oldest share
  counted in part, the left-over units to the most work and between
  equals to the first address, and the largest reward there can be
  without wrapping; the window; the speed over ten minutes, over the time
  run, and never over less than thirty seconds; a block that counts is
  credited once, a lost one credits nobody, and all of it is in the file;
  a block never placed is taken out; the page lists those mining by their
  work and then those owed; of five hundred shares the 439 no block could
  reach are forgotten, in the file too; a record with an unreadable
  account is not opened; a file of another kind is refused and left byte
  for byte; a record one pool holds is not opened by another; a block is
  not recorded twice; and a file of this program's that is no pool's
  record gets no table written into it.
- `tests\backups.rs`, 7: a copy is checked, named after its moment, told
  apart within a second, and the newest kept; which files in a folder are
  copies; a record that does not add up fails its check with the Go
  program's sentence and is kept as `failed-check`, not as a copy; a
  record is not checked while a pool holds it; a copy is put back, the
  record it replaces is kept, a second restore in the same second writes
  over nothing, and not while the pool runs; a copy that fails its check,
  or is the record itself, changes nothing; and no new record is begun
  where a restore was cut off.
- One in `coding.rs`: what is written is what is read, and an entry cut
  short, with something after it, in another form or under another name
  is not read.

Nothing here was compared with the Go program by an answer file: the Go
pool's tests need a running pool, and no answer file holds a division.
That comparison is owed, and is cheapest made of `poolSplit` alone.

### The pool's reading of the chain: what was ported

The second of the five steps, on Nikola's word on 11 December 2026:
"Start step two of the pool: the pool's reading of the chain. Mend any
oddities you find and note each one with the fix."

- `chain.rs`: `settle` decides every block the pool found once a hundred
  blocks stand on it (`poolSettle`): counted if the chain still holds it,
  lost if another block has its place. `read_chain` reads the blocks not
  read yet for transfers sent from the pool's address (`poolReadChain`).
  One the record does not know stops payments at once, and is taken into
  the record as a settled payment when it is a hundred blocks deep
  (`adopt_transfer`): what each address received, with its share of the
  fee, comes off what it is owed and never below nothing, the rest is
  written down as "beyond", the coins it spent leave the list and what
  it sent back to the pool joins it, all in one writing. A reading that
  does not hang together, block upon block, is thrown away. A block that
  has come to count is counted before any transfer is taken in. The
  sentences said to the owner are the Go program's.
- `payments.rs`: a payment and its four states (prepared, sent, settled,
  returned), as the record keeps it. Only the reading of the chain
  writes one yet, as settled.
- The chain is asked through three questions (`Chain`: the newest
  height, the block at a height, whether the chain is being changed), so
  the crate needs no node. `SeenBlock::of` takes them from a block.
- The record got a sixth table, `payments`, and "how far the chain was
  read" in `meta`, a height in eight bytes. A record made before has the
  table added when it is opened. The check now holds every account's
  amounts on their way and paid against the payments, and every coin set
  aside against its payment, as `checkPoolRecordFile` does.
- A copy made by this program does not say how far the chain was read,
  and putting any record back takes it out. The Go program's copy says
  it and only its restore takes it out. Either way a pool given a copy
  reads the chain again from the copy's first block.

**Not as the Go program does**, each with its number in `PARITY.md`:

- A block that paid the pool is not counted while the chain shows no
  reward at its height (146). It cannot come about on a sound file.
- The owner is told of every transfer that was not waiting before, also
  when another went at the same reading (147).
- A transfer whose sums would wrap round is not taken in (148).

**Not yet:** nothing calls `settle` and `read_chain` yet: the program
that runs a pool will, every fifteen seconds, in that order. (The giving
back of a payment under way that a transfer overtakes had no test at
this step; it has two since paying out.)

### The pool's reading of the chain: how it was checked

12 tests in `tests\chain.rs`, written before the code; 34 in the crate.
Three hold a mend, and each was seen to fail with its mend taken out:
a block is not counted while the chain shows no reward for it; the owner
is told of a new transfer when another went at the same reading; and a
copy does not say how far the chain was read. The others: a block counts
at a hundred blocks and not before, and not while the chain is being
changed; a replaced block is lost; a transfer by hand is taken in when
deep enough, with its fee shared, its coins gone, its change kept and
the amount beyond what was owed written down, and is found again after
the record is opened again; one whose block was replaced is forgotten;
a broken reading is thrown away; a block is counted before a transfer is
taken in; a new record reads from now and one opened again goes back a
hundred blocks; a record that says it read further than the chain goes
reads from its first block; and a record without the payments table is
opened and given it.

### The pool's paying out: what was ported

The third of the five steps, on Nikola's word on 11 December 2026: "Start
step three of the pool: paying out. Mend any oddities you find and note
each one with the fix."

- `payments.rs`, what the record does (`pool_payments.go`):
  `prepare_payments` works out a run and sets it aside in one writing:
  every address owed 1 CVN or more, and every address owed at least
  0.002 CVN that has gone twelve hours without a payment, the most owed
  first, in transfers of up to 49 addresses, from the pool's free coins
  largest first, with the fee of 0.001 CVN shared among those a transfer
  pays and the odd units on the first. Where the coins do not reach, or
  would leave change too small to be a coin, the address owed least is
  left out and the rest tried again; where the address owed most cannot
  be paid, it waits and the others are tried. `mark_sent`, `note_mined`
  and `settle_payment` take a payment through its states, the last in
  one writing: the amounts paid, the coins it spent gone, its change a
  coin. `return_payment` and `return_stale_payments` give back what was
  never signed, and a payment prepared before the record was opened only
  once a transfer signed for it has had time to be mined and found.
- `pay.rs`, what the node does with it (`pool_pay.go`): `Paying::prepare`
  (not while catching up; blocks counted and the chain read first;
  nothing while a transfer the record does not know waits),
  `accept_signed` (signed by the pool's address, exactly the payment
  prepared, tried against the coins before it is recorded as sent,
  recorded before it is handed to the network, handed in twice is taken
  once), `settle_payments` (looked for from a little below where the
  chain stood, again when a block looked at was replaced, handed to the
  network again every five minutes, settled a hundred blocks deep), and
  `release`. `payment_matches` and the command's own
  `payment_looks_right` are here too. The sentences are the Go
  program's. The figures are in `Settings`, the Go program's by default.
- The node is asked through `Node`, which adds six questions to the
  three of `Chain`: whether it is catching up, the smallest coin, whether
  a coin is there to be spent, who signed a transfer, whether it would
  take one, and handing one to the network. The crate still needs no
  node. A sent payment's transfer is kept as the text the network takes.

**Not as the Go program does**, each with its number in `PARITY.md`:

- An account under something that is no address is passed over, and the
  others are paid (149). In the Go program one such account stops every
  run.
- The pool's own address is not paid (150).
- Coins are combined only when there are more than a transfer may spend
  (151).
- The command's look at a combining asks what it asks of a payment: no
  coin twice, no sum that wraps (152).

Two smaller things, with no number. A signed transfer's outputs must name
the very addresses of the payment; the Go program takes off spaces
around them first, and the rules refuse such an address anyway. A sent
payment whose transfer the record no longer holds is still looked for
in the chain by its identifier, and the owner is told that it cannot be
handed over again; the Go program passes such a payment by. Neither can
come about from either program's own writing.

**Not yet, and where it comes:** the port on this machine that the
command talks to (`startPoolPayListener`, with its refusal of anything
that did not come straight from this machine), the command `--pool-pay`
itself with the key, the password file and its permissions, and what
answers `Node` from a real node (`poolCoinUsable` with the coins, the
waiting transfers and the sweep; `CheckTransferStandalone`;
`checkTransferAgainstCoins`): with the program that runs a pool. Until
then the program refuses a pool as it did.

### The pool's paying out: how it was checked

16 tests in `tests\paying.rs`, written before the code; 50 in the crate.
Three hold a mend and each was seen to fail with its mend taken out: an
address that cannot be paid does not hold up the others (149 and 150);
coins are not combined when that would not help (151); and the command
refuses a combining that names a coin twice or whose coins no number
holds (152). The others: a run from one coin, sent, mined and settled,
with the record adding up at each stage and all of it in the file; a
payment never signed gives back after ten minutes, at the command's
word, and after a restart only two hours and ten minutes on; 60
addresses go 49 to a transfer with the fee's odd units on the first 40;
what the coins do not reach waits and the others are tried; a small
amount is paid after half a day and not sooner; 201 coins are combined
and the payment follows; a signed transfer that differs in sender, fee,
coins, outputs or carries anything more is refused, each with the Go
program's sentence; the command's look refuses each thing the Go
program's does; a run through the node's side with a transfer mined,
its block replaced, and found again; a transfer the node would not take
is never recorded as sent; nothing is prepared while catching up or
while a transfer by hand waits, and once that is taken in the prepared
payment it overtook gives back; a sent payment gives back only when a
transfer by hand spent its coin; and the command gives back what it
will not sign.

Two tests' first expectations were wrong and were put right from the Go
program's code, not from what the Rust code did: a run that leaves
eleven addresses for want of a free coin says so, and the record's
check holds a block's parts to its reward.

### Running a pool and mining at one: what was ported

Step four of five, on Nikola's word of 11 December 2026 ("Yes, start step
four"). He ruled the same day that running a pool is "part of mining", so
the node that runs a pool, the port and the command that pay, and the
machine that mines at a pool are one step; and that a machine that joins
a pool mines for the pool alone: "he should be mining for the pool and
contributing to the pool hashrate". Mining alone stays what a machine does
that was told nothing.

**A node that runs a pool** (`--pool CVN_ADDRESS`):

- `work.rs` of `cvn-pool`: the difficulty each miner is asked for
  (`MinerPace`, `next_share_difficulty`: a step of at most four times up
  or down, never below the floor nor above the network's, a change under
  a fifth left alone) and the reward of a block divided
  (`reward_outputs`: at most fifty outputs, forty-nine miners and the
  pool where there are more, a part below 0.01 CVN paid to the pool's
  address and owed).
- `work_server.rs` of `cvn-node` as a pool's: a miner logs in with its
  own address and is asked for its own difficulty; an answer that meets
  it is a share in the record; an answer that meets the network's is a
  block, written into the record first and placed second; work that paid
  one miner everything is out of date once another has a share; the
  pool's limits hold a miner on this machine too.
- `pool_node.rs` of `cvn-node`: what the node answers its pool, to the
  two traits `cvn-pool` asks (`Chain` and `Node`): the chain's blocks,
  whether a coin can be spent, who signed a transfer, whether the node
  would take it, and handing it to the network.
- `start\pool.rs`: `start_pool` opens the record beside the chain
  (`pool_<network>.db`), the port for miners where the node listens, and
  the port for the paying command; every fifteen seconds it counts the
  blocks that have waited long enough, reads the chain, and looks after
  the payments under way, in that order; a copy of the record is made
  every hour and twenty seconds after a payment. A pool does not mine
  itself. `--check-pool-backup FILE` and `--restore-pool-backup FILE`
  are there too.
- The window of a pool shows its miners and their speed together where a
  miner's shows its address.

**Paying out** (`--pool-pay`, with `--password-file FILE` for a timer):

- `local.rs` of `cvn-pool`: who may speak to the port (`from_this_machine`:
  a caller on this machine whose request no web server passed on),
  where it is (the port for mining work plus one, on this machine's own
  address), the messages, and `password_file_too_open`.
- `start\pool_pay.rs` of `cvn-node`: `PayPages` answers `/prepare`,
  `/signed` and `/release`, to a `POST` of `application/json` only;
  `pay_out` is the command: the key first, then what the pool prepared,
  its own look at every payment, a typed `YES` when a person runs it,
  each transfer signed and handed back. Run by a timer it ends quietly
  with 0 when the pool is not running or is catching up.
- **The messages are not the Go program's.** Each is one JSON object
  whose values are all texts, and a payment travels as the record keeps
  it (`payment_bytes`, in hex). Both ends are this program on one
  machine and nothing else speaks to the port, so there is no Go program
  to agree with. A Go `--pool-pay` cannot pay from a Rust pool, nor the
  other way round; neither could read the other's record in any case.

**Mining at a pool** (`--pool-mine HOST`, or one line in
`miner_config.json`: `"mine_at_pool": "HOST"`):

- `start\pool_mine.rs`: no node is started and no chain kept. The fast
  miner is started at the pool with this machine's mining address as its
  name there, with all the threads mining may use. What it prints is
  read: the first share the pool takes is told, a share that came too
  late is counted without a word, a refused one is told at most every
  two minutes, and once a minute a line gives the speed and the shares.
  A miner that ends is started again after five seconds; one that ends
  three times within thirty seconds of starting ends the program with
  the line to start it by hand.
- Joining is one flag or one line, whatever miner was chosen before: the
  built-in miner cannot work for a pool, and the program says it uses
  the fast one. HOST alone means the port the network's pools listen on.
- One line is added to what the Go program prints at the start: "All of
  this machine's mining is for the pool: it does not mine for itself as
  well."

**Mended on the way** (numbers 153 to 156 in `PARITY.md`):

- 153: an answer the pool could not check is not written down as handed
  in, so the miner may send it again.
- 154: nobody logs in at a pool with the pool's own address.
- 155: the paying command signs nothing for a pool on another network.
- 156: the paying command counts a payment as sent only when the pool
  answers with that very transfer's identifier.

**What the questions left from steps one and three came to:**

- 142 (one block written into the record twice): the work server cannot
  bring it about. A nonce is taken once for a piece of work, and another
  nonce or other work gives another hash. `add_block` refuses it all the
  same, and the block is then not placed.
- 143 (a share with no address) and 149 (an account under something that
  is no address): a miner is given no work until it has logged in with
  what `looks_like_address` passes, the same test the paying command
  makes. Neither can come from the work server.
- 150 (the pool owing its own address): it could, by a miner logging in
  with the pool's address. That login is now refused (154).

**Not yet, and where it comes:**

- What a pool says of itself and of an address on its page
  (`/pool.json`) came with the pool's pages on 12 December 2026: see
  "The pool's pages: what was ported", below.
- `split` held against the Go program's `poolSplit` by an answer file is
  still owed (see "The pool's record: how it was checked").

**The Chicago pool's change-over.** The server at 173.199.93.189 runs the
Go pool, and changes to this program after the seeds have. A Go pool's
record cannot be read by this program, and nothing is carried over
(Nikola, 11 December 2026). So, in this order:

1. Stop new work at the Go pool, or tell its miners the day.
2. Let every block it found become a hundred deep, so that all of it is
   counted and nothing is "waiting".
3. Run the Go program's `--pool-pay` until it says there is nothing to
   pay. What stays owed is under 0.002 CVN an address: pay those by hand
   from the pool's key if they are to be paid at all, and wait until
   each such transfer is a hundred deep.
4. Keep the Go record (`pool_<network>.db`) and its copies somewhere
   else. This program refuses a file that is not its own kind, so the
   name must be free.
5. Start this program with `--pool` and the same address. Its record
   begins empty. Change the timer that pays to this program's
   `--pool-pay --password-file`.
6. Miners need change nothing: the port and the login are the same.

### Running a pool and mining at one: how it was checked

Tests were written before the code they try, and the four mends were
each seen to fail first or, for the three checks of 12 December, seen to
fail with the check taken out and pass with it put back.

- `crates\cvn-pool\tests\work.rs`, 16 tests: a miner's difficulty step
  by step, and the division of a reward into outputs at every edge
  (nothing to divide, a reward too small to be a coin, exactly fifty
  addresses, more than fifty, a part below the floor, the pool's rest too
  small to be a coin).
- `crates\cvn-pool\tests\local.rs`, 9 tests: the port and host, who is
  from this machine, a password file's permissions, every message read
  back as written, an answer half understood read as none, and
  `shown_plainly`.
- `crates\cvn-node\tests\pool_by_hand.rs`, 26 tests, with a real node
  and a real record under the work server: shares, duplicates, an answer
  the pool could not check, the divided block, a part below the floor,
  work out of date, the limits, the window's lines; then paying out end
  to end: a miner's blocks pay the pool's address, the command signs
  what is owed with the pool's key, the node takes the transfer, the next
  block carries it, and it is settled once it is deep. A key that is not
  the pool's, a `yes` that is not `YES`, a pool that is not running, a
  command started for another network, a pool that answers for another
  transfer, and every way the port turns a caller away.
- `crates\cvn-node\tests\pool_mine.rs`, 6 tests: the fast miner's lines
  read, the report, and the fast miner kept running, with the test
  program itself started again as the stand-in.
- `crates\cvn-node\tests\start_by_hand.rs`: a pool opens its record, its
  port for miners and its port for the paying command and does not mine
  itself; the two commands for a copy; `--pool-pay` starts no node and
  asks for the key first; `--pool-mine` and `"mine_at_pool"` start no
  node, leave no file behind, and run the fast miner at the pool.

Not shown by any of it: a real fast miner at a real pool over an hour (the
difficulty a miner settles at, the keep-alive), a pool with hundreds of
miners, and the Linux half of the password file's permissions, which the
GitHub run builds and tries and this machine does not.

### The pool's pages: what was ported

The fifth and last step of the pool, on 12 December 2026: the pages a
pool shows (`pool_page.go`), and the half of mining at a pool that reads
them (`poolFacts`, `poolFactsProblem`, `poolPageAddressOf`,
`poolPageRead` and `poolAccountAt` of `pool_mine.go`).

**The pool's side.** `pool_page.rs` of `cvn-node` reads the pool's record
and the chain, and `pages.rs` answers with it on the port every node
answers other nodes on:

- `/pool.json` gives every figure of the pool for a program. Its names
  and their order are the Go program's `poolPage`, `poolPageBlock`,
  `poolPagePart`, `poolPageAddress` and `poolPagePayment`, with the
  fields the Go program leaves out when they are empty left out the same
  (`counts_at_height`, `tx_id`, `mined_at_height`, `from_chain`,
  `beyond`). What reads a Go pool's page reads this one.
- `/pool.json?address=CVN_...` answers for one address, whether or not
  the page has room to list it; what is no address is answered 400.
- `/pool` is the page for a person: the Go program's page, sentence for
  sentence, but for what is listed below.
- The record is read at most every five seconds, however often the pages
  are asked for (`PAGE_KEPT_FOR`).
- A node that is not a pool answers as before: 404 and "this node is not
  a pool".

**The emblem.** Nikola asked for the CVN emblem on the pool's pages. It
is `crates\cvn-node\assets\cvn-logo.png`, the emblem of the project's
site (`site/logo.png` in the Go repository) made 128 dots each way, 26
kilobytes, and built into the program. A pool serves it at
`/pool/logo.png`, which a browser may keep for a day; the page shows it
beside its heading and names it as the picture for its tab. The page
still carries no script and loads nothing from anywhere else: its rule
for browsers (`Content-Security-Policy`) lets pictures come from the pool
itself and from nowhere else. On a node that is not a pool the path
leads where any path without a page leads, as in the Go program.

**Not as the Go program does, on purpose:**

- The five odd things 157 to 161 in `PARITY.md`: a list with nothing in
  it is `[]` and not `null`; one address is answered for with the time of
  its newest share; the page's sentence about blocks still waiting gives
  the pool's own figure and not a written-out 100; an IPv6 name goes in
  brackets in the fast miner's command; and a miner does not believe a
  page whose figures no pool could have.
- The pool's pages only read: asked with `POST`, `PUT` or `DELETE` they
  answer 405 and say how they may be asked, as every page of this
  program that only reads does (number 74).
- The commands on the page name this program: `./cvn_miner` on Linux,
  where the Go program's page says `./cvn_node`. `LaunchMiner.bat` is the
  same in both.
- A name that could do harm on a page (`<script>`, a blank) never
  reaches the page: this program's web server refuses a request with
  such a `Host` at the door, as the Go library's does.

**The miner's side.** `start\pool_mine.rs` of `cvn-node` now asks the
pool's page, at the pool's machine on the network's port for pages:

- Before mining begins it prints what the pool says of itself ("The pool
  says: ..."), and where its page is. A pool on another network ends the
  program before the fast miner is started. A page that does not answer
  stops nothing, as in the Go program.
- Each minute's line ends with what the pool has recorded for this
  machine's address: what blocks have paid it, what the pool owes it,
  what is on its way and what has been paid.
- The page is asked for where the pool is and nowhere it points to: an
  answer that sends the asker elsewhere is no answer (`get_where_asked`
  in `wallet_web.rs` of `cvn-net`, and on the trait `Web` of
  `cvn-wallet`). An answer is read as the Go program's reader reads one
  into a record: a name whatever its capitals, nothing said is nought,
  and a field of the wrong kind refuses the whole (`read_plain_fields`
  in `json.rs` of `cvn-core`).
- One line of this program's own: when the mining address is the pool's
  own address the owner is warned, since a pool run by this program
  takes no work for it (number 154). It is a warning and stops nothing,
  because a pool run by the Go program does take it.

### The pool's pages: how it was checked

Tests were written before the code they try and seen to fail first.

- `crates\cvn-node\tests\pool_by_hand.rs`, 9 more tests (35 in all),
  with a real node, a real record and real miners under the pages: every
  figure of `/pool.json` after a block two miners shared, and the names
  in the Go program's order; one address; the page for people, with the
  emblem, the figures and the commands, reached by name, by number and
  by a number of the long kind; the name on the page; the emblem itself
  and a node that is no pool; the pages asked the wrong way; the reading
  kept for five seconds; what is owed and a payment sent; and this
  program's miner reading this program's pool (the Go test
  `TestAMinerReadsThePoolsPage`).
- `crates\cvn-node\tests\pool_mine.rs`, 7 more tests (13, and the two
  stand-ins): where the page is; a Go pool's page read, with its `null`
  lists; a pool of another network; a page that is no pool's, in every
  way tried; figures no pool could have; one address's account; and the
  minute's line.
- `crates\cvn-node\tests\start_by_hand.rs`, 2 more tests: what the pool
  says is printed before mining begins, asked for on the network's port
  whatever port the pool hands out work on; and a pool of another
  network is not mined at.
- The emblem was looked at in a browser on a page with the pool's style,
  light: it stands beside the heading, 56 dots each way.

Not shown by any of it: the pages of a pool with hundreds of addresses
and payments under a real load, the page in a dark browser, and a Rust
miner reading a real Go pool's page over the network (the Go page's
fields were read from a copy written out by hand from `pool_page.go`).

### Built on Nikola's word on 4 December 2026

Six things, each asked for by name: three the port lacked, and three
where the Rust program is to do better than the Go program (those three
are under "Changed on purpose").

- **A node's calls leave from the address it was given to live at**
  (`connect_from` in `mesh.rs`, with the crate `socket2`), as the Go
  program's do. No published network names such an address; it is for
  several nodes on one machine, each at a loopback address of its own.
  With it the tests of joined nodes tell each node apart by its address.
- **The lock on a saved key** (`PasswordLock` in `recovery.rs`, with the
  crates `pbkdf2` and `aes-gcm`). It gives the Go lock's bytes: 31 locks
  and 51 openings of the Go program's own lock, none differing
  (`tests\lock.rs`, `vectors\lock.json`). The translated Go tests of
  the saved key use it in place of their stand-in, and hold again what
  they had to leave out: that the key is nowhere in the file in the
  clear, and that a file edited to show another address does not open.
- **Explorers are asked over `https://`** (`get_from_explorer` in
  `bitcoin_peers.rs`; `ureq` with `rustls`). An explorer's certificate
  is held to the system's own list of authorities
  (`rustls-native-certs`), as Go holds it, and neither program asks
  whether a certificate has been withdrawn. A proxy named in the
  environment is used by Go's rule (`proxy.rs`: 608 answers of Go's own
  client, none differing), a SOCKS proxy included. One client is kept
  for each proxy, so a connection is used again for the next page. On 4
  December 2026 each of the five explorers the program names was asked
  once for Bitcoin's height this way, and all five answered the same.
- **The three mends**: explorers alone, a connection that was over
  early, and the two tables.

How it was checked:

- **Answers of the Go program**: `lock.json` (82), `proxy.json` (608)
  and `explorers_only.json` (every page of three moments, with what the
  Go program does, which the Rust program is held to where it is meant
  to do the same and held to differ from where it is not).
- **Where the replays of the Go program now differ, they say so.** The
  replay of a follower's rounds (`tests\fetching.rs`) leaves two scripts
  at the step from which the Rust follower moves over (`MENDED_FROM`).
  The replay of kept connections (`tests\uplink.rs`) expects the Rust
  wait where the Go program records none, in twelve conversations. Both
  name number 78 or 58.
- **Tests by hand**: where a call leaves from, for seven kinds of
  address; a key saved and opened with the real lock, and a file that
  was edited; an `https://` address that answers in the clear; a web
  proxy, a SOCKS proxy and one that cannot be used; being sent elsewhere
  once and for ever; a node that moves over three blocks and sixteen
  blocks down; a page with a block missing; a broken explorer asked
  first; the allowance for looking lower and the starting block; a far
  end that went silent and one that hung up; the doubling wait and its
  most; and the three tables that forget.
- **46 faults put in on purpose, one at a time.** 45 are caught. One changes nothing that can be seen: pages joined though one does not carry the other on, since the chain itself stops at the first header that does not follow the one before. Three had no test that noticed at first, and a test was written for each.
- **One reviewer read all six.** It found the first form of the mend of
  number 58 got round for nothing: only a connection given up for
  silence was left alone, so a far end that hung up a second sooner was
  called again at once. The rule now goes by how long the connection
  lasted and not by how it ended. It found that one explorer whose
  pages never join used up the pages of a whole round, so that the
  explorers after it were not asked: looking lower now has an allowance
  of its own. It found that a SOCKS proxy named in the environment was
  passed over, so that an owner hiding a node's address would have been
  shown to five explorers: proxies now go by Go's rule. It found that
  the certificate check first chosen made Windows ask whether a
  certificate had been withdrawn, which Go does not: the system's list
  is now read and the check made here. And three addresses a node may be
  given to live at where Go connects and the first form did not: mended.
- **Written down and not mended**: a password is text; neither program
  wipes the key the lock is made with; pages of fewer than ten blocks
  leave a node that follows explorers alone where it is, in both
  programs; the list of authorities Mozilla keeps is built in with
  `rustls` and not used; and `ring`, which `rustls` uses, needs a C
  compiler when the program is built, which nothing needed before.
- **What calling from its own address showed.** One test of joined
  nodes was meant to hold catching up down a connection. Once each
  node was seen at its own address, the node behind found the other's
  pages and caught up over HTTP, and the test passed or failed by
  timing. The node ahead now serves no pages, as a miner behind a
  router serves none, and the test holds that the catching up went
  down the connection.
- **New crates**: 39 more in `Cargo.lock` (148 from 109): one for
  `socket2`, ten for the lock, and the rest for TLS.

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

## The second round of outside review

In December 2026 `ca7412a` was read in five parts by an outside reviewer
(Gemini; the prompts R4 to R8 and the five reports are kept outside this
repository). These are reviews by an AI. None is an audit by an
independent person or firm. Each part's main result was a pass on parity
with the Go program; the findings are mended one commit at a time, each
with a test that failed before the mend, in an order agreed with Nikola
on 8 to 10 December 2026. A finding is checked against the code before
anything is changed, and one that cannot be shown is written down as
such. What has been done so far:

| Finding | What it said | What was done |
|---|---|---|
| Part 1 F-01, the relay part | When a copy of an announced block comes, those still waiting to be asked for it are dropped (`fetch.waiting.clear()` in `relay.rs`). If the copy then cannot be placed, nobody is left to ask: each of them announced the block once and will not announce it again | True, shown by a test (`those_who_announced_a_block_are_still_asked_when_the_copy_that_came_was_no_good`). The Go program does the same and more: it never unmarks the block at all (number 90 in `PARITY.md`), so this was a mend to the Rust program alone, and no Go file was changed until 11 December 2026, when on Nikola's word the Go program was mended as well (`announcedBlockWasNoGood` in `block_relay.go`, for a copy that breaks a rule). Those waiting are now kept when a copy comes; when the copy is unmarked they are asked in their turn, and if the wait to ask the next one had ended meanwhile it is started again (`Mesh::forget_announced_block_arrived`). A copy that is being checked still stops anybody else being asked. The answer file `relay.json` records the Go program's emptied list at six steps; the test that reads it now expects the kept list there and counts the six |
| Part 5 F-01 | The web server serves 1,024 connections in all, a thread each, with no limit for one caller, and a caller past the limit waited to be let in while nobody else was let in: one caller holding 1,024 idle connections locks everyone out, the owner's own wallet too. The Go program answered the next caller in 0.9 ms | True, shown by a test (`a_caller_that_finds_no_place_is_hung_up_on_at_once_and_the_next_is_let_in`). The Go program has no such limit, so this is a mend to the Rust program alone. One address may now hold 32 connections (an IPv6 address counted under its first 64 bits), 64 of the 1,024 are kept for this machine's own callers, who are not held to the 32, and a caller for whom there is no place is hung up on at once (`Places` in `web.rs`). Left as it is: a connection still costs a thread, and thirty addresses working together can still take every place open to callers from outside, though not those kept for this machine. Shown only by tests on this machine: the reviewer's own run against a node on a network has not been made again |
| Part 5 F-02 | Blanks at the start of a line that carries a header on were read on past the limit for headers, until the ten seconds for them ran out; the Go program stops at the limit | True, shown by a test (`blanks_without_end_on_a_line_that_carries_a_header_on_are_stopped_at_the_limit`: told after 8.0 seconds where the limit was passed at once). Mended: the blanks count, and past the limit the caller is told 431 as for any other header too large |
| Part 5 F-03 | `/blocks/batch` makes its answer, up to four megabytes, and the server copied it whole before sending; a slow caller kept both for up to two minutes, with no limit on how many at once | True by reading; the copy was plain in `answer_bytes`. Mended in two ways. An answer longer than 64 KiB is sent from where the page made it and is not copied (`write_answer`; the bytes sent are the same, held by `a_long_answer_arrives_whole_however_it_is_framed`, which passed before the mend too). And only 32 pages of blocks are held at once, 4 for one address, the rest told 429 or 503 (`only_so_many_pages_of_blocks_are_held_at_once_and_few_for_one_address`, which failed first). The Go program never gives those two answers here: it is in `PARITY.md` under what is not the same. How much memory a node under such callers now uses was not measured |
| Part 1 F-01 (the rest), F-04, F-05, and part 3's flipped bit in a field's name | A copy of a mined block, changed where its identifier does not look (a size written `0.0`, bytes in `extra`, an unknown list), keeps the identifier and the proof and is refused, or is refused by one way of reading and taken by another | True, and one thing, which the Go program has too: `extra`, an input's `signature` and `data_size_kb` are outside the identifier there as here, Go's size counts them the same way, and Go's reader of many blocks has only the one limit as well. F-01 adds the way a size was written, a rule of this program alone that no network has named. A refused copy is not remembered against the block, so the true copy is taken afterwards, and nodes do not end on different chains. What it cost was in a sync pass: the branch was measured by identifier and proof alone, the node took its own blocks off, was refused the copy and put them back. Shown by a test (`a_copy_changed_where_its_identifier_does_not_look_adds_nothing_to_a_branch`: the copy's work was counted, 196608 where 65536 was right) and mended on Nikola's word, in the Rust program alone: such a copy now ends the measuring (number 115 in `PARITY.md`). The size's count and the two readers' limits are left as the Go program has them |
| Part 1 F-07 | The key made ready ahead always had its programs made the Go way, also for a block whose proof is checked as published RandomX makes them (`published_randomx_from`) | True, and this program's alone: the Go program has no such height. No network names one, so nothing ran wrong. Shown by tests (`the_key_made_ready_ahead_is_that_of_the_block_a_keys_lag_above_the_newest`, which fails with the mend switched off, and `a_key_is_made_ready_with_its_programs_made_the_way_asked`) and mended: the key is made ready the way the proof of the block looked at will be checked (`Verifier::make_ready_as`, `warm_next_key`) |
| Part 1 F-02 | The CVN edition of XMRig mines published RandomX at every height; the work server checks its answer the Go way below `published_randomx_from`, so on about one key in 530,000 a good answer is refused | True, and the Go program's own: a Go node with the same fast miner refuses the same answer (number 25 in `PARITY.md`). On Nikola's word, mended in this program alone without changing what is valid: under such a key no work is handed to miners of other makes and the built-in miner mines (number 116 in `PARITY.md`; test `no_work_goes_to_other_miners_under_a_key_whose_programs_are_not_the_published_ones`, played with a stand-in, since no such key is known). It ends for good when a network names the height |
| Part 2 F-06 | Once the fast miner has connected, the one minding it waits until it ends and no longer looks at the switch that ends the node; any outside miner counts as "connected" | The first half is this program's alone, since the Go program has no such switch: true, shown by a test (`a_fast_miner_that_has_connected_is_ended_with_its_node`: still waited on after 17 seconds) and mended in `run_fast_miner_once`. A node that ends as a whole program ended its fast miner anyway, through the system. The second half is the Go program's rule: on Nikola's word only a miner on this machine now counts (number 119; test `a_miner_on_another_machine_does_not_stand_for_the_fast_miner_having_connected`) |
| Part 2 F-01 and F-02 | The program found is run with `--version` before its edition is known, and all it prints is read; its lines are shown with whatever control characters they hold, up to a mebibyte a line; a speed of `inf` is taken | True, and the Go program does each of them (`usableFastMiner` reads all of `Output()`; `fastMinerMessage`; a scanner of a mebibyte; `ParseFloat` with `speed >= 0`). Only a program other than the CVN edition, put where the owner's own files are, can use them. Mended on Nikola's word, in this program alone (numbers 117 and 118; tests `only_so_much_of_what_a_program_prints_for_its_version_is_kept`, `a_speed_that_is_no_number_of_hashes_is_not_taken`, `a_line_is_shown_without_its_control_characters_and_only_so_long`) |
| Part 4 F-01 | Combining, renewing and a second try of a renewal ask the node for the coins once to show what would be done and again after the yes, and sign by the second answer: a node that lies the second time has the owner sign up to 25 transfers, each with the agreed fee, where one was shown | True, shown by tests that failed first, two transfers signed where one was agreed to (`combining_signs_the_transfers_that_were_shown_and_agreed_to_and_no_more`, `renewing_signs_the_transfers_that_were_shown_and_agreed_to_and_no_more`, `a_second_try_signs_the_transfers_that_were_shown_and_agreed_to_and_no_more` in `by_hand.rs`, and for the window `a_yes_in_the_window_sends_again_what_the_question_was_about_and_no_more`). The Go program does the same (`textWalletCombine`, `textWalletRenew`, `textWalletRenewAgain` in `wallet.go`, each calling `CombineCoinsFromWallet`, `RenewCoinsFromWallet`, `RenewAgainFromWallet`, which fetch again), so this is a mend to the Rust program alone (number 120 in `PARITY.md`). What is signed is now of the one answer that was shown. The two replays of Go's answers leave out Go's second asks, each counted: 100 in the menu's scripts, 3 in the window's. One menu script ends otherwise than in Go, on purpose: where no node says the newest block after the yes, Rust renews what it showed |
| Part 4 F-06 | 45 coins of the largest amount wrap the balance to below nought; a date or a part set aside that no coin has is believed | True, shown by tests that failed first (`a_list_of_coins_that_no_chain_could_hold_is_not_believed`, with 44 coins, the fewest that wrap; `the_balance_shows_no_coins_from_a_list_that_no_chain_could_hold`). The Go program sums the same way (`textWalletBalance`). Mended in this program alone (number 121): a list no chain could hold is not believed, and the next node is asked. A date that is nearer than the true one, or a part set aside that could be true, cannot be told from a true one and is still believed; the most it costs is the fee the owner chooses for a renewal |
| Part 4 F-04 | The window's screen takes an answer for a success if it holds `SUCCESS` anywhere (`includes`), in combining and renewing | True, and it came from the Go program's file, which has the same two lines (number 135 in `PARITY.md`). Left at first, the screen being Go's file. Mended on 10 December 2026 on Nikola's word, in the Rust window's screen alone, the Go program being frozen: all three handlers read the first word (`startsWith`). (On 11 December 2026 he had the Go program's screen mended the same way.) Shown by a test of the screen's text that failed first (`the_screen_reads_a_success_by_its_first_word_and_keeps_no_key_it_has_used` in `wiring.rs`); the screen was built again and `built_from.json` noted afresh. No answer of the wallet's holds the word anywhere but at its start: the 73 successes of the answer file all begin with it |
| Part 3 F-01 | A backup given as `<chain file>.restoring` is emptied and removed by the restore, and with no chain file there neither is left; given as `<chain file>.replaced-<time>` it is written over by the old chain file; two restores in one second write over the first's kept file | True, each shown by a test that failed first (`a_backup_named_as_the_working_copy_is_refused_and_left_whole`, `a_backup_named_as_the_file_set_aside_is_not_written_over`, `two_restores_in_one_second_each_keep_the_file_they_replaced`, and `the_chain_file_is_not_its_own_backup` in `go_storage\backups.rs`). The Go program's `restoreBackup` does the same, line for line, so this is a mend to the Rust program alone (number 123 in `PARITY.md`). Such a backup is refused before anything is touched, and the old file is kept under the first name that is free |
| Part 3 F-02 | The chain file is moved away before the backup is copied and its copy checked; a restore killed in that time (6 of 500 in the reviewer's run) leaves no chain file, and a node started then begins a new chain | True by reading, and the Go program's order too. Shown by a test that failed first (`the_chain_file_keeps_its_name_until_the_copy_is_whole`, which looks at the folder just before the move through `restore_backup_watched`). Mended in this program alone (number 122): the copy is made and held to its fingerprint first, and then the two files are moved. The time with no chain file is now the instant between two moves; it was not tried by killing the program. Left at first, and mended on Nikola's word on 11 December 2026: a node that finds no chain file, and the restore's working copy beside its place, is not started and tells its owner what lies there and what to do (`restore_cut_off` in `backup.rs`, asked by `open_chain_file`; number 139 in `PARITY.md`; test `a_node_does_not_begin_a_new_chain_where_a_restore_was_cut_off` in `start_by_hand.rs`, which failed first). A file set aside with no working copy beside it does not stop a node: a finished restore leaves one too. Left as it is: the folder is not written to the disk after the moves |
| Part 3 F-03 | A check of a file its node never closed reads from a copy, `<file>.checking-<process id>`. Ended before it removes the copy (Ctrl+C, the power), it leaves the copy, as large as the chain, and once a node has closed the file no later check clears it away. Two readings at once in one program take the one name, and the second clears away the copy the first reads | True, both shown by tests that failed first (`a_copy_left_by_a_check_that_was_ended_is_cleared_away_once_the_file_is_closed`, `two_readings_at_once_of_a_file_never_closed_each_have_a_copy_of_their_own` in `go_storage\backups.rs`; on this machine the second reading did not fail, it opened the first's copy a second time). The Go program has no such copies, its kind of file having no such state, so nothing of it is touched. Mended: every check of a file clears away the copies left of it, whether the file was closed or not, and leaves those this program reads from now (`clear_copies_left`, `COPIES_IN_USE` in `check.rs`); a second reading at once takes `-2`, `-3` and so on after the name. Left at first, and mended on Nikola's word on 11 December 2026: a node clears the copies left of its chain file away once it has opened the file (`clear_copies_left_by_checks` in `check.rs`; test `a_node_clears_away_the_copies_a_check_left_of_its_chain_file` in `start_by_hand.rs`, which failed first). Left as it is: two programs that check one unclosed file at the same moment can still take each other's copy away, and so can a node that starts while another program checks its file |
| Part 3 F-04 | The full check tells whether the file given is one of its own scratch files by making both names whole and comparing them, so a scratch file given under a second name (a hard link) is not refused, and its scratch name is cleared away. Go asks the file system (`os.SameFile`) | True, shown by a test that failed first (`the_full_check_refuses_a_scratch_file_given_under_a_second_name` in `go_storage\full_check.rs`). The file's bytes were not lost, only one of its two names. Mended to do as Go does: `same_file` in `backup.rs` asks the system what the file is (the disk and the file's number on it; on Windows through `GetFileInformationByHandle`, which Rust's own library does not ask, so `cvn-store` now names `windows-sys`, already in the lock file). The restore uses the same asking, and there the old way lost data: a backup that was the working copy `<chain file>.restoring` under a second name was emptied by the copy (`a_backup_that_is_the_working_copy_under_a_second_name_is_refused_and_left_whole`, failed first). The Unix half was written on Windows; the GitHub run builds and tests it |
| Part 4 F-03 | The file of saved keys: sixteen keys at 50,000,000 rounds each are sixteen times the Go program's longest wait; the file is read whatever its size, and a list that goes on is kept whole before it is cut to sixteen; a key saved again leaves a second entry for its address openable by the old password; a damaged file is written over on saving; `KeyFile::save` does not trim the password as the opening does; the file is written in place and with no lock | All true by reading, and all but the lock shown by six tests in `by_hand.rs` of `cvn-wallet` that failed first: `a_file_of_many_keys_keeps_the_wallet_no_busier_than_a_file_of_one_can` (a lock that counts rounds: 800,000,000 before, 50,000,000 now), `a_file_too_large_to_be_a_key_file_is_not_read`, `a_key_saved_again_leaves_no_other_entry_for_its_address`, `a_damaged_file_is_set_aside_and_not_written_over`, `a_password_is_saved_as_it_will_be_tried`, `a_write_that_fails_leaves_the_saved_keys_whole`. Go checked first (`recovery_words.go`, `wallet.go`): one key, 50,000,000 rounds at most, the file read whole and written in place, the password trimmed where it is typed and not in `saveKeyWithPassword`. No Go file is changed and no line of the menu differs. Mended as number 125 and under "More than one saved key" in `PARITY.md`. Not mended: no lock on the file, so two wallets saving in one folder at one moment leave the later write (the write itself is now whole) |
| Part 4 F-08 | On Windows `wallet_key.json` is made with the folder's permissions; Ctrl-C at a password leaves the typing hidden | Both true, and both the Go program's too (`os.WriteFile(..., 0600)` does nothing of the kind on Windows; `readSecretLine` puts the console back after the line and has no word for Ctrl-C). Mended: the terminal is put back however the reading ends, by a guard that is let go of (`PutBack` in `text.rs`; `the_terminal_is_put_back_when_the_reading_breaks` failed first). NOT mended then, and put to Nikola (both were mended afterwards: see the last row of this table): an owner-only permission on Windows, and putting the console back on Ctrl-C. Each needs calls to the system that the wallet's part of the program has none of, and the first can lock an owner out of the file (a key saved from a window run as administrator belongs to the administrators) |
| Part 2 F-04 | `miner_config.json` is read with no limit on its size, at the start and at each change; a file damaged mid-edit while the node runs empties the nodes listed, with no warning | True, and the Go program's too: `loadStaticMeshSeeds` reads the file whole with `os.ReadFile` and gives the seeds when it cannot be read. Shown by two tests in `start_by_hand.rs` of `cvn-node` that failed first: `a_settings_file_damaged_while_the_node_runs_keeps_the_nodes_listed` (the list was emptied) and `a_settings_file_is_read_for_no_more_than_its_largest_size` (three times the limit was taken in). Mended in this program alone (number 126 in `PARITY.md`); no Go file is changed. Not looked at: what a list emptied on purpose does to the connections a running node holds |
| Part 1 F-06 | On a network that names `plain_sizes_from`, a transfer with its size written `0.0` is held plain and mined at the height by a node that had it a block earlier, and refused by a node sent the same message at the height; `-0` keeps its note and is dropped at the height | True, and this program's own rule: the Go program has none (`DataSizeKB` is a number, read and written back), and no network names the height. Shown by a test in `waiting_by_hand.rs` of `cvn-node` that failed first (`two_nodes_treat_a_size_oddly_written_alike_whichever_side_of_the_height_it_came`); the older test of the rule was changed with it. Mended on Nikola's word of 10 December 2026: `admit_sound` in `waiting.rs` clears the note first and refuses after, so only a size this node cannot write plainly (`-0`, `-0.0`) is refused at the height. Number 6 in `PARITY.md` says so now. Minus nought is as before: let in below the height, dropped at it |
| Part 1 F-03 (part 2 F-03 is the same) | Two different proofs can share one name in the tables of `proofs.rs`: the published way was marked by `|published` written after the blob, and the key and the blob were run together with nothing between | True, shown by three tests in `proofs_by_hand.rs` of `cvn-node` that failed first (`an_answer_is_kept_under_its_own_key_and_its_own_blob`, which was the older test that held the Go program's way; `a_blob_that_ends_as_the_mark_does_is_not_taken_for_the_published_way`; `proofs_worked_out_ahead_under_two_keys_are_each_kept_under_their_own`). The running together is the Go program's too (`pow.go`, `proof_ahead.go`); the mark is this program's alone. Mended in this program alone (number 127): the name is the way, the key and the blob, each by itself. No block can show the difference: its key is 32 bytes and its blob 43 |
| Part 1 F-08 | `threads * PROOFS_AT_ONCE_PER_THREAD` can overflow; a name for the workers with a byte of nought in it is a fault when a thread is started; a fault in a worker ends the node | The first two true, shown by one test that failed first (`any_number_of_cores_and_any_name_for_the_workers_are_taken`: the multiplication faulted). Mended: the multiplication stops at the largest number (`saturating_mul`, in `at_once` and `work_out`), and bytes of nought are left out of the name (`with_workers_named`). No caller passes either today. The third is as it is meant to be and is left: a fault in the engine is a fault in the program, the program ends on a fault in any thread it does not know by name, and the Go program ends on one in any goroutine |
| Part 1 F-09 | `pow::checked_work_value` always makes the key's programs the Go program's way; `leaf`, `root_of` and `digest_of` of `transactions_root` do not look at what they are given | True, and no fault: nothing the node runs calls the first (the rules call `checked_work_value_at`; the tests that compare with the Go program call this one), and the three take only what this program made itself, while what a stranger sends goes through `root_from_path` and `holds`, which do look. Nothing is changed but the comments above them, which now say so |
| Part 4 F-07 | `make_notices.py` reads licence files in a crate's top folder only, so texts that lie deeper are not in `THIRD_PARTY_LICENSES.md` (ring: `third_party/fiat/LICENSE` and two under `src/polyfill/once_cell`; regex-syntax: `src/unicode_tables/LICENSE-UNICODE`; tracing-core: `src/spin/LICENSE`); the Svelte runtime and `@tauri-apps/api`, compiled into the window's screens, have no text there either | True, found again by a scan of all 367 crates over the three systems, and by building the screens with a source map: `svelte` 5.57.2 and `@tauri-apps/api` 2.13.0 are in them and no other package. Shown by a check written first, `tools/check_notices.py`, which looks for every text by itself: 5 of 670 were missing (the two other files hold texts that were there already, under other crates). Mended: `make_notices.py` looks at every depth, passes over folders that begin with a dot and the folder `vendor` of `libdbus-sys` while its feature `vendored` is off (checked: it is off on both Linux systems), and names the two npm packages with their texts kept in `tools/licences_by_hand/`; it stops if `package-lock.json` names another version. Both files were written again: 248 distinct texts, the check finds none missing. The release packages already carry both files. Not looked at again: the reviewer's notes that the window links the whole node, and that the GTK3 crates on Linux are no longer kept up |
| Part 4 F-05 | The window's Send shows back what was typed as the recipient when it is no address, so a private key pasted into that box is shown on the screen; a mistyped recovery word is shown back too | True of the recipient, and it came from Go, whose window does the same (number 129 in `PARITY.md`). Shown by a test that failed first (`what_was_typed_as_the_recipient_is_not_shown_back` in `window_answers.rs`). Mended: the window says "what was typed as the recipient" in its place (`refusal_in_words` in `window.rs`); the nine answers of the answer file that differ by it are held to exactly that by both replays (`without_the_recipient_shown_back` in `stand_ins`). The text wallet never showed it back. Left as it is: a word that is not in the list is shown back, as in Go; the answer file holds Go's sentences for it |
| Part 4 F-09 | The screen asks the node every second and a half without waiting for the last answer, so offline the askings pile up; and the private key typed in stays in its field after a refusal | The first is true: each asking took a thread and tried every node in turn. Shown by a test that failed first (`an_asking_that_comes_while_the_last_is_still_going_asks_no_node` in `wiring.rs`). Mended: of the newest block and of the balance one asking goes at a time, and one that comes meanwhile is not begun; the screen is told so, writes it to its console and keeps its figures (`OneAtATime`, `ask_if_none_is_going` in the window's `machine.rs`, `answered_if_none_is_going` in `main.rs`). The second is true too, and was mended on 10 December 2026 on Nikola's word, with F-04 and by the same test: the key is cleared when the `try` that hands it over is left, however it ended. It stays where the person said no to the question before anything was handed over |
| Part 4 F-02 | Keys, recovery words, passwords and the key made from a password are not wiped from memory after use, though `zeroize` is among the crates already | True, in Go as well (number 130). Shown by a test that did not build first (`the_bytes_of_a_key_are_held_in_what_wipes_them_when_let_go_of` in `recovery.rs` of the core's tests); that a place in memory was wiped cannot be asked of a program from inside it, so the test holds the kind of the holder and no more. Mended in part: `private_key_bytes` gives its bytes in `Zeroizing`, and so are held the text and bytes it is made from, the bits while words are told and read, the lowered words, the key PBKDF2 makes, the key as it comes out of the lock, and every line typed unseen in the text wallet. `cvn-core` and `cvn-wallet` name `zeroize` 1.9.2, which was in both lock files already (the lock files gain lines and no crate; the notices do not change), and `aes-gcm` is built with its `zeroize` part. Left as it is: the key as hex text between the wallet's parts and from the window's screen, and the number worked out of the key for its public key |
| Part 4 F-10 | `PARITY.md` still says the window tells the day a renewal was sent in UTC | True; the passage was not changed on 6 December when the window was. Reworded, with the one difference that is left (today's distance from UTC, not that of the day told) |
| Part 5 F-06 | `/tip`, `/block` and `/blocks/batch` read the chain in several pieces, so a block taken off or a rival block between two of them gives an answer of two chains | True, and the Go program reads them the same way (number 131). Shown by a test that failed first for `/tip` and `/block` (`a_page_that_tells_of_the_chain_waits_while_the_chain_is_being_changed` in `pages_by_hand.rs`: the page was answered while another held the chain still). For `/blocks/batch` that test passed before as well, since the page did wait for the newest block and only then let go; no test here makes a rival block arrive between two readings. Mended: each page holds `read_still` over all its readings. Not done: one look at the file for all of them (the review's own mend); the lock every change of the chain holds gives the same |
| Part 5 F-07 | `/audit` lags a block; after blocks are taken off `/utxos` shows coins as free whose transfers are about to wait again; neither page says which block it read | True, all three, and in Go (number 132). Shown by tests that failed first: the same waiting test for `/audit`, `/addresses` and `/utxos`; `the_transfers_of_blocks_taken_off_wait_again_before_the_chain_is_let_go_of`; `the_pages_of_coins_and_of_a_balance_say_which_block_they_read`. Mended: the three pages read under `read_still`; `roll_back_to` puts the transfers back itself, before the chain is let go of; two headers name the block. The replay of Go's answers holds the headers to the newest block and then leaves them out (`pages.rs` of the tests). `/utxos` now holds the chain still while it goes through the coins, four lists at the most at once: a block waits that long to be stored |
| Part 5 F-05 | Counting the balances again locks them for the whole count and empties them first; if the count fails every balance reads nought | True (number 133). Shown by two tests that failed first (`the_balances_counted_before_are_told_while_they_are_counted_afresh`, `a_count_begun_before_a_block_was_added_does_not_take_the_block_away`), through a new way in for a test to show coins of its own (`recount_from`). Mended as the row of number 133 says |
| Part 5 F-04 | Transfers handed in over HTTP have no limit and a bad one costs nothing; behind another program on the same machine every caller looks local | True, in Go as well (number 134). Shown by a test that failed first (`an_address_hands_in_twenty_transfers_at_once_and_then_one_a_second`). Mended in part: the allowance. Left as it is: a refused transfer costs no standing, and a node behind another program on its machine sees every caller as its own and limits none; such a node's owner must limit in that program |
| Part 2 F-05 | On Linux the node may end between the fork and `PR_SET_PDEATHSIG`; on Windows a failed `AssignProcessToJobObject` is not noticed. The report says the Go program does the same | True, and the Go program does the same (`fastminer_linux.go`, `fastminer_windows.go`). Mended in this program alone (number 128 in `PARITY.md`). Windows: shown by a test that failed first (`a_fast_miner_that_could_not_be_tied_to_the_node_is_told_of` in `go_miner\fast_miner.rs`, with a machine that says it could not tie); the hook `after_start` now gives an answer. Linux: the parent is looked at after the asking; no test, since the instant cannot be made to happen, and it was not built on this machine |
| Part 1, section 8 (14 changes no test noticed) | Fourteen changes made on purpose to the rules by height, the proof of a transaction's place, the batch reader, the proof checks and the RandomX program maker passed every test | True of all fourteen on the day (each was made again against the tests as they stood, and none was noticed). Eleven now have a test, each seen to fail with the change made and to pass with it taken out: in `cvn-core\tests\transactions_root.rs`, `a_hash_written_oddly_at_any_step_of_the_path_leads_to_no_root` (M01), `a_place_past_the_hundred_and_twenty_eighth_is_shown_by_its_path` (M02), `a_height_below_the_first_block_has_no_root_whatever_height_is_named` (M03), `the_work_of_a_block_is_done_on_the_identifier_its_root_gives` (M04); in `cvn-core\tests\rule_heights.rs`, `a_block_is_refused_for_a_size_oddly_written_wherever_in_it_the_transfer_stands` (M05), `a_block_read_from_a_reply_of_blocks_keeps_the_note_of_a_size_oddly_written` (M06), `a_block_of_another_branch_has_its_proof_checked_the_way_its_height_names` (M08); in `cvn-randomx\tests\kept_keys.rs`, `programs_made_again_the_other_way_are_the_ones_kept_for_the_key` (M10); in `cvn-node\tests\start_by_hand.rs`, `a_miner_asks_the_way_of_the_height_it_mines_at_and_not_of_the_first` (M15); in `work_server_by_hand.rs`, `what_a_miner_hands_in_is_checked_the_way_the_height_names` (M17, which today is the same line of the program as M08, reached from the work server); in `proofs_by_hand.rs`, `a_proof_with_exactly_the_work_asked_for_does_not_end_the_working_ahead` (M20). **Three have no test** (M11, M12, M13): the three turns the program maker takes only the published way (numbers 26, 44 and 45 in `PARITY.md`). No key is known that reaches any of them, and the maker takes its numbers from BLAKE2b hashes alone, so a test cannot hand it others. A way to hand it a made-up run of numbers was tried and taken out again: of 30,000 made-up runs and more, 33 made the two makers part, and none of the three changes altered what was made for any of them |
| Part 3 F-05 (5 changes no test noticed) | Five changes made on purpose to the storage passed every storage test | Four now have a test in `cvn-store\tests\go_storage\unnoticed_changes.rs`, each seen to fail with the change made: `a_block_that_spends_nothing_leaves_no_record_of_spending_under_its_height`, `a_backup_whose_snapshot_fails_leaves_no_file_half_written`, `a_chain_file_whose_block_pays_more_than_it_may_fails_the_quick_check`, `a_coin_is_not_put_back_under_a_name_too_long_to_be_one`. **The fifth has none**: a flush to the disk left out. What it loses is lost only when the machine loses power at that instant, and a test on a running machine reads back what the system still holds in memory |
| Part 4 F-11 (8 changes no test noticed) | Eight changes made on purpose to the code for several saved keys passed every test | All eight now have a test in `cvn-wallet\tests\by_hand.rs`, each seen to fail with the change made: `a_third_key_may_not_take_the_password_of_the_second`, `a_full_file_still_takes_a_new_password_for_a_key_it_holds`, `a_key_after_the_first_saved_again_takes_its_own_place`, `one_key_removed_from_three_leaves_the_other_two`, `several_keys_all_damaged_are_called_damaged_and_not_a_wrong_password`, `of_two_keys_one_password_opens_the_first_in_the_file_is_meant`, `passwords_that_are_no_text_are_told_apart_by_their_bytes`, `nothing_is_written_for_no_keys` |
| Part 4 F-08 | On Windows `write_private` asks for no owner-only access; Ctrl-C at a password prompt leaves typing hidden; (5c) the key file is not held while it is changed | True of all three, and the Go program does the same (numbers 136, 137 and 138 in `PARITY.md`). The review's note that the console is put back only after the line is read was out of date: it was put back however the reading ended (`PutBack` in `text.rs`), but nothing runs at Ctrl-C. Each shown by a test that failed first. Access: `on_windows_the_key_file_may_be_opened_by_its_owner_alone` in `by_hand.rs` of `cvn-wallet` (the file had what its folder hands down: the system, the administrators and the user). Held: `a_key_is_not_saved_while_another_program_is_changing_the_key_file` and `keys_saved_by_several_at_once_are_all_kept` (five of eight savers failed and keys were lost). Ctrl-C: `ctrl_c_at_a_password_prompt_leaves_the_console_showing_what_is_typed` in `machine.rs` of `cvn-miner`, which starts itself again in a hidden console of its own, hides the typing and sends itself Ctrl-C (it found the typing hidden). Mended as the three rows say. `cvn-wallet` now asks Windows itself, through `windows-sys`, which the workspace already had. Not tested: the Linux half of Ctrl-C |

Not a finding of the review, but an answer in its second part: when two
blocks are found on one parent, the node that holds the winner dropped the
loser sent to it and sent nothing back, and a block is passed on only
once, so a node on the losing block heard no more until the next block
(seen on the development network on 6 December 2026: 50 seconds on the
losing block). On Nikola's word of 11 December 2026 this is mended in both
programs alike: whoever sent the loser is sent the winner, down the
connections open with that address and nowhere else, once for one winner
(`Relay::winner_back_to`, `Mesh::send_winner_back`, and the call in
`place_wire_block` of `arrivals.rs`; Go: `sendWinnerBack`). Tests that
did not build first: `the_winner_goes_back_down_the_lines_of_whoever_sent_the_loser_and_once`
in `relay_at_the_limits.rs` of `cvn-net` and
`the_winner_is_sent_back_to_whoever_sent_the_block_that_lost_to_it` in
`arrivals_by_hand.rs` of `cvn-node`. Not tried: two real nodes on a
network, one of each program. A node that sent its block and hung up, or
one started again on a losing block that sends nothing, is still told by
the next block and no sooner.

Also on that day, in the Go program alone, on his word: its check of a
chain file refuses one that is shorter than its database says or is not
whole pages, before the database opens it (`chainFileHasItsEnd`). The
review's third part had cut a copy to half its length, at which the Go
check ended in a fault, and taken a hundred bytes off another, which the
Go check passed; the Rust program refused both already.

## How a release is built, so that it can be built again

Not a port: the Go program's releases are not built this way. Done on
12 December 2026 for release candidate 15, on Nikola's word ("rebuildable
and checked releases").

- **One compiler.** `rust-toolchain.toml` names Rust 1.100.1, and both
  workflows install the compiler that file names and stop if `rustc` says
  another. Until then a workflow took whatever `stable` was that day.
- **One script.** `tools/build_release.py` builds the programs of a
  release, and the release workflow builds them with nothing else. It
  replaces the folder of the sources and cargo's own folder by fixed names
  (`--remap-path-prefix`), tells the C compiler the same (`/pathmap` with
  `/experimental:deterministic` for Microsoft's, `-ffile-prefix-map`
  otherwise), has Microsoft's linker leave its date out (`/Brepro`), and
  uses no flags of the builder's own.
- **Built twice.** With `--check` the node is built a second time from a
  copy of the sources in a folder of another name, and the two files must
  be the same. The release workflow does it for every package, and the
  tests workflow on every push, on Windows and on Linux.
- **What was seen on the project's machine** (Windows 11, 12 December):
  `cvn_miner.exe` the same from `E:\cvn_rust` and from a folder under
  `Temp`, each time it was tried, with neither folder's name in the file.
- **The wallet in a window was the same only in a folder of the same
  full name, and release candidate 15 was cut that way.** Built in two
  folders it differed in 3.8 million bytes, with the same text in both.
  The cause, found by comparing every library of the two builds: the
  window was a package apart, with a workspace and a lock file of its
  own, and `cvn-core`, `cvn-wallet`, `cvn-node` and `cvn-pool` reached it
  from outside its own folder; cargo marks what it builds from such a
  crate with a figure worked out from the crate's full folder name (the
  folders under `target\release\build` had other names in the two
  builds for exactly these four and for the window's own program), and
  every name the linker orders by follows from that. No flag changes it.
  In release candidate 15 its second build was therefore made in the
  same folder, which showed only that nothing in it depends on the time
  or on chance.
- **The window joined the node's workspace on 12 December 2026**, after
  release candidate 15, on Nikola's word ("Yes, make the change"), who
  had decided against it on 5 December when the window was written. A
  trial in scratch copies came first and showed what was hoped. What was
  done:
  - `wallet-window/src-tauri` is a member, and is not among the
    `default-members`: a command that names no package runs over the
    eight crates of the node, as before, and the window is named
    (`-p cvn-wallet-window`). Tauri is not built on Linux here.
  - One `Cargo.lock`. It holds exactly the crates the two files held, at
    the versions they held them: 484 entries, the union of 151 and 481,
    none added, none dropped, none moved (cargo chose eleven of the
    window's afresh at first, and each was set back by name). The
    window's own lock file is gone.
  - The window is still stripped (`[profile.release.package.cvn-wallet-window]`
    in the workspace's `Cargo.toml`; a profile in a member is not read).
    In a build for trying, its own code is now lightly optimised, as the
    node's is, where it was not optimised at all.
  - Its program is left in `target\release`, beside the node's.
    `LaunchWallet.bat`, the release workflow and the guides follow.
  - `build_release.py` builds both programs in two folders, by two
    commands. Built by one command the node comes out another file,
    because the features of the crates both use are then counted
    together; that was seen in the trial (`84bf0b0c...` where the node by
    itself is `ff99a4cd...`).
  - **Seen on the project's machine:** `cvn_miner.exe` is byte for byte
    the file it was before the join (`ff99a4cd...`), from both folders;
    `cvn_wallet.exe` is the same file from both folders.
  - The notices are written from the one lock file. cargo answers for
    the workspace at once, with the features of both programs counted
    together, so the node's list names five crates more than it did
    (`serde`, `serde_derive`, and three of `windows-sys` 0.52). The first
    two are the window's alone; the list says so. Working each program's
    crates out with `cargo tree` was tried and dropped: it named too
    few, and two licence texts went missing. No text was lost: 248
    distinct texts as before, and `check_notices.py` finds all 676
    licence files in them.
  - The workflows and the gate run the node's lints and tests without
    `--workspace`, and the window's by name, on Windows.
  - The window's test that compared its lock file with the node's
    (`the_window_is_built_from_the_crates_the_node_was_tried_with` in
    `machine.rs`) had nothing left to compare and failed for want of the
    file. It now holds that the window has no lock file and no workspace
    of its own, is a member, and is named in the one lock file with the
    node's library.
- **Found on the way, and mended:**
  - The window's `Cargo.lock` had been stale since the pool's first step
    (`3cec471`): `cvn-node` had gained `cvn-pool` and the lock file did
    not know it. `cargo build --locked` there failed, so a tag pushed on
    that day would have published no Windows package. Nothing tested the
    window on a push. The lock file is brought up to date (one package
    added, nothing else changed), and the tests workflow now tests the
    window on Windows, held to its lock file.
  - The objects of the C in `ring` held the full name of the folder they
    were compiled in. It did not reach the program, whose file was the
    same with and without it, but it is left out now.
- **Two machines, tried on 12 December 2026 with release candidate 15.**
  GitHub's `cvn_miner.exe` (`66eb8315...`) was not the file built on the
  project's machine from the same tag (`ff99a4cd...`), from the working
  copy or from a fresh clone with `core.autocrlf=false`. The two were
  compared byte by byte: the same size, 446 bytes differing, none in the
  code (`.text` is the same in both). What differed: the place of each
  imported system call in its list (the "hint" beside names such as
  `GetLastError`, two less in one file than in the other), one line of
  the record the linker keeps of its tools (the build of the import
  libraries, 33145 against 35222), and the figures `/Brepro` works out
  from the rest. All of it follows from the Windows SDK whose libraries
  the program is linked with: the linker takes the newest a machine has,
  10.0.28000.0 here and 10.0.26100.0 on GitHub's machine. Linked here
  with 10.0.26100.0, the file is `66eb8315...`, GitHub's, sum for sum;
  with 10.0.22621.0 it is a third file.
  - So the script pins the SDK (`WINDOWS_SDK`, 10.0.26100.0): it hands
    the linker that SDK's two folders ahead of its own, stops if the SDK
    is not installed, and with `--any-sdk` leaves the machine's own.
    With it, the node built from `main` here is `66eb8315...` in both
    folders, and the window the same file in both.
  - If GitHub's machines drop that SDK, the build stops there and says
    so, and the pin is changed on purpose, as the compiler's is.
- **Not shown:** that a second Linux machine gives GitHub's file; none
  was tried, and the distribution's linker and libraries are not pinned.
  On Windows the linker's own version is not pinned (it happened to be
  the same on both machines, 14.52). The window's file of release
  candidate 15 was not compared: it followed its folder then. The folder
  GitHub's Windows machine has the sources in was not read from a run.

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

- **The engine is slow.** About a quarter of a second for a hash alone on
  this machine, and about 120 thousandths each for four worked out side by
  side (follow-up 2), against about 40 for the Go engine with its machine
  code. That is enough to follow a chain with a block every 45 seconds. A
  long chain downloads in hours on a machine with many cores, and slowly
  on one with few. Making it as fast as the Go engine is a piece of work
  of its own.
- **One oddity of the Go engine is shown by no test** (number 26 in
  `PARITY.md`: a program is never stopped at 512 instructions). The Rust
  engine was written to do the same, by reading. Among four million keys no
  program was longer than 494. (Behind a height, the Rust program now ends a
  program at 512 as published RandomX does; no test shows that either.)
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
- **Nothing in the storage tests happens at once.** The Go program takes
  a lock around a rollback and writes a block in one database step. The
  chain a node keeps (`cvn-node`) now has that lock, and its tests do run
  a pass while a block arrives, at four moments chosen by the test. No
  test runs many threads against it at random.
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

- **The loops of a running node are started in tests but most are not
  watched.** What each does in one round is tested where it could be
  reached: the window's round and its beat, the key made ready ahead,
  the allowances forgotten, the clean-up of the mesh's tables, the files
  of standing. That the ten-minute clean-up, the lag watchdog, the
  privacy watch and the router's loop are called at all, and how often,
  no test holds: taking the call out of the loop fails nothing.
- **`cvn_miner` has not been run as a node** against the development
  network or beside a Go node. Its only run as the program itself is
  `--show-genesis`. Everything else was run through `start` in tests,
  with stand-ins for the screen, the clock, the engine and the internet.
- **That a fault ends the program** is held by a test of the rule (which
  thread's fault ends it) and not by a program that was made to fail.
- **`machine.rs` was run on Windows only.** Its Linux lines (the count
  of processors by `sched_getaffinity`, the character device by `fstat`)
  were compiled for no machine here. (Since 11 December 2026 GitHub's
  x86-64 Ubuntu machine builds them and runs the tests on every push;
  see "Linux, since 11 December 2026" under "Made faster".)
- **A port on every address was tried on one machine**, Windows with
  IPv6. A machine without IPv6 takes the other branch of `listen_on`,
  which no test here reaches.

- **Several of the odd things mended on 5 December 2026 were not tried in
  their real setting.** Number 102 was not run on a real Windows console,
  number 106 not at a real terminal or in a Git Bash window (where the
  window is now drawn, and the screen is cleared with `cmd /c cls`, which
  may clear nothing there), and number 108 not inside a container with a
  processor-time limit. Number 84 was not tried against real mining
  software: XMRig's source was not read, and `MINING_SOFTWARE.md` and the Go
  test miner both log in first. Numbers 42 and 43 were not tried against a
  real router, since every router in the tests is a pretend one on this
  machine; and with a VPN as the default route the router is no longer
  believed, where the Go program believed it. The lookup of a name itself
  (`numbers_of_a_name`, number 37) is tried for `localhost` only: no test
  asks a name server.
- **Some of those mends have no test that fails without them.** Number 68
  and number 93 cannot be seen from outside; the second half of number 92
  reaches the same outcome as before; a key remade for the other maker
  that is not kept in place of the old one changes no hash; the question
  number 42 asks the system, which machine is its default gateway, has no
  test of its own; and the test engines that wrap a real
  `Verifier` do not hand on `hash_published`. Number 87 relies on the store
  calling back on the storing thread, as `joined.rs` does. Four replays
  were loosened beyond one case and rest on a test worked out by hand: the
  wrapping counts of room (`wire.rs`, steps 2 to 7), four steps on a
  connection the Rust work server hung up on (`work_server.rs`), 46 of the
  100 fills of `waiting.rs`, which are held to an ordering rule and three
  totals from a script that is not in the tree, and the owner's lines at
  the step of number 90 in `arrivals.rs`, which are sorted before they are
  compared.
- **Numbers 26, 44 and 45 are shown by no test.** `Maker::Published` is
  written from published RandomX's source, and by a reviewer's reading it
  matches. No key is known that reaches any of the three, so no hash tests
  them. Only numbers 25 and the divisor of nought stand on published
  hashes.
- **Of the text wallet.** No transfer of the Rust wallet's was handed to
  a real node: that a node takes one rests on the rules' own check of
  each transfer the scripts build. No test types at a real terminal, so
  that the terminal hides what is typed is read from the code; the tests
  hold that the wallet asks for it. The Go menu tool writes down no
  headers of a request and no mode of a file. The replay writes some of
  its starting notes of renewals with the Rust wallet's own writer, and
  reads the files left with the Rust wallet's own readers, comparing a
  saved key by its fields and a settings file by its meaning. That the
  file of a saved key and the file of notes are written for their owner
  alone is checked nowhere, since the tests run on Windows. A SOCKS proxy
  and a proxy reached over TLS are left to the web library, and no test
  asks through one. And the wallet was read by one reviewer, before the
  mends its reading led to; those mends were not read again by another.
- **Of the wallet in a window.** What the screen does with an answer
  (which box it shows, that it asks before a gift is sent, that a key is
  cleared from its field) is tried by no test, in either program: the
  tests begin where the screen's calls arrive. The screen is the Go
  program's file but for one line, and that is what it rests on. That
  the built screen in `dist` is the one built from `src` rests on the
  sums `npm run build` notes; that Vite built it faithfully is checked
  by nothing but building it twice. The program's own start (`main`) is
  run by no test: that it ends with 1 and opens no window when the
  network is refused, and what the screen is told when a call fails
  inside the program, are read from the code. A build for trying
  (`cargo build` without `--release`) is a working wallet with the web
  view's tools open to whoever sits at the machine; a release build
  has none. The program was built and started on Windows 11 alone. On Linux and macOS Tauri draws with
  another web view, and neither was built. No transfer was sent from the
  window to a real node. And the 309 crates the window brings were not
  read by anybody here: they are Tauri's and the web view's, and they
  run in the program that is handed a private key.

## Whether another kind of signature can be added later

Nikola asked on 6 December 2026 whether CVN could be moved to signatures
that a quantum computer cannot break after the mainnet is running, or
whether that must be done before the testnet. The formats were read for
it the same day, in this port, which is held to the Go program's answers.
Nothing was changed.

The answer: it can be done later, by a rule switched on at a height.
Nothing in the formats needs changing before the testnet. One thing about
the wallet is worth deciding before the mainnet (follow-up 30).

**What is at risk.** Only the signature on a transfer: ECDSA on the P-256
curve (`signature.rs` in `cvn-core`). A quantum computer that is large
enough works a private key out from a public key. The proof of work, a
block's identifier, a transfer's identifier, an address and the root of a
block's transactions are hashes, which such a machine weakens and does
not break.

**What leaves room.**

- **A transfer states a version, and its sender signs it** (`signing_body`
  in `transfer.rs`). Only version 1 is taken (`check_transfer_format`).
  Another kind of key and signature would be version 2, taken from a
  height a network names, in the way of the three rules under "Changed on
  purpose".
- **An address does not say what kind of key is behind it.** It is `CVN_`,
  20 bytes of the SHA-256 hash of the public key as it is written, and a
  checksum (`address.rs`). `address_of_public_key` hashes a text of any
  length from 128 characters up. A key of another kind has an address of
  the same form, so the address format, the addresses people have saved
  and what an exchange keeps need not change.
- **A public key is not on the chain until its address first spends.** A
  reward carries a marker where a key would be (`check_reward_format`).
  Coins on an address that has never spent are behind the hash.
- **A transfer has one signature for all the coins it spends**, up to
  200 of them; the signature field of each coin must be empty. A larger
  signature is paid for once in a transfer and not once for each coin.
- **The recovery words can stay.** The 24 words are the private key
  itself, written another way (`recovery.rs`). What a second key is made
  from can be worked out from the same 32 bytes by a hash with a mark of
  its own, so one set of words would bring back both keys.
- **Every owner who still has a key makes a transfer at least once in
  seven years**, to renew coins before the sweep. That is a moment at
  which a wallet could move them to a key of the new kind.

**What is in the way.**

- **The wallet has one key and uses its address for everything.** The
  change of a transfer goes back to the sender (`build_signed_transfer`
  in `wallet.rs`), a renewal pays the address it came from
  (`build_transfer_to_self`), and a miner mines to one address. After an
  address's first transfer or renewal its public key is on the chain,
  and with it every coin that address holds then or later. This is what
  would matter if such a machine came before the coins were moved.
- **The size of a block.** A block may be 300,000 bytes
  (`max_block_bytes`), counted from the format's own text, in which a
  key and a signature are written in hex, two characters for a byte. The
  figures below are for a transfer of one coin to one address with
  change. They are worked out by arithmetic from the format and are not
  measured.

  | Kind of signature | Public key | Signature | Such a transfer | In a block |
  |---|---|---|---|---|
  | ECDSA on P-256, as now | 64 bytes | 64 bytes | about 680 bytes | about 440 |
  | FN-DSA-512 (Falcon) | 897 bytes | 666 bytes | about 3,550 bytes | about 84 |
  | ML-DSA-44 | 1,312 bytes | 2,420 bytes | about 7,900 bytes | about 38 |
  | SLH-DSA-128s | 32 bytes | 7,856 bytes | about 16,200 bytes | about 18 |

  So the limit of a block, or the way a key and a signature are written,
  would change with version 2.
- **Lengths the rules fix.** A public key is exactly 128 hex digits, and
  a signature is two numbers of 64 and no longer than 300 characters
  (`check_transfer_format`, `check_transfer_standalone`). Version 2
  would state its own.
- **The hash in an address is 20 bytes.** That is enough where one owner
  makes the key. Newer designs use 32. It is no reason to change the
  address now.
- **Coins that never move.** The sweep does not clear them away: a coin
  whose key is lost still holds 80% after 7 years and about a third
  after 35 (section 5 of the white paper), on a key of the old kind all
  that time. After version 2 the chain would one day have to choose:
  refuse version 1 from a height, so that coins not moved by then can
  never be spent and go to the vault a fifth at a time, or leave them to
  whoever can break their keys. An address does not tell the kind of
  key, so the rule could only be "version 1 is refused from this
  height". Bitcoin is arguing over the same choice.

**The standards when this was written.** ML-DSA (FIPS 204) and SLH-DSA
(FIPS 205) were published in August 2024. FN-DSA (Falcon, FIPS 206), the
smallest of the three, was still a draft when it was looked up on 6
December 2026.

**What follows from it.**

- Before the testnet: nothing in the rules.
- Before the mainnet, for Nikola to decide: whether the wallet sends
  change and renewals to an address not used before (follow-up 30).
- Later, by a rule change of the kind `UPGRADES.md` describes: version 2
  transfers with the new kind of key and signature, a limit of a block
  to go with them, and a height from which version 1 is refused.

Not done: no kind of signature is chosen, no code is written, the sizes
are not measured, the Go files were not read again for this (the port's
tests hold it to the Go program's answers), and nobody outside has read
it.

## Odd things kept

They are listed in `PARITY.md` under "Odd things the Go program does", with
the standing of each since 5 December 2026: most are mended in the Rust
program. One more turned up while reading the Go code and is kept: a reward transaction
whose fee field holds something that is not a number passes the check of its
shape, because an amount that cannot be read counts as nought there. No
answer file tries it yet.

## Follow-ups

In the order they are meant to be done.

1. Networking between nodes, begun on 3 December 2026 with the router (see
   "Networking" for the pieces and their order). A message on the wire,
   what a node remembers of addresses, how a block and a transfer travel,
   and private and public nodes with the connections a node keeps,
   catching up
   with the network and the transfers a node keeps waiting are done.
   The things storage left for the node came with the last two: telling
   the owner of a damaged file and waiting before trying again, the pass
   that compares chains, and the transfers of removed blocks going back
   to waiting. What a node answers over HTTP is done too, and so is where
   Bitcoin's headers come from, with the wait for the block a network
   starts from. Still to come: the node that joins the pieces.
   Backups and the full check of a chain file (`backup.go`,
   `backup_replay.go`) are done too (see "Backups of the chain").
2. Make the RandomX engine fast enough to download a long chain. Partly
   done on 6 December 2026; the rest is still open.
   What was done: the engine works out several hashes side by side
   (`Cache::hash_each`, eight at most), and the keeper of proofs
   (`proofs.rs` of `cvn-node`) hands each core its four proofs together
   and not one after another. Nearly all of a hash's time went on the
   16,384 items of the dataset it reads, and nearly all of an item's time
   on finding out, instruction by instruction, what each of its eight
   small programs does next. Side by side, each instruction is looked at
   once and done for every hash, so that cost is shared. A program is
   also made ready when its key's memory is made (`Step` in
   `superscalar.rs`), not read afresh on every run. No answer changes:
   each hash is what the engine gives for it alone, and nothing new is
   asked of the processor (still no `unsafe` code, no machine code
   written as it goes).
   Measured on Nikola's machine (32 cores as the system counts them, with
   no miner running; 32 together do less than 32 times what one does,
   since the cores come in pairs that share a processor core and all of
   them share the memory), three rounds, the build of commit `52c5e81`
   against the new one, turn about (`cargo run --release -p cvn-randomx
   --example speed`):

   | | Before | After |
   |---|---|---|
   | One hash alone | 235 to 266 ms | 257 to 282 ms (no gain) |
   | One hash, eight side by side | (not possible) | 96 to 101 ms |
   | One hash, four side by side, as a node hands them over | (not possible) | 112 to 128 ms |
   | 32 cores together, as a node catching up | 79 to 83 hashes a second | 139 to 149 hashes a second |

   Each core was given inputs of its own, and one hash was worked out
   before the timing began. So a node catching up works proofs out about
   1.8 times as fast on this machine as it did, and on one core about 2.2
   times (four side by side). The full check of a chain file does other
   work beside the proofs, so it gains somewhat less than that; it has
   not been timed again. The memory for a key is made as before (430 to
   620 ms).
   A group too short to give every core its four is spread over the
   cores first (five proofs on four cores are one each, not four on one
   core): four side by side take one core longer than one alone.
   One thing was tried and taken out: finding what rounding left out of a
   product with whole numbers and not with `mul_add`. It gave no gain
   (279 ms a hash either way), so `float.rs` is as it was.
   What is still open: the Go program's full check takes about 24 ms a
   block on one core, proof and all (10,590 blocks in 4 minutes 17
   seconds), and the Rust engine takes about 100 ms for the proof alone
   at best. A hash alone (a
   new block at the head of the chain) is as slow as before, which does
   not matter there. Closing the rest of the gap without machine code
   means making an item's programs cheaper again (steps of one kind run
   in a row, so the processor guesses the next one right), and the same
   for the main program's 2,048 runs; with the Go engine's way (machine
   code, the processor's AES and rounding switch) it means `unsafe` code,
   which is Nikola's to decide.
   How it was checked: 22 new tests (11 of the engine in
   `tests\side_by_side.rs` of `cvn-randomx`, 5 of the rule's default in
   `tests\rule_heights.rs` of `cvn-core`, 6 of the keeper of proofs in
   `tests\proofs_by_hand.rs` of `cvn-node`), each holding the hashes
   worked out together to the hashes worked out alone. The code was then
   broken on purpose 27 ways, one at a time. 24 were caught at once. Two
   were not, and each showed a weak test, since mended: the maker asked
   for not being the one used (nearly every key gives the same programs
   either way, so the test now uses the key number 25 in `PARITY.md`
   names), and three hashes spread over four proofs (the test's last
   proof was asked for alone and hid it; it now has five proofs). Both
   are caught now. One cannot be caught: an instruction that does
   nothing kept as a subtraction, since no program the engine makes
   holds such an instruction. The whole gate then passed: format and
   lints clean, 1,362 tests passed, none failed, 4 ignored, and the
   first block as the Go program prints it, byte for byte.
   Read by four reviewers (Rust, the code at large, security, and faults
   that pass without a word), each once. Two set the new code beside the
   code it replaced, line by line, and found no hash that could differ;
   the security reviewer found nothing a peer can use, and noted that a
   core working proofs out now holds four scratchpads (8 MiB) where it
   held one. What they found and what was done:
   - An engine that gave more hashes than it was asked for was believed.
     Mended: an answer of any other length than asked for is no answer.
   - A short group was given to few cores, four each, and so took longer
     than before the change. Mended, as said above.
   - Nothing tested the two places in the program that hand several
     hashes on (the miner's engine and the node's shared engine), nor
     the keeper of proofs over the real engine. Mended: a test of each,
     and the Go test of proofs on several cores now goes side by side.
   - The measuring program gave every core the same inputs, had no
     warm-up, and did not time four side by side. Mended, and every
     figure above was taken again afterwards.
   - Two comments said more than the code does. Mended.
   - Left as they are: the first proof of a group is still worked out
     alone before the cores join in (it makes the key's memory once);
     the node hands a core four and the engine would take eight (four
     is the Go program's number, and how many blocks are asked for
     ahead hangs on it); and a program keeps its instructions beside
     the steps made of them.
   After the mends: 25 new tests in all, and 31 faults, of which 29 are
   caught and two cannot be (the one above, and too few hashes spread
   over the proofs, which the check of an answer's length now stands in
   front of). The whole gate passed again: format and lints clean, 1,365
   tests passed, none failed, 4 ignored, and the first block as the Go
   program prints it, byte for byte.
3. Number 25 in `PARITY.md` is settled as far as the reference program
   goes: a reviewer ran it, and it differs from the Go program for such a
   key. What is left is Nikola's to decide, and is about the Go program:
   whether to leave it (miners using published mining software would find
   nothing for a day, about once in 530,000 keys), or to bring the Go
   engine into line with published RandomX, which is a change of rule.
   Since 5 December 2026 the Rust program has the published way behind a
   height (follow-up 21).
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
   are written as numbers and are not touched by it. Mended in the Rust
   program on 5 December 2026.

9. Two things a reviewer saw in the Go program, which change no hash:
   after a hash made with machine code the Go engine leaves the processor
   thread set to take the tiniest numbers for nought; and a divisor of
   nought, about one key in 17 million, stops the Go program dead.

10. Settled on 6 December 2026, with the text wallet, and kept as it is.
    It was, from review R1: when the wallet is ported, settle the order
    in which a wallet lists coins of equal amount, which the two programs
    may sort differently. What was found: the order is the node's, not
    the wallet's (`ListSpendableCoins` in `tx_rules.go`, `sort_spendable`
    in `wallet.rs`), and a wallet takes a node's list as it comes. Both
    programs put the larger coin first and, of two of one amount, the one
    whose transfer's name comes first. Only two coins of one amount from
    one transfer are left to the sort itself. Go's sort there
    (`sort.Slice`) keeps the order they were read in for a list of up to
    twelve coins and promises nothing for a longer one; the Rust sort
    keeps it always. So in a list of more than twelve coins, two outputs
    of one transfer that pay one address the same amount may stand the
    other way round in the two programs. A wallet then names the two
    coins in another order in a transfer that spends them, which gives
    the transfer another name and changes nothing else: the same coins
    are spent for the same sum. It is no rule of the chain. To make the
    two the same, the Go program would have to name the output's number
    as the last thing compared, which is a change to the Go program.

12. Done on 4 December 2026, on his word "please build, go ahead":
    `rustls`, with the system's own list of authorities. It was: for
    Nikola to decide which TLS library the Rust node asks block
    explorers with. Every explorer the program names is `https://`, and
    the Go program uses Go's own library, which Rust has no like of. The
    choices are `rustls` (written in Rust, brings about thirty crates,
    and needs either its own list of certificate authorities or the
    system's) and the system's own library through `native-tls`
    (Schannel on Windows, OpenSSL on Linux). `ureq`, which `cvn-net`
    already uses, takes either with one line in `Cargo.toml`. Nothing
    else in the port needs TLS so far.

17. Done with the start of a node (see "The start of a node: what was
    ported"). It was: for whoever writes the start of a node (`main.go`),
    from the review
    of the join: begin the count of how long the seeds have been quiet
    again just before the first question goes out
    (`countSeedSilenceFromNow`); read the files of refusals and of good
    records; note the router's outside address as the node's own; read
    the list in the settings file again when it changes and hand it to
    `set_owner_lists`, each entry trimmed; and give the keeper the
    machine's own clock, since a pass compares its moments with the
    mesh's.

16. Done on 4 December 2026, on his word "go ahead with socket2". It
    was: for Nikola to decide whether `cvn-net` may take in the crate
    `socket2`, so that a node's calls leave from the address it was given
    to live at, as the Go program's do. Rust's own library cannot say
    where a connection leaves from. No published network names such an
    address; it is for several nodes on one machine, each at a loopback
    address of its own, which is how the Go program's tests of several
    nodes run, and how a Go node and a Rust node could be tried against
    each other on one machine. Without it every Rust node's calls are
    seen to come from 127.0.0.1, so such nodes cannot tell each other
    apart by address, and at most two can call one node.

15. Done with the join: the node's `Others::block_stored` calls
    `Arrivals::block_stored`, and a test of two nodes holds that a block
    one stores reaches the other.

14. Done on 4 December 2026, on his word "please build, go ahead". It
    was: for Nikola to decide whether the Rust wallet may take in the crates
    `pbkdf2` and `aes-gcm` (RustCrypto, the family `p256` and `sha2`
    come from) to lock and open a saved key. Without them a Rust wallet
    cannot open `wallet_key.json` as the Go wallet writes it.

13. Done on 4 December 2026, on his word "please build, go ahead":
    mended in the Rust program (see "Changed on purpose"). It was: for
    Nikola to decide where it is mended: a node that gets Bitcoin's
    headers from explorers alone can be left on a replaced block for
    good (number 78 in `PARITY.md`). The Rust code does the same, as
    the port requires.

18. For Nikola to decide: whether the Rust program may take in a crate
    that says how far the machine's time is from UTC and how many lines
    the terminal has (`time` or `chrono` for the first; `terminal_size`
    for the second). Without them the window shows UTC and a list of
    twelve lines. Rust's own library gives neither. Decided on
    6 December 2026 (number 31): no crate more for the node, which
    keeps UTC and twelve lines; the wallet in a window tells the day of
    a renewal by the machine's time.

19. Done in part on 5 December 2026 (see "A real run on the development
    network" and "Backups of the chain: how it was checked"): `cvn_miner`
    was run on devnet as a node that does not mine, in a folder of its
    own, and made, checked and put back a backup there. Still to do, and
    each needs Nikola's word and a moment when devnet is being mined: a
    block arriving live and passed on, a rival block, a transfer handed
    in, another node calling this one, a miner at the work server, and a
    block mined by the Rust program offered to a Go node.

    The last of these, and a block arriving live, were done on
    6 December 2026 with Nikola's word: `cvn_miner` (built before the
    speed test was ported) ran for 35 minutes as a private node with its
    built-in miner, in a folder of its own, against the six seeds. It
    took blocks 10591 to 10610 of the development network, twenty in
    all and every block of that time, since the low difficulty there
    lets 16 threads of the slow engine outrun the pool. Each was taken
    by the Go seeds: at the end the Rust node and a Go seed gave the
    same height (10610), the same block hash and the same total work,
    and earlier at height 10602 eight hosts gave the same answer. The
    node was then stopped.

    A transfer handed in and a rival block were done later the same
    day, with Nikola's word, at commit 3697405. Two nodes cannot run on
    one machine at once, since the ports are fixed, so two folders (A
    and B) were used one after the other.

    A transfer handed in. A wallet was made with `--generate-wallet`
    and node A mined block 10611 to its address. The text wallet
    (`--wallet`, with what is typed handed in from a file) then sent
    1.5 CVN with a fee of 0.001 from that reward to another address,
    and the node took it. Node A mined block 10612 with the transfer in
    it; the reward of that block was 50.001. The Rust node and two Go
    seeds then gave the same block and the same coins for both
    addresses: 1.5 at the address paid, and 48.499 of change. Not
    tried: a transfer that waits on a Go node and is mined by a Go
    node, since nothing but this node mined in that time.

    A rival block. Both folders held the chain to block 10612. Node B,
    with a seed address that leads nowhere and no list of other nodes,
    mined a block 10613 of its own (`5442afd6...`) and was stopped; it
    had no connection but to itself. Node A, on the network, mined
    block 10613 (`809f78e5...`), which the six seeds took, and was
    stopped. The two blocks have the same work, and B's has the lower
    identifier, so by the rule of rivals B's wins. What followed:
    - Node B was joined to the network, not mining. It kept its block,
      and within 12 seconds the six Go seeds and the pool's node had
      put B's block in the place of A's.
    - Node A, which held the losing block, was then run on the network
      for 50 seconds, not mining. It stayed on its own block: it called
      the seeds, and nothing sent it the winning one. Whether a Go
      node in its place is sent the block was not looked into.
    - Node A was then let mine. It mined block 10614 on its own losing
      block, so its branch had more work, and the six Go seeds went
      over to it at once: each gave `809f78e5...` again at 10613 and
      A's block at 10614. The pool's node followed within about a
      minute.
    - Node B, holding the block now replaced, was started. It said
      "Switching to the branch ... above block #10612: it proves more
      work than our 1 block(s) there", and was at block 10614 with the
      seeds two seconds later. The reward of its own block was gone
      from its coins and the transfer of block 10612 was still there.
    So a Go node replaces a block by the rule of rivals and by more
    work when the blocks come from a Rust node, and a Rust node
    replaces a block of its own by more work when it comes back. Not
    tried: a Rust node that is running when the rival or the longer
    branch arrives, and a branch of more than one block.

    Another node calling this one was done the same day, on Nikola's
    word "Public for a few minutes". Node A was started with `--public
    --no-mining` and without `CVN_DISABLE_UPNP`, so for the first time
    the Rust program asked a real router to open its ports. The router
    did: the node said "Router mapped ports 28080-28081 to this machine
    automatically", with the machine's outside address, one second
    after it began to listen. Within 40 seconds seven nodes had called
    it on port 28080 and held their connections: the six Go seeds and
    the pool's node. They were still connected, all seven, when the
    node was stopped after 3 minutes and 20 seconds, and the node said
    nothing against any of them. It stayed at block 10614 with the
    seeds. The node says no line of its own when another node calls
    it; the callers were counted from the machine's list of
    connections. The program has no step of its own for stopping, so
    the router's opening was left to run out: it is asked for an hour
    at a time. It did not run out. Five and a half hours after the last
    public node of the day was stopped, the router still listed ports
    28080 and 28081 as passed to this machine, each with a full hour
    left: this router does not count the hour down. Neither program
    asks a router to close what it opened (see "After the change-over",
    14).

    Looked at again on 12 December 2026: Nikola had made two forwards
    by hand in the router, for ports 18080 and 18081, the CVN
    Testnet's. There was none for 28080 or 28081, so the forwards made
    by hand are not why those two stayed open, and number 14 stands.
    He removed the two for the CVN Testnet's ports that day.

    Not tried: a block or a transfer that reaches the node only over a
    connection another node opened (nothing was mined in those
    minutes, and the node has connections of its own to the same
    seeds), a caller that is not a seed, and a caller that misbehaves.
    Which of the three ways the router answered by (UPnP, PCP or
    NAT-PMP) the node does not say.

    A miner at the work server was done the same day, with Nikola's word
    and not on the development network: a Rust node (commit 2e51bc7) was
    started alone on a chain of its own (the development network's rules
    from another Bitcoin height, a seed address that leads nowhere), and
    the CVN edition of XMRig (6.26.0, four threads, about 2,630 hashes a
    second, its processor tuning switched off) was pointed at
    127.0.0.1:28083 with `-a rx/0`, logging in as an address with a rig
    name after a dot. The node took the login, said the built-in miner
    was paused, and handed out work; XMRig made its dataset from the key
    it was given and found blocks. In a first run of 200 seconds the
    chain went from block 0 to block 43. In a second run of 90 seconds,
    with XMRig's own log kept, 4 blocks were accepted and none refused
    (heights 44 to 47), each checked by the node's own slow engine in
    about a third of a second, and the difficulty in each new job moved
    as the chain's did. When XMRig left, the node said so and the
    built-in miner took over. So the hashes of the CVN edition of XMRig
    and of the Rust engine agree on the keys of that chain. Not tried:
    more than one miner at once, a miner on another machine, a run of
    hours, and what number 84 in `PARITY.md` describes.

20. A test that watches the loops of a running node being called (the
    ten-minute clean-up, the lag watchdog, the privacy watch, the
    router): it needs the waits between rounds to be handed in, as the
    clock is.

11. Done with the start of a node (see "What networking was owed"). It
    was: from the review of how a block and a transfer travel, to be done when
    the node that answers networking's questions is written: give back
    what a connection held even if the thread that serves it comes to a
    sudden end, and note a connection the node opened as ended in the
    same case; put a limit on the list of what the owner is to be told;
    and say the three sentences the Go program tells its owner that are
    not said yet (a block announced and asked for, a large message not
    kept, nothing heard from a node for 90 seconds).

21. For Nikola to decide: when a network names `plain_sizes_from` and
    `published_randomx_from` (numbers 6, 46, 47 and numbers 25, 26, 44, 45
    in `PARITY.md`). No published network names either. Before one does,
    the Go program must have the same two rules from the same height, and
    a review round of the two rules is due, since a block that one node
    takes and another refuses parts a network.

22. Number 50 in `PARITY.md` is left. Mending it needs a table from block
    identifier to height in the chain file (`cvn-store`), a new question of
    the chain (a new method of `Chain`, with about twelve implementers),
    and `Relay::have_block` asking it. That is more than a mend, and is
    Nikola's to decide.

23. Try numbers 42 and 43 against a real router, and number 84 against real
    mining software (XMRig's source was not read; XMRig itself was run
    against the work server on 6 December 2026, see follow-up 19, but
    not in the ways number 84 names). A real router was asked to open
    the ports on the same day and did (follow-up 19); what numbers 42
    and 43 describe, a device that passes for the router and an
    outside address that is no address, was not tried against it. Try numbers 102, 106 and
    108 as well: on a real Windows console, at a real terminal and in a Git
    Bash window, and in a container with a processor-time limit.

    Numbers 42 and 43 were tried on 6 December 2026, on Nikola's word,
    on his home network with its real router. A small program was run on
    the same machine, at the machine's home address, as a device that
    passes for the router: it answered the search, served a description
    of its own, said yes to every request to open a port, and gave
    `not-an-address` as the outside address. It opened nothing. Each
    program was then started as a public node that does not mine, for 40
    seconds, with an empty chain and a seed address that leads nowhere.
    - The Go program (the build of 2 December) believed the device. It
      read the device's description, asked it to open ports 28080 and
      28081, asked it for the outside address, and told its owner
      "Router mapped ports 28080-28081 to this machine automatically
      (public IP not-an-address)". The real router was asked nothing.
      That is numbers 42 and 43 as `PARITY.md` has them.
    - The Rust program sent the same four searches, and the device
      answered all four. The Rust program asked the device for nothing,
      not even its description. It asked the real router, and told its
      owner the ports were mapped, with an outside address that is an
      address anyone can reach. So the mend of number 42 holds where a
      real router and a pretender both answer.
    What this does not show. The half of number 43 that refuses an
    outside address that is no address was not reached, and cannot be on
    this network with the program as it is: the real router tells the
    truth, and the pretender is never asked. It rests on the tests. The
    pretender was on the same machine as the node, not another machine
    of the home network. One router was tried, and the trial does not
    say which of the three ways it answered by.

    One thing was seen in that trial and looked into afterwards, on
    Nikola's word "look into why and fix": the Go program, given a seed
    address that leads nowhere, still compared its chain with a real
    seed of the development network 28 seconds after it started. No
    fault of either program was found. What happened:
    - The router was already passing port 28080 to this machine. An
      earlier trial the same day had asked for that (follow-up 19), and
      the router had not let it run out (see there).
    - The six seeds and the pool's node knew this machine's outside
      address from that earlier trial, and they call every node they
      know of every 15 seconds. So they called the new node within 11
      seconds, with a hello signed with the development network's
      message key. A node lists whoever says such a hello, and opens a
      live feed to everyone it lists. `--seeds` names whom a node asks
      first. It was never a fence, in either program, and
      `peers_devnet.json` in both trial folders ended with the same
      seven addresses.
    - The node had been started without `CVN_DEVNET_ANCHOR_HEIGHT`, so
      its first block was the plain one (`4b2bc687...`), and the
      development network that is running is a rehearsal that starts
      from a Bitcoin block. A seed reported block 10614, the node
      compared, found no block in common, "not even the first", said
      so, and set the seed aside for ten minutes. That is the right
      answer. It took no block and gave none.
    - The Rust program was called the same way in an earlier trial (31
      seconds after it started). In this one it opened the same seven
      feeds and was stopped at 40 seconds before any seed had called
      it, so it had nothing to compare. That is a matter of seconds,
      as far as the logs show, and was not tried again.
    What follows for trials. A node that must not meet the running
    network is started private, or with `CVN_DISABLE_UPNP`, and only
    while the router passes no port of that network to the machine. Two
    development networks with different first blocks share one message
    key and one set of ports, so each lists the other's nodes and holds
    feeds to them; nothing worse was seen, and it is so only on the
    development network, where the first block can be changed.

24. The node's block explorer, `E:\cvn_explorer`, is a separate Rust
    program that repeats the node's reward, vault and sweep rules. It is to
    be looked at when a height is named, so that it changes with them. It
    asks the pages only with `GET`, which number 74 still answers.

    Looked at on 6 December 2026 (explorer commit `da49484`), for the
    three rules behind heights. It needs no change for any of them. It
    works out no hash, checks no proof of work and counts no sizes: it
    takes each block's identifier from the node's answer, and its crates
    hold nothing that hashes. The three rules change which blocks a node
    takes and what a block's identifier is, not what a block holds, the
    names in the node's answers, or the rewards, the vault and the sweep,
    which are all the explorer repeats. The name it gives the mining
    algorithm, "RandomX (CVN settings)", stays true from
    `published_randomx_from`, since the settings stay CVN's and only the
    making of a key's programs changes. An explorer that follows a
    network begun afresh needs a fresh index, as after any wipe.

25. Done on 5 December 2026, on his word "I recommend letting the full
    check work the proofs on every core - please do" (see "Backups of the
    chain: what was ported"). It was: for Nikola to decide whether the
    full check of a chain file (`--check-backup-fully`, and the check
    `--restore-backup` makes first) may work the proofs of work out ahead
    on every core, as a node catching up does (`proofs.rs`). The Go
    program's full check does not, and does not need to: its RandomX is
    fast. The Rust program's took 1 hour 34 minutes for devnet's 10,590
    blocks, against 4 minutes 17 seconds. It takes 3 minutes 3 seconds on
    32 cores now. A faster RandomX engine (follow-up 2) would mend the
    same thing at its root, and on a machine with few cores it is still
    the only mend.

26. Done on 6 December 2026, on Nikola's word "Yes, switch it on": the
    node writes its chain file in the database library's quick-repair way
    (`set_quick_repair`; `begin_write` of `StoredChain` in `cvn-store`,
    through which every write to the chain file goes). A node is never
    stopped, only ended, so its chain file is never closed, and a redb
    file that was not closed is walked from end to end the next time it
    is opened. In the quick-repair way every write also records which
    pages of the file are in use, and the file opens at once however the
    node was ended. Nothing about the rules or about what the file holds
    changed. A file written before the change is walked once more, at its
    next start, and not again after its first write.

    It was measured first, each way, on files with the store's seven
    tables and records of the development network's sizes, made by a
    program written for the measuring and kept in no repository. A start
    is the opening of a file whose writer was ended; a write is one block,
    the middle one of 2,000.

    | Blocks | File | Start, usual | Start, quick repair | Write, usual | Write, quick repair |
    |---|---|---|---|---|---|
    | 100,000 | about 260 MB | about 0.22 s | about 0.005 s | about 3.2 ms | about 5.4 ms |
    | 700,000 (a year) | about 1.1 GB | about 2.5 s | about 0.004 s | about 3.3 ms | about 5.5 ms |
    | 2,100,000 (three years) | about 3.2 GB | about 7.1 s | 0.004 to 0.04 s | 2.3 to 3.5 ms | about 5.8 ms |

    The usual start grows with the file, about two and a half seconds for
    a year of blocks; the quick one does not grow. A write costs about two
    and a half thousandths of a second more, whatever the length. A block
    comes every 45 seconds, so that is nothing to a running node. To a
    node catching up on a year of blocks it is about half an hour in all,
    beside some 64 hours of checking those blocks' proofs at a third of a
    second each.

    What the figures do not show: the files were stand-ins and not a
    node's own on a real chain; each start was measured with the file
    already in the machine's memory, and after the machine itself is
    started again the usual way would be slower still; it was one machine
    with a fast disk.

    One thing this note said before was wrong. A file written this way is
    not read without being mended: the library (redb 5.0.0) reads no file
    that was not closed unless it may write to it, quick repair or not.
    So a check of an ended node's file still reads it from a copy, as in
    "Backups of the chain". The gain is the start alone.

    Held by a test
    (`the_chain_file_of_a_node_that_was_ended_opens_without_being_walked`
    in `go_storage\backups.rs` of `cvn-store`), in which a node is really
    ended: the test starts itself a second time as a program of its own,
    which writes to the file and ends without closing it. The file then
    opens for one who stops the library the moment it begins to walk.
    Two faults were each caught by it: quick repair switched off, and one
    write to the file begun the usual way. The whole of it together
    afterwards: `cargo fmt` clean, no word from the lints, 1,340 tests
    passed, none failed, 4 left for when they are asked for, and the
    network's first block shown the same by both programs, byte for byte.

27. `a_lying_source_is_set_aside` (`go_pass\audit_sync.rs` of `cvn-node`)
    failed once on 5 December 2026, in one of three runs of the whole
    gate: the stand-in for another node, asked on this machine itself
    with a limit of two seconds, was taken as not having answered, so no
    source was chosen. It passed in the nineteen other runs of its whole
    test program that day, and in forty runs alone. The backups work touches neither the
    test nor what it tests. Nobody has found why the answer was lost. To
    be looked for the next time it fails: whether the stand-in was slow to
    take the call, or the two seconds ran out while 49 tests ran at once.

28. Of the wallet in a window. Nikola's word of 6 December 2026: the
    installer (Tauri makes one; it is switched off) is made at the end,
    when everything is ported and the Rust program is ready to take the
    Go program's place, perhaps after one more reading from outside, and
    before the seeds, Melbourne and the testers are changed over. Until
    then `cvn_wallet` does not take the place of the Go program's window
    in a release. Still for him to decide,
    with follow-up 18: the window's own crates already hold two that say
    how far the machine's time is from UTC (`chrono` and `time`), so the
    window could tell the day a renewal was sent by the machine's time,
    as the Go window does, without a crate more in the node's lock file.
    Decided and done on 6 December 2026 (`machine_east_of_utc` in the
    window's `machine.rs`, with `chrono`, which adds no crate to the
    window's lock file). One difference from the Go window is kept: the
    distance from UTC is today's, not that of the day told, so a renewal
    sent before the clocks changed, within an hour of midnight, can be
    told as the neighbouring day. Not held by a test: that the window's
    `main.rs` hands this function in and not a fixed nought.

29. Decided on 6 December 2026 (number 31): the height is named only
    on a network that Rust nodes alone run. As it stood, for Nikola to
    decide: when a network names `transactions_root_from`
    (the root of a block's transactions; see "A rule of the Rust program's
    own" in `PARITY.md`). It changes every block's identifier from the
    height, so every node of the network must have it. Two ways: give the
    Go program the same rule from the same height, which changes Go rule
    files and means the development network starts afresh or forks at a
    height; or name the height only when Rust nodes alone run the
    network, at the change-over or at the CVN Testnet's first block
    (height 1, so every block of that network but the first has a root).
    The second
    needs no change to the Go program. Before either, an outside reading
    of the rule. A light client itself is later work and no rule: headers
    sent without blocks, a node that answers with a path, and a wallet
    that checks both.

30. For Nikola to decide, before the mainnet: whether the wallet sends
    change and renewals to an address not used before (see "Whether
    another kind of signature can be added later"). Today a wallet has
    one key, and after its first transfer or renewal that key is on the
    chain with every coin of its address. It changes no rule. It changes
    the wallets, the Go one and the Rust one, in the menu and in the
    window: a wallet that holds many keys, words that bring all of them
    back (the words are one key today, so making many keys from one
    would be new), and what an address shown to a payer means. A miner's
    address is the same question. Without it another kind of signature
    can still be added later; what is given up is the cover of the hash
    for coins on an address that has already spent.

    Asked on 6 December 2026, Nikola answered that he will make a new
    wallet of his own with the Rust program and give its address. That
    is about his own address, and does not say whether the wallet
    program should be changed as this number asks. Asked again the same
    day, he decided against it, in these words: "i prefer have the
    ability to load more than 1 key into the wallet if the user has been
    mining on more than 1 address", and then "to be clear i just want
    the wallet to be able to load another address if i have access to
    the private keys to it". So the wallet makes no address of its own
    for change or for a renewal, and the cover of the hash for an
    address that has already spent is given up, as the last sentence
    above says.

    What he asks for, both wallets already do, as the Go wallets do.
    Neither holds a key. The text wallet asks for one at every send,
    combining and renewal ("Private key, 24 recovery words, or the saved
    key's password"), and the window has a box for it on each of the
    three; whichever key is given is the wallet for that one act, and a
    balance is shown for any address typed. So a person who mined to two
    addresses spends from either by giving its key or its words. What is
    single is the key saved on the computer: `wallet_key.json` holds
    one, so a password stands for one address and a second address's key
    must be typed or pasted each time. Whether the file should hold
    several was put to him, and he asked for both: "can we have both
    options? if they have password to the saved-key file that holds
    several keys they can open their wallet and if they just type
    private key or the 24 words they can open the wallet". He had said
    before that it can be done before the outside review.

    Done on 6 December 2026: `wallet_key.json` may hold up to sixteen
    keys, each under a password of its own, and a key or its words typed
    are taken as before (`SavedKey::read_all` and `written_all` and
    `signing_key_from_saved_keys` in `recovery.rs` of `cvn-core`;
    `KeyFile` in `keys.rs` and the keys menu in `text.rs` of
    `cvn-wallet`). What it does, and what follows for a folder both
    programs use, is in `PARITY.md` under "More than one saved key". One
    reading of his words is this port's and not his: he spoke of the
    password of the file, and here each key has its own password, which
    is what tells the wallet which address is meant without a question
    more at every send. Nothing in a window's screens changed, so its
    built screens were not made again.

    Held by eight tests in `by_hand.rs` of `cvn-wallet`, and the replay
    of the Go menu still holds for 350 of its 351 scripts as it stood;
    the one that saves a second key is expected with both keys in the
    file. Ten faults were put into the code one at a time and each was
    caught: one password opening two addresses; a file read for any
    number of keys; a seventeenth key saved; a later key with nothing
    locked kept; only the first saved key tried; removing one keeping
    it and dropping the others; removing all without asking which; a
    later key holding keys of its own; a key saved again added beside
    itself; and, with several keys, the first key's refusal given
    whatever it is (this last was caught by no test at first, and a
    test was written for it). Not tried: the Go program reading a file
    of several keys; the window, by hand, with such a file; and a file
    of sixteen keys at the real 600,000 rounds, where a wrong password
    is sixteen locks tried, some seconds on an ordinary machine.

31. Nikola's decisions of 6 December 2026, which settle several of the
    numbers above:
    - **The pool need not be ported before the Go program is frozen.**
      The node and the wallet change over first; the Go pool keeps
      running until its port is done and tried. What follows from it: a
      network that names the three heights below cannot have the Go
      pool on it, so the pool must be ported before such a network has
      a pool.
    - **Mining after the change-over** (settles the rest of follow-up 2
      for now): the miner built into the node stays the safe, slow one,
      with no `unsafe` code, and people who want speed run the CVN
      edition of XMRig against the Rust work server, which the guides
      tell them how to do. The fast miner is not ported.

      **Both halves of this were turned round at Nikola's word, and
      neither stands as written.** On 7 December 2026 the fast miner
      was ported: the program starts the CVN edition of XMRig itself
      where it finds it, as the Go program does (see "The fast miner").
      On 10 and 11 December 2026 the built-in miner stopped being the
      slow one with no `unsafe` code: it hashes over the whole dataset,
      asks the processor's help, takes large pages and ties its
      workers, and on x86-64 runs its programs as machine code, as the
      Go engine does, with which it does about 15,400 hashes a second
      on his machine where the Go program's built-in miner does about
      13,800 (see "Made faster" under the built-in miner, steps 1 to
      4). What is kept of the decision: the engine a node checks blocks
      with has no `unsafe` code and asks nothing of the processor, and
      every hash the miner finds is checked with it before a block is
      made.
    - **The three rules behind heights** (follow-ups 21 and 29: plain
      sizes, published RandomX, the root of a block's transactions):
      their heights are named only on a network that Rust nodes alone
      run, beginning with the CVN Testnet's first block. The Go program
      is not given them. They may be tried on the development network
      first, once the Go development network of today is let go and a
      new one is begun with Rust nodes alone.
    - **The two faults of the Go program** (follow-ups 3 and 8) are left
      as they are. The Go program is to be frozen.
    - **An outside review** of the Rust program is held before the seeds
      change over (follow-up 5).
    - **A Rust node may be run from Nikola's machine against the
      development network** for the trials of follow-up 19.
    - **The machine's own time and the terminal's height** (follow-ups 18
      and 28): no crate more for the node; the window may tell the day a
      renewal was sent by the machine's time, with the `chrono` it
      already has.
    - **Number 50 in `PARITY.md`** (follow-up 22) waits until after the
      change-over.

32. Nikola's words of 6 December 2026, later the same day:
    - **The change-over.** Only the six seeds are up on the development
      network and nobody mines there, so the seeds change over to the
      Rust program once the outside review has come in and its findings
      are mended. Until then everything else is made ready for the
      review.
    - **The installer and packages of the wallet window** (follow-up
      28) are built after the review's findings are mended, not before.
    - **The three rules behind heights** (follow-up 29): "go ahead". The
      explorer was looked at the same day and needs no change (follow-up
      24). The heights themselves are still named only on a network that
      Rust nodes alone run, so they are named when the development
      network is begun afresh at the change-over, not before: named
      today, a Rust node would refuse every block the Go seeds hold.
      Such a network has no pool until the pool is ported (number 31).
    - **Numbers 42 and 43** were tried against his router on his word
      (follow-up 23).
    - **The crates that ship no licence file.** There were eight, all in
      the wallet window's build. Each was looked up by hand at its
      version and the text found was added to `THIRD_PARTY_LICENSES.md`
      (`BY_HAND` in `tools/make_notices.py`, texts in
      `tools/licences_by_hand/`). Seven declare what their repository
      says. One thing was found that no list showed: `webview2-com-sys`
      carries Microsoft's WebView2 loader in built form, which is linked
      into the window on Windows, under a licence of Microsoft's own
      that the crate does not mention; its text is now in the file. And
      `selectors` (MPL-2.0) has no licence file in its repository
      either; its files carry the licence's notice. This is a check by
      the authors with an AI assistant, and no lawyer's opinion.
    - **Follow-up 30** (change and renewals to an address not used
      before): the wallet makes no fresh address of its own. He asked
      that it take another address's key, which both wallets already
      do at every send, combining and renewal, and that the saved-key
      file hold several keys, which was built the same day; see the
      note there.

33. `a_node_whose_network_names_no_host_listens_on_every_address_of_the_machine`
    (`start_by_hand.rs` of `cvn-node`) failed once on GitHub's Linux
    machine, on 11 December 2026, in the tests of a change that touched
    only the build script and three documents (`fc4c79b`): the node was
    started, but without one of its two sets of pages. Windows passed the
    same tests, and so had Linux one change earlier. The likely cause,
    not seen happening: the test named ports 39531 to 39535, which lie
    where Linux hands ports out by itself (32768 to 60999), and the other
    tests of the file are given such ports all the while. Linux refuses a
    port of every address while any program holds that number at one
    address, and a node that cannot have a port for its pages goes on
    without them, as Go's does. Windows hands out none below 49152, and
    lets the two be held together besides, so it could not happen there;
    for the same reason it could not be made to happen on this machine.
    Mended in the test: its ports are 29531 to 29535, below both
    ranges, and the test now says which pages were missing and shows the
    screen and the log. The tests on a named address (39480 and upward)
    are left: a port of one address is not refused for a holder at
    another. To be looked at if it fails again: the screen it now shows.

34. **One core.** The first Linux run of a node, as a seed, was on
    Atlanta on 11 December 2026 (release candidate 15, one processor,
    the chain at block 18,791). It started, found the Bitcoin block, was
    taken as a peer by the five Go seeds and Chicago, and began to
    download. Two things were found. Its pages did not answer: `/tip`
    gave nothing in ten seconds. And after seven minutes, the processor
    busy throughout, the first answer of 512 blocks was not yet stored.
    Both have one cause. With fewer than two cores no proof was worked
    out ahead, as in Go (`proofsAtOnce`, `prepareProofs`), so every
    proof of an answer was worked out with the chain held still, and
    every page waits for the chain. Go's engine makes that seconds; this
    program's checking engine takes about a quarter of a second for one
    proof on the project's machine, and more on a small server. Mended
    (number 162 in `PARITY.md`): one core works proofs out ahead as
    several do, seventeen blocks at a time, the first alone and the
    others eight side by side, on the thread that asked (no thread is
    started for it, so `--threads 1` is still one thread). The chain is
    held still only to judge and store those seventeen. Measured on the
    project's machine with `speed` of `cvn-randomx`: one proof 229 ms,
    eight side by side 74 ms each, so a group of seventeen comes to
    about 83 ms a block where it was 229. Not measured: a seed. The
    full check of a chain file gains the same on one core. Tests in
    `proofs_by_hand.rs` of `cvn-node`, changed first and seen to fail:
    `so_many_proofs_are_worked_out_together`,
    `on_one_core_a_downloads_proofs_are_worked_out_ahead_too`,
    `on_one_core_the_engine_is_given_eight_proofs_side_by_side`,
    `nothing_is_worked_out_for_one_block_or_without_random_x`, and the
    one-core part of the full check's test. No test shows a page
    answering while a download runs; that is to be seen on a seed.

35. **The checking engine is still slow, and machine code for it is not
    built.** `speed` shows where a proof's time goes: of 229 ms, the
    16,384 items of the dataset take all but about a millisecond. The
    miner's made code runs the eight programs of a hash, which is not
    where the time is, so it would gain a node nothing. What would is
    machine code for the programs that make an item (SuperscalarHash):
    whole-number arithmetic alone, eight programs to a key, made once
    for the key. It would put `unsafe` code on the path that says what
    a sound block is, on x86-64 only. Laid out for Nikola on 12 December
    2026 with how it would be held to the plain engine: every key's
    eight programs tried against the plain ones before use; a proof
    that fails by made code worked out again plainly before a block is
    refused; new blocks on top judged plainly as now, made code for
    downloads alone; the known hashes, the answer files and every block
    of a real chain both ways; an outside reading. His word: the
    one-core mend first, this after the network is begun afresh.
    Built on 12 December 2026: follow-up 39.

36. **The development network begun afresh.** Nikola's word of 12
    December 2026: "Restart totally", and then the Bitcoin height,
    979721. In the code since that day: `Network::devnet` names height 1
    for `plain_sizes_from`, `published_randomx_from` and
    `transactions_root_from`, so the three rules hold for every block
    the new network has, and nothing is switched on at a height part of
    the way up a chain. The network's name, first-block date, ports and
    everything else are as they were; the new first block comes from the
    Bitcoin height each machine is given. `Network::devnet_as_go` is the
    network as the Go program ran it, and `Network::named_as_go` gives
    it by name. Every test that is held to the Go program's answers, or
    replays blocks of the old chain, takes its network from those two
    (35 test files changed, nearly all by that alone); a test of the new network's
    settings, and one that the two networks share a first block and part
    at the next, are new in `rule_heights.rs` and `transactions_root.rs`
    of `cvn-core`. One test of the real program made its backup under
    the Go program's rules and had the program read it; the program now
    refuses such a file, rightly, and the test makes its backup under
    the released rules. The CVN Testnet takes its settings from the
    development network and is given none of the three heights by name:
    whether it starts with them is not decided.
    `LaunchMinerDevnet.bat` holds the height and asks for nothing. A
    folder that last started from another height, or holds a chain and
    no height, is offered to have the chain set aside; a height set
    beforehand in `CVN_DEVNET_ANCHOR_HEIGHT` is used as it is. Tried in a
    scratch folder with a stand-in for the miner, five cases. On Linux
    the height is still set by hand, as the guide shows; the program
    itself holds no height.
    Not tried: a real node on the new network. That is the day itself.
    `RESTART_CHECKLIST.md` has the day's steps for the six seeds and
    Chicago, written beforehand; the pool's part of it was put together
    from the Go installer and has not been run. The order under "The
    Chicago pool's change-over" (pay everything out first) is not
    followed at this restart: the old chain's coins end with it, and
    there was nothing to pay out, because nobody had ever mined at the
    Go pool (Nikola, 12 December 2026).
    **The height was already past.** Bitcoin block 979721 was mined on
    11 December 2026 at 20:54 UTC, minutes before the height was given
    and taken to be a day and a half off; nobody looked. It was found
    when Atlanta was moved to release candidate 16 at 22:58 UTC and did
    not wait: it started at once from the new first block
    (`55fe6b93...`), alone, and said of the five Go seeds and Chicago
    that they share no block with it, "not even the first", which is
    right. Nikola kept the height. So nothing waits for Bitcoin, the
    first block was settled before any node had it, and the network
    begins when the machines are moved. The release's notes at the tag
    say they were written before the block was mined, which is wrong;
    mended in the file after the tag.

37. **A pool that is catching up said it was no pool.** Seen on Chicago
    on 11 December 2026, the first run of a pool of this program on a
    server: asked 45 seconds after it started, while it downloaded 104
    blocks, `/pool.json` answered `{"error":"this node is not a pool"}`.
    The pool is started once the node has caught up (`start_pool`, at
    the end of `start` in `start/run.rs`), and its pages are set then;
    the Go program does the same. Mended on Nikola's word of 12 December
    2026 (number 163 in `PARITY.md`): the pages are told at the start
    that a pool is to come (`Pages::expect_pool`), and until it has they
    answer 503 and say that the pool is starting. Test, written first
    and seen to fail with 404 where 503 was wanted:
    `a_pool_that_is_still_catching_up_says_so_and_not_that_it_is_no_pool`
    in `pool_by_hand.rs` of `cvn-node`. Not changed: the port for
    miners is still closed until the pool has started, and a miner of
    this program told 503 by the page says only "it answered 503". Not
    tried: the real program asked while it catches up; the test asks the
    pages as the program sets them up.

38. **The explorer's page is in the repository and in every package.**
    A seed moved to release candidate 16 showed one line with its height
    at `/`, because the page a node serves there, `explorer.html`, was
    in the Go repository alone (Atlanta, 11 December 2026; mended on the
    seeds by copying the file from `/opt/cvn_node`). On Nikola's word of
    12 December 2026 the page is here, at the top of the repository: the
    Go repository's file as committed there (`e98cf7c`, last changed in
    `8a49b1c`), 9,922 bytes, SHA-256 `d4239829...ffddff`, which is byte
    for byte what the seeds served that day. Nothing in it is changed.
    The release's workflow puts it beside the program in all three
    packages, and `.gitattributes` keeps its line endings the same on
    every machine. Tests in `pages_by_hand.rs` of `cvn-node`, written
    first and seen to fail: the page is here and has that sum; the five
    paths it asks its node for (`/block`, `/blocks/batch`, `/addresses`,
    `/audit`, `/utxos`) are each answered by the node; and every line of
    the workflow that puts the program into a package names the page.
    Not tried: a package built by the workflow with the page in it (the
    next release is the first), and the page in a browser against a node
    of this program other than as the seeds show it. The page still says
    `http://localhost:18081/` in a comment, the CVN Testnet's port.

39. **A download's proofs are worked out with a key's programs as the
    processor's own code** (what follow-up 35 laid out). Nikola's word
    of 12 December 2026: "Do all three overnight: the faster proof
    checking, the watch of the six seeds across the key change, and the
    seed and pool set-up scripts for the Rust program written from
    RESTART_CHECKLIST.md. Commit each step locally and push nothing."
    `made_items.rs` of `cvn-randomx` writes a key's eight programs
    (SuperscalarHash) out as x86-64 code: a straight line with no jump
    and no call, whole-number arithmetic alone, reading and writing
    nothing but the eight registers it is handed. Nothing in it asks
    what the processor has. The engine a node checks with is given the
    machine's memory to run (`checking_engine` in `main.rs` of
    `cvn-miner`; the memory is the miner's, which is never both written
    and run).

    How it is held to the plain engine, by the list in 35:

    - *Every key's programs tried before use.* The code is tried when
      it is made, each program on eight sets of registers (all noughts,
      all ones, six mixed), against the plain program. Code that leaves
      anything else is not used (`ItemCode::of`, `agrees`). The memory
      to run cannot be shared between threads, so the code is made, and
      tried, afresh for every group of hashes: a fifth of a thousandth
      of a second.
    - *A proof that fails by made code is worked out again plainly
      before a block is refused.* An answer worked out ahead that falls
      short of its block's target is no longer kept, so the judging
      finds none and asks for the hash alone (`together` in `proofs.rs`
      of `cvn-node`; `PARITY.md` 164).
    - *New blocks judged plainly as now, made code for downloads
      alone.* Only hashes asked for several together are worked out
      with the code (`Cache::hash_each`), which is how a node asks for
      the proofs of blocks it is downloading, and nothing else in the
      program asks that way. A hash asked for alone (`Cache::hash`) is
      worked out the plain way, with or without memory to run.
    - Where there is no code (another kind of processor, no memory
      given, a refusal, code that does not agree) the hashes are worked
      out the plain way, side by side as before.

    Measured on the project's Windows machine on 12 December 2026, with
    the fast miner mining beside it: the 16,384 items of one hash take
    27 thousandths of a second by the code, against 374 one by one and
    82 eight at a time the plain way. A hash in a group takes 54
    thousandths of a second, against 131 side by side the plain way.
    Side by side with the code was slower (84) than one after another,
    so with the code the hashes of a group are worked out one after
    another on each core. A hash alone is as it was, about 360.

    Tests, each written first and seen to fail (but the first two,
    which passed from the start because the writer of the code was
    written with them): every kind of step with every pair of
    registers, on its own; the programs of four keys, made both ways,
    2,000 sets of registers each, with every kind of step and every
    register seen; that the trying finds out one wrong register in one
    program on one set; no code where memory is not given or refuses;
    the code no longer than the room reckoned; hashes alone and
    together the same with and without the code, under two keys (one
    of them the key number 25 in `PARITY.md` names) and both ways of
    making programs, with the code made for a group and not for a hash
    alone; the same through `Verifier`, at a hash and for a key made
    ahead; the miner's own checking engine on this machine; and in
    `proofs_by_hand.rs`, an engine whose grouped answers are all ones
    refuses nothing.

    Every block of a real chain both ways: on 12 December 2026 the 514
    blocks the development network then had were fetched from a seed,
    and each block's proof was judged sound the plain way
    (`judge_proof`) and worked out again in groups of eight with the
    code. All 514 hashes were the same. They are all under the first
    key; the chain had not reached a key change. The test that did
    this reads blocks from a file and is not in the repository.

    Not done, and not tried: nothing here has run on Linux, where the
    seeds are (the project's machine has no Linux at hand; the code's
    call is made the System V way on both systems, and the memory is
    the one the miner already runs code in on Linux). No download of a
    chain has been timed with it, so "about three times slower than
    the Go program" is not measured again. There has been no outside
    reading. There is one more `unsafe` block in `cvn-randomx`, the
    call into the code, and one in its tests. It is in no release.
    Since 13 December 2026 a miner's 2 GiB table is filled with the
    code too, on Nikola's word "Do 1, 2, 4 and 5" (`fill` in
    `miner.rs`; `CVN_NO_JIT` leaves it the plain way). A stretch of
    16,384 items took 27 ms with the code where it took 82 ms eight at
    a time, on the project's machine. A stretch filled with the code
    is held to the plain items by a test. It is in no release.

40. **Two scripts set up a seed and a pool on a Linux server**
    (`deploy/install_seed.sh`, `deploy/install_pool.sh`,
    `deploy/README.md`), on the same word of Nikola's as 39. They do
    what was done by hand on 11 December 2026 and written down in
    `RESTART_CHECKLIST.md`, for any release and either network: fetch
    the release's package, check its sum against the release's list,
    unpack it under `/opt/cvn_rust`, write the service, and stop and
    disable the Go program's service that holds the same ports. The
    pool's paying timer is written and not enabled. They delete
    nothing but their own download folder. **Neither has been run on a
    server**: only as trial runs (`CVN_INSTALL_DRY_RUN=1`) under Git
    Bash on Windows, where the seed's service file for height 979721
    came out as the checklist's. The download, the check of the sum
    and the unpacking have not run at all. `deploy/README.md`, "Not
    tried", has the whole list. Two things differ from what is on the
    servers: the paying service is given `CVN_DEVNET_ANCHOR_HEIGHT` on
    the development network (Chicago's, written by hand, is not), and
    the firewall also allows the port the login came in by where that
    is not 22. The service files must never be given
    `MemoryDenyWriteExecute`: the code of 39 and the miner's need
    memory that is run after it was written.

41. **A node that is told to end asks its router to forward its ports
    no longer** (number 14 of "After the change-over", and the router
    of follow-up 19), on Nikola's word of 13 December 2026, "Do 1, 2,
    4 and 5". The Go program never asks this. It is asked the way the
    ports were asked for: by UPnP `DeletePortMapping` for each port,
    at the place the mapping was asked for and without a new search;
    by PCP a mapping of no time under the number the mapping was asked
    with, which a router holds a client to; by NAT-PMP a mapping of no
    time and no outside port (`give_ports_back` in each of
    `router/upnp.rs`, `pcp.rs`, `natpmp.rs`, and
    `keep_ports_mapped_and_give_them_back` in `router/mod.rs`). A
    router is asked twice at the most for a port, and over HTTP for
    two seconds at the most; one that does not answer leaves the
    mapping to lapse within its hour, as before, and nothing is said.
    When it agrees for both ports the owner reads one new sentence,
    "The router was asked to close ports ... again, and did."

    For this the program has to hear that it is told to end, which it
    never did: the system ended it in the middle of whatever it was
    doing, as it ends the Go program. From the first time the router
    forwards the ports, and not before, the word is listened for
    (`start/ending.rs`, `tell_of_the_end` in the miner's
    `machine.rs`), and the end waits for the router to be asked, four
    and a half seconds at the most: Windows ends a program whose
    window is closed after five. The program then ends as the word
    would have ended it. A node whose router forwards nothing, a
    private node, a seed with a public address, the wallet and a
    machine mining at a pool are as they were. On Windows the word is
    Ctrl-C, a closed window, or a user who logs off; on Linux it is
    Ctrl-C or the word a service is stopped with, and a second word
    ends the program at once.

    Checked: the stand-in routers of `tests/router.rs` hear the three
    requests byte for byte, and are not asked when nothing was
    forwarded; a test on Windows starts itself again, has something to
    do at the end, sends itself Ctrl-C, and finds the work done and
    the program ended as by Ctrl-C. **Not tried:** against a real
    router, Nikola's among them, which is the one that kept the ports.
    The Linux part has a test of the same kind that has not run: the
    project's machine has no Linux, and it runs first when this is
    pushed. A window that is closed, and a log-off, were not tried,
    only Ctrl-C. A program ended by force (`taskkill /f`, `kill -9`, a
    power cut) gives nothing back, and cannot.

42. **A pool gives its figures under the names that sites which list
    pools read** (number 13 of "After the change-over";
    `endpoint_spec.md` of 2 December 2026, part C), on the same word.
    `GET /pool/stats.json` answers `coin`, `algo`, `network`,
    `pool_name`, `stratum_host`, `stratum_port`, `hashrate`,
    `workers`, `fee`, `min_pay`, `min_pay_units`,
    `network_difficulty`, `network_hashrate`, `height`, `last_block`,
    `last_block_time` and `time` (`PoolPages::stats_json` in
    `pool_page.rs`). `/pool.json` is unchanged. The name is the one
    the asker reached the pool by, as on the pool's page for people,
    and empty where that is plainly no name. `min_pay` is a number of
    CVN and `min_pay_units` the same in whole units. `last_block` is
    the height of the newest block the pool found that no other block
    has replaced, and nought where it has found none. The network's
    speed is worked out as the explorer works it out
    (`network_speed`): the difficulties of the last 120 blocks added
    up, over the seconds between the first and the last of them, once
    for each new block. The Go program has no such page. **Not
    tried:** no site that lists pools was asked what it reads; the
    names are the specification's. The page has not been served by a
    running pool, only by the pool of the tests. `/supply` and
    `/network` (number 7) are still not in the node.

43. **A launcher for Windows mines at a pool** (`LaunchMinerPool.bat`),
    on the same word. It asks for the pool's address and its network
    the first time, keeps both in `pool_mine_at.txt`, and then starts
    `LaunchMiner.bat --network ... --pool-mine ...`. What is typed or
    kept goes on a command line, so anything but letters, digits and
    the marks of a name, a number and a port is refused. Tried by hand
    with a stand-in for `LaunchMiner.bat`, with addresses of each kind
    and with text meant to run a command; **not started against a
    pool**, and not from a release package.

44. **A program tells its owner that a newer release is out** (the
    first half of number 8 of "After the change-over"), on Nikola's
    word of 13 December 2026 ("add 6 from above to this too").
    `newer_release.rs` of `cvn-node`. A node, and a machine mining at
    a pool, asks GitHub for the ten newest releases of this program
    three minutes after it starts and once a day after that
    (`https://api.github.com/repos/kalashnikovski/cvn_rust/releases?per_page=10`),
    and says one line, once for a release, when one is newer than
    itself: a node in its window's list and its log, a pool miner in
    its log. One who runs a candidate is told of every newer release,
    one who runs a full release of full releases only; a release
    still being drafted is passed over. It downloads nothing, changes
    nothing, and says nothing to other nodes. The question goes the
    way the wallet's questions go, through a proxy where one is set,
    and an answer that points elsewhere is not followed. A name that
    is not of the plain form (`v5.0.0-rc17`, `v5.0.0`) is no
    release's name, since what is read ends up on the owner's screen.
    `CVN_NO_RELEASE_CHECK`, set to anything, switches the asking off.
    The program's name for itself is `THIS_RELEASE`: a test holds it
    to the first line of `RELEASE_NOTES.md`, and the release workflow
    builds no package at a tag the program does not call itself by.
    **What GitHub learns:** that a machine at that address asked for
    the list, once a day; nothing of the node is sent. Tried against
    GitHub's real list on 13 December 2026: a program calling itself
    candidate 15 was told of 16, and candidate 16 of nothing. **Not
    tried:** a day's running, and through a proxy. The second half of
    number 8, a node telling other nodes which release it runs,
    changes what nodes say to each other and still waits.

45. **`CVN_NO_JIT` switches the download's code off too**, on Nikola's
    word of 13 December 2026 ("add an off switch for the faster
    download proofs (a setting like CVN_NO_JIT that covers the
    checking engine too)"). Until then the setting had the miner make
    no code, and nothing kept a node from working out a download's
    proofs with a key's programs as the processor's own code
    (follow-up 39), which has never run on a Linux seed. With the
    setting the engine blocks are checked with is given no memory to
    run (`checking_engine` in `main.rs` of `cvn-miner`), so it makes
    no code and every proof is worked out the plain way, side by side
    as before follow-up 39. One setting and not two: its meaning is
    "this program makes no code of its own", as the mining guide
    already said. A test, written first and seen to fail, holds that
    the engine asks for the setting, makes no code with it, and gives
    the hashes the engine with code gives, both ways of making a
    key's programs. Follow-up 39's machine code and the miner's table
    filled with it are in release candidate 17.

46. **A port the network keeps for something else is no mining port**
    (`Chosen::no_mining_port` in `places.rs`, asked in `decide`; number
    168 in `PARITY.md`). Found on 13 December 2026, the day release
    candidate 17 came out: Nikola started `LaunchMinerPool.bat` from
    the Windows package and typed `173.199.93.189:28081`, the port of
    the pool's page, where mining is on 28083. The program read the
    pool's page and showed its figures, the fast miner said "JSON
    decode failed" and "read error: end of file", and from then on the
    program said once a minute that it was not connected. Nothing said
    why. Nikola's word: "Yes, add it". Now such an address is refused
    at the start with what the port is for and the one to give
    instead. Refused are the network's own ports alone: where pages
    are served (and the second port for them on Windows), where nodes
    pass blocks, and where a node tells its state. Another network's
    ports and any port of a pool's own choosing are taken, since the
    program cannot know them for wrong. `pool_mine_target`, which is
    held to the Go program's answers, is not changed; the check comes
    after it. Tests written first and seen to fail, the last of them
    through the whole start. **Not mended:** the launcher has already
    kept the address in `pool_mine_at.txt` when the program refuses
    it, so the owner has to delete that file, as the launcher says
    above the refusal. The same run was the first of the launcher
    against a real pool: it asked, kept and handed on the address and
    the network as written (follow-up 43 said it had not been started
    against one). The pool's page said that day that the pool had
    found 674 blocks. It is in no release.

47. **The pool on the development network finds blocks and pays in
    them**, read from its `/pool.json` on 13 December 2026 at 06:45
    UTC, at height 2,532, with the developer's machine mining there by
    `LaunchMinerPool.bat` of release candidate 17: one miner
    connected, 16.48 kH/s, 721 blocks found, 620 of them a hundred
    deep and counted, 101 waiting, none lost. Every block's one part
    was the miner's address, paid in the block (`in_block` 31,000 CVN
    counted, 5,050 waiting), so owed, pending and paid were all
    nought and `--pool-pay` has had nothing to do. The release notes
    of candidate 17 said nothing here had seen the pool find a block
    or pay anybody; they were written without this reading, and are
    corrected on `main`, with the day they were corrected. **Still
    not seen:** a reward divided among two miners or more, a payment
    by `--pool-pay`, a block of the pool's that another block
    replaced.

48. **A whole download timed with and without the machine code**
    (what follow-up 39 and the roadmap had as not measured), on
    13 December 2026 on the project's Windows machine, with the
    published `cvn_miner.exe` of release candidate 17 (its SHA-256
    held to the release's list). Each time the program was started in
    an empty folder as a private node that does not mine, with the six
    seeds, and timed until its `/tip` gave the height a seed had at
    the start, about 2,540 blocks; once as it is and once with
    `CVN_NO_JIT`. The fast miner was mining at the pool on all 32
    threads throughout.

    | | with the code | the plain way |
    |---|---|---|
    | all 32 threads, first pair | 46.6 s | 59.6 s |
    | all 32 threads, second pair | 55.9 s | 55.6 s |
    | held to one processor | 206.7 s | 509.4 s |

    With every thread the two cannot be told apart: one pair differs
    by thirteen seconds and the next by none, so on a machine of many
    processors the proofs are not what a download waits for. Held to
    one processor (the affinity of the process set to the first, a
    second after its start; it still shared that processor with the
    fast miner) the download with the code took two fifths of the
    time, 13.1 blocks a second against 5.1 from block 128 to 2,432.
    The seeds are machines of one processor. **What this does not
    show:** it is Windows, not a seed's Linux; a process held to one
    processor still counted 32 and worked its proofs out as for 32;
    2,540 blocks is a short chain under two keys; each figure is one
    run, but for the two pairs; and nothing was compared with the Go
    program, which does not follow this network. The script is not in
    the repository.

49. **A node answers `/supply` and `/network`** (number 7 of "After
    the change-over"; `endpoint_spec.md` of 2 December 2026, part A),
    on Nikola's word of 13 December 2026 ("Start with 1 and 2").
    `figures_page` and `figures_now` in `pages.rs` of `cvn-node`;
    number 169 in `PARITY.md`. `/supply` gives the height and date of
    the newest block, what the schedule has issued through it, the
    vault, what sweeps have set aside, what circulates and the most
    there will ever be, each in units and as a text in CVN;
    `/supply/circulating`, `/supply/total` and `/supply/max` each
    give one number. Circulating is issued less the vault, Nikola's
    decision of 2 December 2026. `/network` gives the network's name,
    the algorithm as a pool's page names it, the newest block, its
    difficulty, the speed, the block time aimed at and the average of
    the blocks the speed was told by, what the next block issues and
    what the vault adds to it, the next height that issues half, and
    blocks a day. The speed is `network_speed` of `pool_page.rs`, so
    a node, a pool's page and the explorer give one figure.

    Where it departs from the specification, on purpose:
    `hashrate_blocks` is how many blocks the speed was told by, which
    is 120 only once the chain has that many after its first; the
    reward and the vault's payout are the next block's, not the
    newest's, since that is what a miner asks; `next_halving_height`
    is nought when no halving is to come. What was issued is reckoned
    an epoch at a time (`issued_by_schedule`), and a test holds it to
    `issued_through`, which goes block by block and is what a backup
    is checked with. All of it is read with the chain held still and
    worked out once for a block. Nothing of the machine is told.
    Tests written first and seen to fail against a stand-in.
    **Not tried:** no site that lists coins was asked what form it
    reads; the vault was nought in every test and on the development
    network, so a payout from it has not been seen on these pages; no
    running node has served them. It is in no release.

50. **A pool address the program refuses is not kept by the launcher**
    (what follow-up 46 left unmended; number 170 in `PARITY.md`), on
    Nikola's word of 13 December 2026 ("can you do 4, 5 and 7 next").
    A `--pool-mine` address that `decide` refuses, for its form or for
    its port, now ends the program with the answer 3, where every
    other refusal at the start ends it with 1 as before.
    `LaunchMiner.bat` hands the program's answer on to whoever called
    it, and `LaunchMinerPool.bat`, on 3, deletes `pool_mine_at.txt`,
    says so and asks for the address again. The test of the Go
    program's answers at the start (`start.rs`) takes 3 for these
    cases alone and counts them as mended. Test written first and
    seen to fail. Tried by hand with the built `cvn_miner.exe` on
    Windows: the page's port was refused, the file was gone and the
    launcher asked again. **Not tried:** a launcher from a built
    package; an address the pool itself refuses later (a pool that
    does not answer is not an answer of 3, and the address is kept,
    on purpose). It is in no release.

51. **A node shows that a transaction is in a block**
    (`/proof?height=H&tx=ID`, `proof_of_a_transaction` in `pages.rs`;
    number 171 in `PARITY.md`), on the same word. The answer holds the
    block's header as its identifier is made from it, the transaction,
    its place and how many the block holds, and the hashes that lead
    from the transaction's digest to the digest in the header
    (`transaction_path` in `block.rs`;
    `cvn_core::transactions_root::holds` checks them). So one who
    holds a block's identifier and nothing else of the block can see
    that a transfer is in it, which is what a wallet that keeps no
    chain, or an exchange that asks a node it does not run, needs.
    It shows what is in a block and nothing about the block: that the
    block is in the chain has to be known by other means, and
    `tip_height` is only what this node says. The height is asked for
    because a node finds no transaction by its name alone. Refused in
    words: 400 without a height and a name, 404 where the node has no
    such block, where the block holds no such transaction, and where
    the network makes no root at that height. The page reads a block
    and hashes all its transactions, so it takes a place among the
    pages of blocks (429 and 503 as they give). Tests written first
    and seen to fail; one of them works the root out again from the
    answer alone. **A proof can be given only where the header's
    digest is made from a root** (`transactions_root_from`): that is
    the development network from block 1. The Go program's
    development network and `cvn_testnet` have none, so there the page
    answers 404 for every block, and a network that is to have proofs
    needs the root in its rules, which is Nikola's to decide.
    **Not tried:** no running node has served it; no wallet or other
    program reads it; no proof was asked of a block with many
    transactions on a real chain. It is in no release.

52. **A small program builds and signs transfers without a connection**
    (`cvn_sign`, the new crate `crates/cvn-sign`; number 172 in
    `PARITY.md`), on the same word. It is for an exchange, or anyone
    who pays out from a program of their own: until now nothing here
    signed unattended, and `EXCHANGE_GUIDE.md` sent its reader to the
    Go repository's `exchange_example.py`. It takes that script's
    commands (`selftest`, `new-key`, `address`, `check`, `build`,
    `verify`) and builds the same transfers to the letter: two
    transfers the script built on 13 December 2026 (commit `e451ed9`
    of the Go repository) with the published test key are in
    `tests/by_hand.rs`, and the program must give each byte for byte.
    The coins come from a file, a node's answer to `/utxos`, and the
    signed transfer goes to the output, so the machine that holds the
    key needs no network. It uses the rules' own code for everything:
    `sign_transfer` signs, `check_transfer_standalone` judges,
    `transaction_to_json` writes. Only the choosing of coins and the
    change are its own (`build_transfer` in its `lib.rs`), since the
    wallet pays one address and this pays up to fifty.

    A key's file is never shown, whether it holds a key or not, and a
    test asks eleven ways for it to be. A key read is wiped from
    memory after use. A new key is drawn from the operating system
    and goes to a new file that only its owner may open, on Windows
    too (`write_new_private` in `record.rs` of `cvn-wallet`, made
    public for this), and never over a file that is there. Where it
    departs from the script, on purpose: a network it does not know is
    refused; a transfer is judged by the node's rules and not by a
    second writing of them; what was not done is said beside the
    output and not in it; one coin is "1 coin". Tests written first
    and seen to fail against a stand-in. Tried by hand on Windows with
    the built program: a new key, its address, a transfer, and the
    script found that transfer sound and gave the same address.
    **Not tried:** no transfer it built has been handed to a node, so
    none has been in a block; nobody outside has used it; Linux has
    only GitHub's run of its tests; a coin in the list that names no
    `output_index` is read as place nought, as the Go wallet's reader
    reads it, where the script refuses it (a node refuses a transfer
    that names a coin wrongly). It was not in the packages when this
    was written; follow-up 53 puts it there. The date of a transfer
    is the machine's clock, and no option sets it.

53. **`cvn_sign` is built, copied and summed with `cvn_miner`**, on
    Nikola's word of 13 December 2026 ("Yes, add cvn_sign to the
    release packages"). `tools/build_release.py` builds it by a
    command of its own after the node, so that the node is the file
    it was, and with `--check` builds it twice and compares it as it
    does the node. The release workflow copies it into the Windows
    package and both Linux packages, writes its SHA-256 into each
    `SHA256SUMS` file, and signs for it with the rest. The test
    workflow runs the same script on every push, so the building and
    the comparing are tried on GitHub before any tag.
    Tried on the project's Windows machine: with `--check` both
    programs came out the same file in two folders. **Not tried:**
    the packaging steps themselves run only at a tag, and none has
    been pushed since; the first release with it will show whether
    they hold. `RELEASE_NOTES.md` is release candidate 17's and does
    not name it; the next release's notes must.

54. **The design paper no longer says custom chips are poor at
    RandomX** (`WHITEPAPER.md`, section 9.1), on Nikola's word of 13
    December 2026 ("Yes, change the sentence in section 9.1"). It
    said RandomX is work "general-purpose processors are good at and
    graphics cards and custom chips are not". Machines built to mine
    it are on sale for Monero (found on 2 December 2026 while the Go
    repository's page of hard questions was written, which says so in
    its question 14), so the paper and that page disagreed. The
    sentence now says graphics cards are poor at it, that such
    machines exist, that as they are they do not mine CVN because of
    the two changed settings the next paragraph gives, and that
    whether one could be adapted is not known. Section 13 already
    called the matter "an observation about current hardware, not a
    guarantee" and is unchanged. No rule and no program changed.
    **Not changed:** the Go repository's copy of the paper, which
    still has the old sentence; `FAIRNESS.md`, which is Nikola's
    and not in git, and repeats the old claim in its part on mining.
    **Not known:** whether any maker has tried to adapt a machine.

55. **A transfer built by `cvn_sign` went into a block, and `/proof`
    showed it there**, on 13 December 2026, on Nikola's word ("Try
    cvn_sign for real on the development network"). What follow-ups
    51 and 52 said was not tried. `cvn_sign new-key` made a key on
    the project's Windows machine (kept in `audit/`, never shown);
    Nikola sent its address 10 CVN from his wallet. A private node of
    `d339620` that does not mine, caught up with the development
    network, gave the address's coin at `/utxos`. `cvn_sign build`
    spent it: 7 CVN to Nikola's mining address, 2.999 CVN back, a fee
    of 0.001 CVN. `cvn_sign verify` and the Go repository's script
    both found the transfer sound. The node took it at
    `POST /transaction` with 201 and "accepted" at 09:21:30 UTC, and
    within 30 seconds it was the second transaction of block 2,742
    (`44b89472…cb813c`, found by the pool), the first transfer on this
    chain that is no reward. A seed gave the same identifier for that
    block. The trial address then held 2.999 CVN. Handed in a second
    time the transfer was refused, 400, "is already on the chain".

    `/proof?height=2742&tx=…` answered 200 with the header, place 1
    of 2, one hash on the path, and the transaction, which was the
    file handed in to the letter. The header's digest was worked out
    again from the answer by a few lines of Python that share nothing
    with the program (leaf, pair, digest, as `transactions_root.rs`
    writes them), and came out the same; with one digit of the
    transaction's digest changed it did not. Asked for the block
    before, the page said 404, "the block at that height holds no
    transaction of that name". A seed, on release candidate 16,
    answers 404 for the path: it has no such page.
    **Not tried:** the header was not hashed again to the block's
    identifier outside the program, nor the transaction to its
    content digest; a proof in a block of many transactions; two or
    more payments, or several coins, on a real chain; Linux. One
    transfer was made, by the one who wrote the program.

56. **The Windows programs of a release need nothing installed, and
    `Check.bat` says whether a machine can run the miner**, on 13
    December 2026, on Nikola's word ("link the Visual C++ runtime
    into the release programs ... add a check.bat that only checks
    and reports"). He had asked whether someone who never installed
    Rust can mine from a package. They can: a package holds built
    programs. But the list of libraries `cvn_miner.exe` asks Windows
    for as it starts, read out of release candidate 17's file, names
    `vcruntime140.dll`, which is not part of Windows; `cvn_sign.exe`
    asked for it too. `cvn_wallet.exe` did not, and neither does the
    fast miner (`xmrig.exe` of `cvn-6.26.0-2`, the file the workflow
    pins) or its driver.

    `tools/build_release.py` now builds the Windows programs with
    `+crt-static`, and after building reads each program's import
    table and stops if a name in it begins `vcruntime`, `msvcp`,
    `msvcr`, `vcomp` or `concrt`. The check was written first and
    stopped on the programs as they were (`b30d1ea`); with the flag
    it passes (`329a101`). The release workflow builds by that
    script, so it has both. Built twice in two folders on the
    project's machine with `--window --check`, each program came out
    the same file: `cvn_miner.exe` `075b7798…555cb`, `cvn_sign.exe`
    `53e5990c…58d7`, `cvn_wallet.exe` `acb59e50…8d69`. `cvn_miner.exe`
    grew by about 170,000 bytes. Its speed test and `cvn_sign
    selftest` ran as before.

    `Check.bat` (`ca54e72`) goes into the Windows package beside the
    launchers. It looks and reports, and installs, downloads and
    changes nothing; `Installation_Guide.md`, section 5, lists what
    it looks at. It starts `cvn_miner.exe` with two different
    networks named, which the program refuses before it opens a file
    or a connection (number 95 in `PARITY.md`), so nothing is started
    by the looking. Tried on the project's machine: a whole package,
    and folders with no fast miner, no miner, a launcher gone, seeds
    that do not answer, one seed of two, a seeds line that had been
    changed by hand, files that are not programs, a folder with a
    blank and brackets in its name, and, with the system folder
    pointed elsewhere, release candidate 17's miner (it says the
    runtime is missing) and the new one (it starts).
    **Not known:** whether GitHub's machine builds the same files as
    the project's. The runtime's code comes from the Visual C++
    build tools of the machine that builds, and their version is not
    pinned as the Windows SDK's is; the next tag is the first trial.
    **Not tried:** any of it on a machine fresh from Windows'
    installer, which is the only real test that nothing is needed;
    Windows 10; `Check.bat` where an antivirus program is stopping a
    file; a library a program asks for only while it runs, which the
    import table does not show. `cvn_wallet.exe` still asks for the
    universal C runtime (`api-ms-win-crt-…`), which Windows 10 and 11
    hold. `RELEASE_NOTES.md` is still release candidate 17's and says
    none of this: the next release's notes must.

57. **A node with no place left for a subscriber says so, and the
    subscriber acts on it**, on 13 December 2026, on Nikola's word
    ("Yes, fix it"), after two trials he asked for the same day.

    *The first trial* ("run simulated miners against a local Rust
    devnet node set up like a seed"). One node of `f7c8c8a` on a
    development network of its own, not mining, and up to 1,200
    stand-ins for private miners, each from an address of its own
    (127.0.B.C), each doing what `uplink.rs` does: subscribe, say
    what it understands, hello every 15 seconds. 600 stayed
    connected (`PLACES`) and every one past that was hung up on at
    once, with nothing said and nothing in the log. Only the first
    256 (`MAX_SUBSCRIBERS`) were sent blocks; the other 344 were
    answered `RELAY_ACK` all the same. The node did not tire: a
    hello was answered in 0.2 thousandths of a second at every
    size, it used under a fifth of one processor thread and 280 MB,
    with a thread to a connection, and a block reached all 256
    within about 10 thousandths of a second.

    *The second* ("Yes, test it"): real nodes in one program, in
    `start_by_hand.rs`'s way, on the test network: a seed, a public
    miner, 255 stand-ins, then a private node that does not mine and
    a private miner, arriving last. With places free both were in
    step with the seed every second of 90. With all 256 taken, each
    wrote "Live block feed open" and was sent nothing. The one that
    does not mine caught up only when its look at the others' chains
    came round, once a minute (`LAG_WATCH_EVERY`): up to 34 blocks
    behind. The miner mined a branch of its own, 39 blocks at that
    network's difficulty, until the look moved it; 7 of the 57
    blocks on the seed's chain were its, against 31 of 57 with
    places free.

    *The mend* (number 173 in `PARITY.md`). Tests first (`ac4e92b`,
    four, failing), then `0df2ace` and `3840684`. A node says
    `RELAY_FEATURES:announce,ask,place`. To one that says `place`, a
    node with no place answers `RELAY_PLACE:none` after its
    `RELAY_ACK`, once, and `RELAY_PLACE:held` when a place is its
    own. A node told `none` says so to its owner in one line, does
    not count the connection as a feed, asks for a place again with
    each hello, and looks at the others' chains every 5 seconds
    while no node pushes it blocks (`lag_watch_is_due`). The second
    trial again, on the mended program: the miner with no place had
    30 of 63 blocks on the seed's chain, and the node that does not
    mine was never more than 7 behind.

    **What is not mended.** Only a node of this release tells, and
    only a node of this release understands: the six seeds run
    release candidate 16, so nothing changes on the development
    network until they are updated. The 256 and the 600 stand as
    they were, and with six seeds and no other public node that is
    256 private miners who are pushed blocks.

    *Decided, 14 December 2026*, by Nikola: "Yes, keep 256 and 600
    for release candidate 18 and leave the miner-past-600 case for
    19." What was put to him: keep both; push to all 600 (not
    measured past 256); raise both (nothing measured past 600, a
    thread to a connection, a seed of one processor); or have a
    miner take a place on two or three seeds and not on all of
    them, which is a change to how seeds are chosen. And for a
    node past the 600th, which is hung up on with nothing said and
    nothing written: leave it; have the node say it is full before
    it hangs up, so that the other tells its owner and looks every
    5 seconds; or have no limit, which is not safe, the 600 being
    what keeps one machine from filling a seed. A private node
    calls every seed (`MAX_UPLINKS` is 8), so the two figures are
    the network's and not a seed's. Read and NOT tried: a node
    with no connection open calls nodes afresh to hand on a block
    it mined (`whom_to_call`), and a full seed hangs up on that
    call like any other, so such a miner's blocks may not get out.
    That is the first thing to try when release candidate 19 takes
    this up.

    *The line that was taken back*, mended the same night (tests
    `7a0472b`, then `cbe4eee`). A node told `none` wrote "Live
    block feed open" first and the line that says otherwise second,
    because the word came after the answer and after the far end's
    `RELAY_FEATURES`. Now a node with no place sends
    `RELAY_PLACE:none` before its own `RELAY_FEATURES`, so it is
    the first thing after `RELAY_ACK`; and a node writes "Live
    block feed open" at the first message after the answer, not at
    the answer, and not at all when that message is the word. A
    connection that ends at the answer still gets the line before
    "closed", as the Go program writes it: the comparison of 1,078
    answers with the Go program found five such and holds again.
    The connection is counted as a feed from the answer on, as
    before; only the line waits. With a far end of an older
    release, or the Go program, the line comes at its next message,
    which is its `RELAY_FEATURES` or its answer to the hello.

    *What the look every 5 seconds costs a seed*, measured the same
    day on Nikola's word ("Can we measure this to make sure the fix
    is not making it worse?"). One node of `da52a3c`, not mining, at
    block 45 of a development network of its own, holding 600
    stand-ins; the 344 it told `RELAY_PLACE:none` each asked its
    download port `GET /tip`, a new connection each time, for 90
    seconds at each pace (`audit/load_test/seed_cost.py`). Nobody
    asking: 0.11 of one processor thread. Once a minute, as before
    the mend (6 asks a second): 0.09. Every 5 seconds, as after it
    (69 a second): 0.10, each answered in 1.3 thousandths of a
    second, the slowest in 8. Every second (344 a second): 0.20,
    the middle answer in 6. All 600 asking, 1,200 a second: 0.41,
    middle 24; about 2,500 a second: 0.70, middle 113. No ask went
    unanswered at any pace, no stand-in was hung up on, and memory
    stayed at 280 MB. So the mend's asking cannot be told from
    none at all, and a seed has room for about forty times as much.
    Not covered: the node was not taking in blocks meanwhile, the
    gate was running on the same machine during the first run, and
    it was loopback, Windows, one machine.

    *Eight hours of it*, the night of 13 to 14 December 2026, while
    Nikola slept (`audit/load_test/soak.py`, `soak.jsonl`). One node
    of `da52a3c`, public, mining with two threads on a development
    network of its own, from block 44 to block 664; 600 stand-ins,
    twenty of them hanging up and coming back every five minutes;
    the 344 without a place asking `/tip` every 5 seconds after a
    quiet quarter of an hour. 1.9 million asks, none unanswered.
    All 600 were connected at every one of the 96 readings, 344 of
    them told `none`, and every block reached all 256 with a place.
    Memory 284 MB at the start and 287 at the end; threads 620 and
    620; handles 1,939 and 1,940. The node used 2.00 processor
    threads with nobody asking and 2.05 with the asking, the two
    being the miner's. The slowest answer in a reading was about a
    quarter of a second most of the time, against 1 to 2
    thousandths for the middle one, and once nearly a second while
    the gate ran on the same machine; why the slowest is that slow
    was not looked into. The middle answer crept from 1.7 to 12
    thousandths over the night: that was the script, not the node,
    since a fresh script against the same node, eight hours up,
    measured 1.4, and one ask alone took 0.4. Four times in the
    night a stand-in's connection ended without the script hanging
    up; the node's log says nothing of them and they were not
    explained.
    **Not tried:** any of it on the development network, on a
    rented server, on Linux, or over a real line: both trials ran
    on the project's machine over loopback, where the limits on the
    web port do not apply. The test network's blocks came every few
    seconds, so its figures say more about branches than the real
    network's 45 seconds would. A node connected to several nodes,
    some with a place for it and some without. A pool.
    `audit/load_test/` holds the stand-ins (`miners.py`), the
    figures and the trial's file.

58. **Three keys can share an address, and two of them spend its
    coins.** Asked for by Nikola on 14 December 2026 ("i would like to
    have 2 signatures done before testnet if thats recommended"; then
    "Yes, two of three"; the design was put to him and he said "Yes,
    approved"). It is a rule of the chain that the Go program does not
    have and will not get, the Go program being about to be frozen. It
    is on the branch `two-of-three`, cut from `eee8b84`, and is in no
    release: release candidate 18 is to be cut without it. *Since then:*
    it is on `main` and goes into release candidate 18 after all, and on
    16 December 2026 Nikola chose that the development network take it
    from block 4,000 ("Yes, at 4,000"), the network then standing at block
    3,815 with no block for some thirty hours. A node built from
    `round4-mends` was first run against that network from its Bitcoin
    block, 979,721, and took all 3,815 blocks and ended on the seeds'
    newest, so nothing else in the release changes which of its blocks
    are valid. Every machine on it must run release candidate 18 before
    block 4,000: one of an earlier release refuses the first block that
    holds such a transfer, and is left behind from there.

    *What it is.* Only two of three; no other numbers. The address
    (`address.rs`): `CVN_`, the first 20 bytes of the SHA-256 hash of
    `CVN shared address v1|` followed by the three public keys in
    rising order with a bar between, and the checksum every address
    has. Rising order means three keys make one address whoever
    writes them down, and no key is there twice. The address looks
    like any other, so anything that pays an address pays it: a
    transfer, a reward, a pool's payout, the Go program. The transfer
    (`transfer.rs`, "Two of three"): version 2; `public_key` holds
    the three keys as the address is made from them; `signature`
    holds three places with a comma between, one for each key in its
    order, two of them a signature of the transfer's identifier by
    that place's key, written as an ordinary transfer writes one
    (lower form only), and the third empty. The sender field holds
    the shared address. Nothing else differs, and no field was added
    to what a node sends or stores. The identifier covers the version
    and the three keys, so what a key signs cannot be read as an
    ordinary transfer or as a transfer of other keys. The longest
    such signature is 260 characters, under the 300 a signature was
    already held to.

    *From a height.* `Network::shared_addresses_from`, beside the
    three heights a network already names. No network names one yet,
    the development network included, and with none named nothing
    about any block or transfer is judged otherwise than before:
    version 2 is refused as a version nobody knows, with the words
    and at the place it was refused before. With a height named, a
    block below it that holds such a transfer breaks a rule
    (`validate_block_transactions`, and `no_chain_could_hold`), and a
    node does not keep one waiting while the next block is below the
    height: it refuses it with words of its own, "transfers from a
    shared address are taken from block N on, and the next block is
    below it; send it again then", holds its sender to nothing, and
    drops one that waits if the chain goes back below the height
    (`waiting.rs`).

    *The wallet's side* (`wallet.rs` in `cvn-core`, `actions.rs` in
    `cvn-wallet`). One holder puts the transfer together from the
    address's coins, with change back to the shared address, and
    signs it; nothing is sent. It travels to a second holder as a
    transfer is written. The second signs and sends. Before a key
    signs, the sender must be the address the three keys make and
    the identifier must be the transfer's own, so that what the
    holder is shown is what the key signs; a transfer remade to pay
    somebody else between the two signatures leaves the first
    signature a signature of something else, and does not pass. A
    key signs once, only a key of the address signs, and a third
    signature is not added.

    *Tests*, written before what they test where that could be done
    (the commits beginning "Tests:"): `crates/cvn-core/tests/
    shared_addresses.rs`, 18, which make the address and the transfer
    by hand from the recipe above and not with the program's own
    functions; one in `crates/cvn-node/tests/waiting_by_hand.rs`; one
    in `crates/cvn-wallet/tests/by_hand.rs`, against a stand-in node.

    *A reviewer read the branch* the same night, with nothing but
    the code (a second session, told to look for ways round the
    rule). It found no way to spend with fewer than two keys, to
    spend an ordinary address's coins, to get such a transfer into a
    block below the height, or to write one transfer two ways; and
    that with no height named every check is made where it was. It
    found two things, both mended with a failing test first. A
    shared address could be made with a "key" that is 128 hex digits
    and no point of the curve: with two such, the coins could never
    be spent, and a mistyped key is no point about half the time.
    Now each of the three must be a point, in the rule and in the
    wallet ("one of these is not a public key"). And the wallet
    program's second step would have signed and sent a transfer
    nobody had signed first, which a node refuses; now it refuses
    it itself. It also raised the 2^80 point below.

    *The menu, the window and `cvn_sign`*, asked for by Nikola on
    14 December 2026 ("build the wallet's menus and window for shared
    addresses next: show my public key, make the address, begin a
    transfer, sign second and send. Then cvn_sign"). All three do the
    same four things, and all three show them only where the network
    has shared addresses, which none has: on every network of today
    the text menu is the Go program's to the letter (its answers file
    still holds), the window shows no new panel, and `cvn_sign`
    refuses to build or sign.

    - *The text menu* (`text.rs`): a line 7, "Shared address (three
      keys, any two sign)", with Exit moved to 8, and under it: show
      my public key; make a shared address from three public keys;
      begin a transfer (first signature); sign a transfer another
      holder began, and send it. Making the address prints the
      address and its *keys line*, the three public keys as the
      address is made from them, and says that every holder must
      keep it: the coins are not spent without it and the address
      alone does not tell it. Beginning writes the half-signed
      transfer to `shared_transfer_<12 characters>.json` beside the
      settings file and sends nothing. Signing second reads that
      file, shows who is paid, how much, the change and the fee, and
      only then asks for a key.
    - *The window* (`window.rs`, `wallet-window`): a panel of the
      same four steps with a key field of its own, which is cleared
      after each use as the other is. Six calls of the Rust
      program's own beside the Go program's seven. The half-signed
      transfer is shown as text to copy, and is written to the same
      file. The second holder pastes it, presses "Show what it
      pays", and the button that signs appears only then; what is
      signed is the text that was shown, not whatever is in the box
      when the button is pressed.
    - *`cvn_sign`*: `public-key FILE`, `shared-address KEY KEY KEY`,
      `build-shared` (as `build`, with `--keys`) and `sign-shared`,
      which says what the transfer pays beside its output.

    A transfer that is not what one holder signed (no signature or
    two, a sender that is not the address its keys make, an
    identifier that is not its own on this network) is shown to
    nobody and no key is asked for it: the menu, the window and
    `cvn_sign` read it with one function
    (`actions::begun_shared_transfer`). Tests: two more in
    `crates/cvn-wallet/tests/by_hand.rs` that walk three holders
    through the menu and through the window's answers; one in
    `wallet-window/src-tauri/src/wiring.rs` that sends the six calls
    through a real window, with an amount and a fee that would show
    if they were swapped on the way; two in
    `crates/cvn-sign/tests/by_hand.rs`.
    **Not tried:** the window's panel has been seen by nobody. It
    is hidden on every network there is, so it was not looked at in
    a running window, only built and tested through its calls. Its
    looks and its words want Nikola's eye before a network has the
    rule.

    *The guides, the white paper and the explorer*, asked for by
    Nikola on 14 December 2026 ("Write shared addresses into the
    guides (EXCHANGE_GUIDE.md and the wallet guide) and the white
    paper, and check how the explorer shows a version-2 transfer.
    Then build renewing and combining for a shared address").
    `EXCHANGE_GUIDE.md`, `Installation_Guide.md` (section 8) and
    `WHITEPAPER.md` (sections 8 and 13) each say what a shared
    address is and, first of all, that no network has it. The white
    paper does not say the test network is to have it: that is not
    decided. The explorer (`cvn_explorer`) reads of a transfer its
    identifier, its coins, what it pays, its date, its fee and
    `witness`, and never `version`, `public_key` or `signature`. So
    it reads and shows a transfer from a shared address as any
    other, "Signed by" the shared address, and nothing on its pages
    says the address is shared or which two keys signed. A test in
    its `src/node.rs` holds that such a transfer is read. Whether
    its page should say more is Nikola's to choose; it would need
    the index made again.

    *Combining and renewing.* Both are one transfer that pays
    nobody: coins of the shared address come back to it as one new
    coin, less the fee (`wallet::build_shared_combine`,
    `build_shared_renewal`). Like any transfer from the address it
    is begun by one holder and sent by another, and the second
    holder is told "Pays nobody" and how much comes back
    (`actions::describe_shared_transfer`). The wallet's actions
    (`start_shared_combine`, `start_shared_renewal`) choose coins as
    the wallet does for a key of one's own (`plan_combine`,
    `plan_renewal`), with two differences. **One transfer a time**,
    200 coins at most, where an ordinary combine or renewal sends
    up to 25: each must be carried to a second holder. And **no
    note is kept** of a renewal with no fee, so the wallet does not
    say when one has not gone through: it did not send it. The text
    menu has two lines more under "Shared address" (5 and 6, Back
    at 7); the window three buttons under its step 3 and a seventh
    call of its own, `shared_transfer_to_itself`; `cvn_sign` a fifth
    command, `renew-shared`, which spends every coin in the file it
    is given. Tests: one more in each of
    `crates/cvn-wallet/tests/by_hand.rs` (the actions),
    the same file (the menu) and `crates/cvn-sign/tests/by_hand.rs`,
    and the window's test of its calls sends the seventh.

    *Giving, and renewing again with a fee*, asked for by Nikola on
    14 December 2026 ("Build giving from a shared address and renew
    again with a fee for one, tests first"). A transfer from a
    shared address can give to another address in addition to the
    amount, looked at as a gift from a key of one's own is, in the
    same order (`giving::build_shared_transfer_with_gift`, which
    shares `gift_payment` with the ordinary builder). The menu asks
    for the gift after the key, as `send` does; the window has two
    gift fields in its step 3, and `shared_transfer_begin` takes
    `giftTo` and `gift`. The second holder is shown the gift as a
    payment like the other: nothing in a transfer says which of two
    payments was the gift. `cvn_sign build-shared` always took
    several `--pay`, so it needed nothing.

    A renewal of a shared address's coins is noted **by the wallet
    that sends it** (`Wallet::complete_shared_transfer`: any
    transfer it sends that pays the shared address alone, with its
    fee, under the shared address in the same record as renewals of
    one's own). **This differs from what was written above** on
    14 December ("no note is kept"): that holds only for the holder
    who began it. Three days on, if a node still lists those coins,
    that wallet offers to begin the renewal again with a fee: the
    small fee, or twice the last one (`start_shared_renewal_again`,
    one transfer of 200 coins at most). It is only begun, and goes
    to another holder as before. The menu offers it under "Renew
    the coins of a shared address" before anything else; the window
    has a fourth button, which sends `again` to
    `shared_transfer_to_itself`. A combining is noted too, since no
    transfer says whether it was a combining or a renewal, and it
    renews as well. If the note cannot be written the transfer is
    sent all the same and nothing is said: the note is only for the
    reminder. With `cvn_sign` a second try is `renew-shared` with
    `--fee`; it keeps no notes at all. Tests: two more of the
    actions and one of the menu in
    `crates/cvn-wallet/tests/by_hand.rs`, and the window's test of
    its calls gives, and asks for a second try where none waits.

    **Not done:** the holder who began a renewal has no reminder of
    one left half-signed; only the wallet that sent one has a note.
    Not tried on any running network: only in tests, on chains in
    memory. No outside review has read it.

    **To be weighed by Nikola before the Testnet:** the address is 20
    bytes of a hash, as every address is. For an ordinary address
    that is ample. For a shared one there is a known weaker point,
    the same as Bitcoin's older shared addresses had: somebody who
    chooses one of the three keys last, and can do about 2^80 hashes
    of work, could look for a set of keys the others agreed to and a
    second set of their own that make the same address. It is far
    out of reach today and needs the attacker to be one of the three
    at the making of the address. A longer address for shared ones
    would close it and would make them look different from other
    addresses, which is the opposite of what was approved. Left as
    approved.

    **Decided and tried, 14 December 2026.** Nikola: the CVN Testnet
    has the rule "from the beginning". `Network::cvn_testnet()` names
    block 1 (`shared_addresses_from: Some(1)`); the development
    network still names none. Test first:
    `the_test_network_takes_shared_addresses_from_its_first_block_and_the_development_network_names_no_height`
    in `crates/cvn-core/tests/shared_addresses.rs`. The same day the
    branch was merged into `main`, and a private development network
    (a copy of the code naming block 6, on ports of its own, no
    seeds) ran it for real: the address made from three keys, paid,
    a transfer begun and signed second with `cvn_sign` and mined in
    block 7; the same through the text wallet with a gift; a
    combining with `renew-shared`. Refused as they should be: a
    transfer before block 6, one with one signature, the same key
    signing twice. The explorer showed each as an ordinary transfer
    signed by the shared address. **Not tried:** the wallet in a
    window against a node; any public network. **Not decided:** the
    Testnet still names no height for the three older rules of the
    Rust program (plain sizes, the published RandomX, the
    transactions' root), which the development network names at 1.

    **Read by a reviewer, 14 December 2026 (the third round, part R9;
    an AI reviewer, as every review so far).** It found no way to
    spend with one key or none, to carry a signature from one network,
    version or transfer to another, or to set two honest nodes against
    each other over a block. What it did find, each checked against
    the code and found true:

    | What | Done |
    |---|---|
    | One identifier, several signings: the identifier is of what is signed, so the three pairs of signers (and a key signing again with another number of its own) give one transfer several sound writings. Two nodes can hold different ones while it waits; a digest of the whole transfer made before it is mined may not be the one `/proof` shows | Kept: it is so for every transfer, and to close it for pairs would change the rule. Said plainly in the white paper and the exchange guide, where the paper had said "one way to write it". Tests: `one_identifier_has_three_pairs_of_signers_and_the_chain_holds_one`, and in the node's test a second signing is "already known" |
    | On the Testnet a size of minus nought gave one transfer two writings, because shared addresses were named and plain sizes were not | Mended: `Network::cvn_testnet()` names block 1 for plain sizes. `the_test_network_wants_sizes_written_plainly_too_and_its_go_form_has_neither_rule` |
    | `Network::named_as_go("cvn_testnet")` gave the Testnet with the new rule | Mended: `Network::cvn_testnet_as_go()`, with neither rule |
    | A second holder was asked for a key before the first signature was checked (nothing could be lost: the finished transfer was refused) | Mended: `shared_signatures_that_stand`, asked by `begun_shared_transfer`. `a_begun_transfer_whose_signature_does_not_stand_is_not_shown_for_signing` |
    | Work done several times over: the three keys read and shown to be points three times in one check; a transfer that came in checked in itself twice; a block below the height had its transfer's signatures checked before it was refused; a length that could never be reached was asked | Mended: the keys are read once (`checked_format`), the door's check is handed on (`check_sound_transfer_against_coins`), the version is asked first in a block, and the dead line is gone. `a_block_below_the_height_is_refused_for_the_version_before_its_coins_are_looked_at` |
    | The count of places made a list of a text that could be all commas | Mended: counted as read |
    | Seven changes to the code that no test noticed (the size, a signature on a coin, the network's name, the fee and a coin's worth in what is signed, the height in `no_chain_could_hold`, and the dead line) | Six have a test each, and each was broken again to see the test fail; the seventh was the dead line, now gone. Also new: a key of noughts and keys with spaces, the length a shared transfer is measured at |

    **Not done of what it named:** no test takes a chain back across
    the height through the keeper (only the waiting table is asked
    with a lower height); none runs the sweep, a renewal and the paid
    fifth of a block on a chain with such transfers. A node that does
    not mine keeps a waiting shared transfer if the chain goes back
    below the height, until it ages out; no block can hold it and no
    rule is touched. A waiting transfer is still checked in itself
    each time a miner chooses for a block, as an ordinary one is and
    as the Go program does.

    **Read by a second reviewer, 15 December 2026 (the third round,
    part R10: the wallets and `cvn_sign`; an AI reviewer).** It found
    no way for a key to leave the program or for coins to be lost.
    What it found, each checked against the code and found true:

    | What | Done |
    |---|---|
    | F-01. A second holder was shown a begun transfer that no node would take: on a network without shared addresses, with a payment to what is no address, a coin listed twice, or coins, payments and fee that do not add up, so that the fee shown was not the fee that would be taken. Nothing said which key had signed, or which three keys the address is made from | Mended: `check_begun_shared_transfer` in `cvn-core` (everything `check_transfer_standalone` checks, with one signature, and that the coins as stated are the payments and the fee together), asked by `begun_shared_transfer`; `describe_shared_transfer` goes on to say "Signed so far: key N of 3" and the three keys. `a_begun_transfer_no_node_would_take_is_not_shown_for_signing` |
    | F-02. The window's "Begin again, with a fee" signed with the fee the wallet proposes while its question said "Fee: 0 CVN" | Mended: with no fee typed nothing is signed and no key is asked for; the answer says the fee the wallet proposes, and the holder types the one they agree to. `the_window_begins_a_renewal_again_only_with_a_fee_that_was_typed` |
    | F-03. `cvn_sign` read a file whole whatever its size | Mended: 8 MiB at most for a list of coins or a transfer, 4096 bytes for a key. `a_file_larger_than_any_this_program_reads_is_refused_unread` |
    | F-04. Private keys left in memory unwiped | Mended where a key is held as text by the wallets: a new key's line is given its room first, a key typed into the text wallet or the window is wiped when whoever asked is done, the window's eight commands wipe the key they were handed, and the bytes a signing key is made from are wiped. No test can see memory, so none was written. **Not done:** `signing_key_from` itself still hands back a `String` (twenty-five tests compare it), the pool's payer (`pool_pay.rs`) holds its key as before, and what the screen's own code (JavaScript) and the operating system keep of a typed key is outside the program |
    | F-05. The text wallet asked a node twice when it began a shared renewal again, so what was signed could differ from what was shown | Mended: `start_shared_renewal_again_of` signs for the coins the holder was shown. `a_shared_renewal_is_begun_again_from_what_was_shown_and_sent_with_no_list_asked_for` |
    | F-06. A node's list naming a coin twice, or a coin with an index below nought or a name over 200 characters, was believed; a first signature was given without the checks the second gets | Mended: `a_chain_could_hold`, and `sign_shared_transfer` asks `check_begun_shared_transfer` at the first signature. `a_list_that_names_a_coin_twice_or_a_coin_none_could_spend_is_not_believed`, and two cases in `a_transfer_changed_between_the_two_signatures_does_not_go_through`. **Kept as the Go wallet has it:** a coin with no name at all (a `null` in the list), which Go's recorded answers count as a coin of nothing; no transfer can spend it |
    | F-07. With a gift, the window asked a holder to agree before the figures were worked out, and the text wallet did not say what leaves in all | Mended: the window asks `GiftPreview` first and refuses half a gift; the text wallet prints "In all:" |
    | F-08. A list of coins was asked for only to find a node to send a completed transfer to, so a node with a list too long, or not to be believed, kept a sound transfer back | Mended: `Nodes::submit_to_any`. A node not reached (or with no such page) is passed over; a refusal is told as given and the transfer is not taken to another node. `a_completed_shared_transfer_goes_to_the_next_node_when_one_is_not_reached` |
    | F-09. `cvn_sign --help` said no network has shared addresses | Mended |

59. **The third round of outside review, parts R11 to R13: the pool,
    the connections, the install scripts, the RandomX engine, the
    built-in miner and the rest of the node.** Read by AI reviewers and
    pasted by Nikola on 15 December 2026; mended the same night on his
    word "please fix all issues", each mend in a commit of its own with a
    test that was seen to fail first, except where the table says no test
    can run. The findings, condensed, are in `audit/out/` (not in this
    repository). No rule of the chain was changed by any of them except
    as follow-up 58's Testnet heights say (part R13, N-04, below).

    **Part R11: the pool, its paying command and pages, the connections,
    and the install scripts.**

    | What | Done |
    |---|---|
    | C-01 (Critical). Past 600 connections a caller was hung up on in silence, so its 5-second look at the others' chains stayed off and a miner's own blocks could stay unsent | Mended: a node that no other pushes blocks to, after a call it made failed or was hung up on, looks for newer blocks every 5 seconds whether or not it was told anything. A word to the caller before the hang-up (`RELAY_PLACE:none`) was tried and taken out again: measured, it reached about 85 callers in 100 and changed nothing the look does not. `a_node_a_full_seed_hangs_up_on_has_lost_a_call_whether_or_not_it_was_told` |
    | C-02 (High). The 256 places for nodes pushed blocks were first come, first served for ever | Mended: a node with a good record that asks when all are taken is given the place of one without, which is told `RELAY_PLACE:none` |
    | W-01 to W-05. The work server: an error from accept ended it; an answer to easier earlier work counted as a share; jobs kept a list of the waiting transfers each; a thread was started before a caller's place was asked; the table of answers without work had no limit; and each share was written to the record at once, under its lock | Mended. Shares that come in the same second are written together, without the record held, and are refused while 20,000 wait to be written; payments and their settling are still written at once. The table of bad work is held to its room; a refusal still in force is never pruned (left) |
    | P-01. The paying command signed what it did not show | Mended: every transfer, its coins and every address it pays are shown before the YES. What was not done at first is done now (15 December 2026, on Nikola's word): the pool's node makes a key beside its record (`pay_port.key`, its user's alone) and keeps it; the command reads it (`--pay-key-file`, or the folder it is run in, refusing a link, no file, or one open to others), and every request and every answer on the pay port carries a proof made with it. The node answers no request without it. Since the fourth round of outside review, part R14 (`PARITY.md` number 188): a request's proof covers the time it was sent, and the node takes it only within 60 seconds of its own clock and only once, keeping in mind the numbers used once it took in that time, at most 4,096 (R14-1: a copy of a proved request was good for ever); it refuses a request without the proof's headers before it reads what it holds (R14-3); it makes the key file its owner's alone on Windows too, and on Linux and macOS uses none that is another user's or open to others (R14-2); and the states of SHA-256 with the key wipe themselves (R14-5). The command signs nothing, and nothing more, on an answer without the node's proof, nor once a signed transfer gets no answer it can read (R14-4), so a stand-in on the port while the node is stopped is given nothing signed; run by the timer, it ends with 0 for a pool that is not running only where nothing listens on the port (R14-3). The pool's install script passes the key to the paying service, checks the file before it changes anything, and starts the paying timer again only once the key is there |
    | P-02 to P-06. The pay port took any host name and any request a web server in front had passed on; a password file was opened twice and read whole; what was typed was not wiped; and the paying command signed change below nought or too small to be a coin, a run that spent one coin twice, and took a transfer as sent whatever the answer | Mended. The password file's mode is checked, not its owner, and on Windows the command says it could not check who may read it |
    | M-01, M-02. A line of the fast miner was matched anywhere in it, so a pool could put words in it; an answer cut off on its way was taken for the whole; "unknown or expired job" was not counted as late; what a miner remembers having said had no limit | Mended |
    | G-01, G-02. `/pool.json?address=` read the record afresh on every request; the page for a person was written for each request, said that the addresses it cannot list are in `pool.json`, and counted every connection as a miner | Mended: answered from the 5-second reading; written once for each reading; the sentence says where they truly are; only connections that have had a share taken count |
    | R-01 to R-04. The record's check, restore and replaced payments | Mended; R-04 by a warning to wait two hours before paying, as the reviewer allowed |
    | D-01 to D-10. The install scripts | Mended (see the exchange guide). Three choices were put to Nikola, and he decided them on 15 December 2026. The paying service runs as a passing user that systemd makes for each run, and systemd hands it the saved key, its password and `pay_port.key` (`DynamicUser=yes`, `LoadCredential=`; the paying command reads them from `CREDENTIALS_DIRECTORY`, `PARITY.md` number 190), on systemd 247 and later; on an older one it runs as root, as before, and the script says so. A timer whose hours cannot be read is kept as it is, not written afresh, and the script says so in capitals with the lines of its schedule and goes on; a timer file that is a link, or no file, stops the run before anything is changed. The seed script does not ask before it stops a Go seed, but says in its first lines, before the download, that it will stop and disable it, and `CVN_KEEP_GO_SEED=1` makes it stop with nothing changed instead |

    **Part R12: the RandomX engine, its code makers and the built-in
    miner.** No Critical or High fault; every side-by-side run matched
    the Go program bit for bit.

    | What | Done |
    |---|---|
    | F-01. The built-in miner's claim was of a height alone and never lowered, so when the newest block gave way to a lower one every block its workers found was thrown away | Mended: the claim is of a height and the block it stands on, and ends once the block is placed or refused. `the_workers_mine_on_when_the_newest_block_gives_way_to_a_lower_one` |
    | F-02. A worker whose block was refused lowered the claim whatever it was by then | Mended: only if it is still its own. `a_worker_whose_block_is_refused_gives_back_its_own_claim_and_no_other` |
    | F-03. A key's programs made into code kept a place where they could be written for as long as they were kept | Mended: they are held for good in memory changed over to run only, and both sights of the other kind are given back (`Runnable::hold_for_good`). Seen failing on Windows; the Linux half is read, not built, here |
    | F-04. No test caught the code maker's setting of the processor dropped, nor tried every instruction with every pair of registers | Mended: two tests (5,824 one-instruction runs over all 41 kinds), each seen to fail on a change made to the code maker |
    | F-05. No Windows unwind table for the made code | Left, as the reviewer asked nothing: the made code calls nothing and never panics |

    **Part R13: the rest of the node.**

    | What | Done |
    |---|---|
    | N-01 (High). 256 addresses (one IPv6 /56) could fill the table of blocks being fetched with false announcements, seeds' included | Mended: in a full table a block that came to nothing gives way first and its address waits 30 seconds, and a seed or an address with a good record is given the place of one that is neither. The limit of 8 blocks for one address is the Go program's recorded figure and is kept |
    | N-02 (High). `/supply` and `/network` decoded the whole newest block on every request, under the figures' lock | Mended: the kept figures are found by the newest block's identifier before any block is read, and an address from outside has an allowance of them |
    | N-03. `xmrig_path` in the settings file ran any path, a shared folder of another machine included, before the banner was checked | Mended: only a whole path on this machine; `--xmrig-path` as before |
    | N-04. The Testnet named no height for the published RandomX or the root of a block's transactions | Mended behind a height (follow-up 58; `PARITY.md` number 176), on Nikola's "fix all" and his to take back |
    | N-05, N-13, N-14. The release check asked GitHub in `--private` too; an answer cut at the limit was taken for the list; `CVN_NO_RELEASE_CHECK=0` turned it off | Mended |
    | N-06, N-15, N-24. `/network`'s speed was N/(N-1) too high; the next halving was one epoch out at an epoch's last block; what sweeps set aside stayed as it was after a count that could not finish | Mended; the last is now given as unknown until a count finishes |
    | N-07. The router was left passing ports in six cases | Mended: (a) a first port is given back when the second is refused, by all three ways; (b) the end is listened for from before the router is first asked; (c) it is heard between the steps of asking and in each wait; (d) the two ports are given back at the same time; (f) a node that falls over gives them back before it ends with 2. (e) A node whose terminal is closed gives them back on Linux; on macOS and the BSDs it would take the `libc` crate there, and no release is built for them (left). The Linux half is read, not built, here |
    | N-08, N-09, N-16. A restore that could make neither move left nothing to stop an empty chain; a backup was read three times and could be changed between; working files were written through a link already lying under their name | Mended: `.restoring` is kept until the old chain is back; the backup is read once into its copy, which is what is checked and put in place, and refused if its size or time changed meanwhile; working files are made new. **Left:** `StoredChain::snapshot_to` opens `.writing` again with create and truncate a moment after it is made new |
    | N-10, N-17, N-18. An unreadable settings file was taken as none; the list of nodes in it had no form and no limit, and a bare name stood in for the seeds; a node on the machine's own link was called; `"mining": false` was passed over; saving a mining address read the file whole and wrote it in place | Mended: the start stops on an unreadable file; each listed node is HOST:PORT, at most 64; link-local and unspecified addresses are not called (a name is called wherever it leads); `false` switches mining off; the address is saved by a new file moved into place |
    | N-19. `--pool-mine` takes 127.0.0.1, an address of the home network, or 169.254.169.254 | Mended on Nikola's design (`PARITY.md` number 189): an address where no pool can be (the machine's own link, no address, one many machines listen on together, 255.255.255.255), or a name that stands for one when looked up once at the start, is refused before anything starts, with the answer 3; a pool on this computer or the owner's own network is mined at, and named so in one line. `a_pool_at_an_address_where_no_pool_can_be_is_refused_before_anything_starts` and two more in `start_by_hand.rs` |
    | N-20 to N-23. The release's outer packages were not the same twice; delay-loaded libraries were not looked at; `grep -q` read a dot in the tag as anything; a blank in the build folder skipped the remapping of paths with a warning | Mended. The Linux packing step names bash, so a tar that fails is not packed by gzip. No test runs the release workflow: read by hand |

    **How it was checked:** the whole gate on the joined branch
    `round3-mends` (format, both lints, every test, and the program beside
    the Go program for one command). Not run here: anything built for
    Linux (the code that only Linux builds is read, not compiled), Miri
    and the sanitizers, and anything on a live network.

60. **The fourth round of outside review, parts R14 to R16: what changed
    on 15 December 2026.** Read by three AI reviewers in conversations of
    their own on 15 and 16 December 2026, each finding checked against the
    code by a second reader, and mended on Nikola's word "Yes, build them",
    each mend in a commit of its own with a test seen to fail first, except
    where the table says none can. 19 findings: three Medium, the rest Low
    or words only, and one more (X-1) found while checking. None lets coins
    be taken, and no rule of the chain was changed. The findings are in
    `audit/out/` (not in this repository).

    | What | Done |
    |---|---|
    | R14-1 to R14-6. The pay port's proofs: a proved request was good for ever; the key file was open to all on Windows and not looked at once made; a full port was taken for a pool not running; the command signed on after a transfer got no answer; the key's states were not wiped; no test tried a request twice or an answer proved for another | Mended (follow-up 59, P-01; `PARITY.md` number 188). The request's proof is now `CVN pay request v2` and covers its time, so the node and the command must come from one release. **Left:** a request caught by a program holding the port can be given to the node once within its 60 seconds; a key file made on Windows by an earlier release keeps the rights it took from its folder. The `zeroize` feature of `sha2` wipes every SHA-256 state the program drops, the block hashes of mining included: about a hundred bytes written for each, not measured |
    | R15 L-1 to E-1. A name that a machine on the owner's own network answers for with an IPv6 link-local number beside another was refused; the comments gave cloud addresses as the reason for a rule that does not refuse them all; `PARITY.md` said more of the IPv6 form than the code does; three helpers had no tests | Mended (`PARITY.md` number 189): such a number is passed over when the name stands for another a pool can be at. 100.100.100.200 and fd00:ec2::254 are kept as mined at, since real pools use their ranges, and a test says so |
    | R16 F-1 to F-9, X-1. The pool's install script: an upgrade from the root form started the paying timer again on a service never run; the closing lines said the timer was on when the run had left it off, and took a `static` timer for an enabled one; a kept timer's schedule was read from any section; the paying service had no time limit, so a FIFO at `pay_port.key` held it for ever; the version was the program's, not the running systemd's; the password file was not looked at; a missing key's 243 was not said; the seed script looked for a Go seed once, before the download; the command read handed files by the name given, not the folder it judged; a test did not see a folder others may write but not enter | Mended. The upgrade leaves the timer stopped and says in capitals to run the paying service once by hand; the closing lines say the timer is on only when it is enabled, running and not left stopped; `TimeoutStartSec=30min`; `systemctl show --property=Version`; the seed script looks again just before it writes the service, counting a seed starting or stopping as on (`PARITY.md` number 190). Tried with the scripts cut apart and a made-up `systemctl`, and by trial runs; none on a server |

    **How it was checked:** each part on its own branch with its crates'
    tests, format and lint; then the whole gate on the joined branch
    `round4-mends`. Not run here: anything built for Linux, systemd itself,
    and anything on a live network.

61. **A machine mining at a pool on Windows said "Accepted Shares 0" for
    hours while the pool took its shares.** Seen on Melbourne on
    16 December 2026: the pool's page credited the address with every
    block's work, and the line printed now and then never counted one. On
    Windows the fast miner ends each line it writes into a pipe with
    "\r\r\n" (seen byte by byte with the release's own `xmrig.exe`). The
    program took off the "\n" and one "\r", so a share's line ended in
    "ms)\r" and was read as no share. The speed line, read more loosely,
    was counted, which is why the speed showed. Mended on 16 December 2026:
    every carriage return at the end of a line is taken off, in the pool
    miner's reader and in the fast miner's (`pool_mine.rs` and
    `fast_miner.rs` in `start`), with a test seen to fail first
    (`a_share_on_a_line_ended_with_two_carriage_returns_is_counted`).
    `PARITY.md` number 191. Only what is shown was wrong: the pool's own
    record of shares, and so its payments, never depended on it.

62. **A machine mining at a pool was told the network has no seeds and to
    start every machine with `--seeds`.** Seen on Melbourne on
    16 December 2026 with `--pool-mine` on the development network: no
    node is started there, so the advice could only mislead a tester.
    Mended the same day with a test seen to fail first: the line is left
    out when the machine is to mine at a pool. `PARITY.md` number 192.

63. **The project's pool took about 1.5 seconds to answer a share.**
    Measured on 17 December 2026 from the project's machine: a request
    that needs no work was answered in about 215 ms (the way there and
    back), and a share without the work, refused before anything is
    recorded, in about 1,600 ms. So about 1.38 seconds a share went on the
    one RandomX hash that checks it. The pool's server has one core (AMD
    EPYC-Milan) and 3.4 GB. The engine's own `speed` example, on the
    project's machine: 357 ms a hash, 364 ms of it the 16,384 items of the
    dataset made from the key's memory. The key's programs made into the
    processor's own code (`made_items.rs` in `cvn-randomx`) were used only
    for proofs worked out ahead in a download, so a share, asked for
    alone, never had them. Mended the same day, with a test seen to fail
    first (`a_share_with_the_work_is_taken_on_the_quick_answer_alone`):
    a share is checked first with the code, and taken on that answer
    where it carries the work; one that it finds short is checked again
    the plain way before it is refused
    (`a_share_the_quick_way_finds_short_is_checked_the_plain_way_before_it_is_refused`).
    One share on the project's machine: 60 ms so, against 372 ms, the
    same hash. Not yet measured on the pool's server. A block one of the
    pool's miners finds is still judged by the chain the plain way, as is
    every block that comes from the network. `PARITY.md` number 193.

64. **Release candidate 20 worked a pool's block out twice.** Found on
    17 December 2026, after it was tagged, from Melbourne's figures on
    release candidate 19: 366 shares taken and 25 too late in about two
    and a half hours, 6.4%, with a block every 36 seconds or so, all of
    them Melbourne's. That many too late means about 2.3 seconds after
    each block in which a share sent comes too late, most of it the pool
    checking the share that found the block while the miner's next shares
    wait behind it on the same connection. In release candidate 19 the
    block's proof was then found among the answers kept from the share's
    check. Follow-up 63 keeps no answer worked out the quick way, so in
    release candidate 20 the block's proof was worked out again the plain
    way: a share that found a block took 0.2 seconds and then 1.4 more,
    longer than before. Mended the same day, with a test seen to fail
    first (`a_block_found_on_a_quick_answer_is_placed_without_working_it_out_again`):
    a quick answer that meets the block's difficulty is kept, as the
    answers worked out ahead for a download are, and only such an answer.
    A share that finds a block should now take about 0.2 seconds on the
    pool. Not yet measured there. `PARITY.md` number 194.

65. **The window's shared-address panel did not say where a key goes.**
    Found on 17 December 2026, the first time the panel was used against
    the development network (Melbourne, release candidate 21): steps 3
    and 4 sign with the key typed in the one field at the top of the
    panel, far above them, and an empty field was refused with "Enter
    the private key you are signing with.", which named no field. Nikola
    had to ask where. Mended the same day, with a test seen to fail first
    (`the_shared_panel_says_where_its_key_goes` in `wiring.rs`): the
    refusal says the key goes in the field at the top of the panel and
    puts the cursor there; the field says it is for steps 1, 3 and 4 and
    is cleared after each use; steps 3 and 4 each say whose key they sign
    with and where it goes. Wording only: nothing is signed or sent
    otherwise. The trial itself went well: keys two and three sent
    `TX_0378010c…` and keys three and one combined the address's coins in
    `TX_362de50e…`. `PARITY.md` number 195.

66. **`proofs.rs` was a binary file to git.** Found on 17 December 2026
    while the fifth round of outside review was written: a raw NUL byte
    stood inside a character literal (`name.replace('<NUL>', "")` in
    `with_workers_named`). It compiled the same as `'\0'`, but git and
    GitHub took the file for binary and showed no difference in it, so
    the commits of release candidates 20 and 21 showed nothing of the
    file that held most of their change. Written as `'\0'`; the program
    is unchanged. A test seen to fail first
    (`crates/cvn-node/tests/source_text.rs`) holds every Rust file of the
    workspace to plain text: no control byte but tab and line ends.
    No `PARITY.md` row: nothing the program does changed.

67. **A pool placed a block on the quick answer alone.** Found by the
    fifth round of outside review on 17 December 2026 (part R17, F-2), in
    what follow-up 64 had added to release candidate 21: a quick answer
    that met the block's difficulty was kept as the block's proof. Had the
    code made of a key's programs ever given a wrong answer, the pool
    would have placed a block without the work, been refused by every
    other node, mined on, and paid out of it. No wrong answer has been
    seen. Mended the same day, with tests seen to fail first
    (`a_block_the_quick_way_alone_believes_in_is_not_placed`,
    `a_share_that_finds_a_block_is_answered_before_the_block_is_checked_the_plain_way`):
    `keep_for_a_block` is gone, and the block is checked the plain way on
    a thread of its own. The miner is answered meanwhile and its next
    shares do not wait, so the late shares of follow-up 64 do not come
    back. The price is that the block goes out later by one plain check,
    about 1.4 seconds on the project's pool. `PARITY.md` number 196.

68. **A quick answer could refuse a share, or lose a block without a
    word.** Found by the fifth round of outside review on 17 December 2026
    (part R17, F-3 and F-1). Both need the code made of a key's programs
    to give a wrong answer, which has not been seen; both broke the rule
    that only the plain way refuses. F-3: the quick answer was held
    against what the work asked, and the share then refused on it for
    falling short of what the miner is asked for now. It is held against
    the greater of the two. F-1: a quick answer good enough for a share
    and wrongly short of the block's difficulty let the block go. Checking
    every share the plain way would undo follow-up 63, so the pool now
    reads the hash the miner sends with its nonce, and checks the plain
    way where the two disagree about a block. What is left: a miner that
    sends no hash, or whose own hash is wrong in the same way, can still
    lose a block to a wrong quick answer; it is paid for the share. Tests
    seen to fail first
    (`a_quick_answer_short_of_what_the_miner_is_asked_for_now_refuses_nothing`,
    `a_block_the_miner_claims_and_the_quick_way_misses_is_checked_the_plain_way`,
    `what_a_miner_claims_is_not_believed`). `PARITY.md` numbers 197 and
    198.

69. **Without the code, a share without the work was worked out twice.**
    Found by the fifth round of outside review on 17 December 2026 (part
    R17, F-4). With `CVN_NO_JIT`, on a processor no code is made for, or
    for a key whose programs cannot be made into code, the quick check
    fell back to the plain way without saying so, and a share it found
    short was worked out the plain way again: twice the cost for an
    answer that costs its sender nothing. An engine now says when it has
    no quick way (`RandomX::hash_quick`), and the share is worked out
    once; one that finds a block has its block placed on that hash. A test
    seen to fail first (`without_a_quick_way_every_share_is_worked_out_once`).
    It also answers two points of F-5: the quick way gives one hash or
    none, so no list is taken apart unlooked at. The third, that the code
    is made anew for each share, is left: making it takes some tens of
    millionths of a second, against some tens of thousandths for the hash.
    No `PARITY.md` row: no answer is changed.

70. **A few addresses could have a pool check proofs without end.** Found
    by the fifth round of outside review on 17 December 2026 (part R17,
    F-4); the Go program has the same shape. An address may hold 32
    connections, each with a thread of its own, and an answer without the
    work costs its sender nothing and the pool a quick check and a plain
    one, about 1.8 seconds of the one core of the project's pool. Nothing
    held how many were checked at once, and an address refused for a
    while went on being served on the connections it had. Now as many are
    checked at once as the node may use cores, the addresses take turns,
    and a refusal ends the connections an address holds. One miner that
    sends bad answers so ends the mining of every miner behind the same
    address, for ten minutes, where before it only kept them from coming
    back. Still true: somebody with very many addresses can keep a pool
    of one core busy, each address having 100 such answers before it is
    refused. Tests seen to fail first
    (`an_address_refused_for_a_while_is_refused_on_the_connections_it_holds`,
    `no_more_shares_are_checked_at_once_than_the_node_may_use_cores`).
    `PARITY.md` numbers 199 and 200.

71. **What the tests of the quick share check did not hold.** The fifth
    round of outside review (17 December 2026, part R17, F-6) put faults
    into the check that no test saw, and no test ran it with the real
    engine. Two of the four faults were in code that follow-ups 67 and 69
    took out. Now held: the quick way is asked for the published hash or
    the Go program's as the height calls for
    (`the_quick_way_is_asked_for_the_hash_of_the_blocks_height`); a share
    is looked at again when its turn comes
    (`a_share_is_looked_at_again_when_its_turn_comes`); and a pool with
    the program's own engine, code and all, agrees about every nonce with
    a miner that works its hashes out for itself, up to a block placed
    (`pool_tests.rs` in `cvn-miner`). Each was seen to fail with the fault
    it is for put in. No `PARITY.md` row: the program is unchanged.

72. **Release candidate 22 lost about one block in twenty to its own
    later placing.** Seen on the project's pool on 17 December 2026, in
    the first hour of release candidate 22 with two miners: 5 blocks were
    found on work whose place another of the pool's own blocks took
    before they could be placed, beside 103 that were. On release
    candidate 21, with the same two miners, it was 2 beside about 1,380.
    Follow-up 67 has a block checked the plain way before it is placed,
    1.4 seconds on that server, and the miners work on the old block
    meanwhile. Where two were found in that time both were checked at
    once on the one core: of the four that could be timed, each was let go
    three seconds after the other was found. Nobody was paid wrongly, since
    the share counts and every block placed pays in full, but the work is
    lost, and on a network with other miners their blocks would win in
    that time. Mended in part the same day, with a test seen to fail first
    (`of_two_blocks_found_on_the_same_work_one_is_checked_and_placed`):
    one block is checked at a time, and one whose place is taken is let
    go unchecked. What is left is the 1.4 seconds of the one check. Not
    yet measured on the pool. `PARITY.md` number 201.

73. **The plain check of one proof takes a little over half the time it
    did.** It is what a found block waits for (follow-up 72), and nearly
    all of it is working out the 16,384 items of the dataset a hash reads.
    Two things are changed, and neither makes code while it runs, so the
    plain way stays the one that rests on nothing but this program's own
    source. Which item a run of the program reads next is settled before
    it reads this one, so the two are worked out together (`run_program`
    in `vm.rs`). And the steps an item is made of are looked at two at a
    time, in a table of every kind after every kind (`TwoSteps` in
    `superscalar.rs`). On the project's Windows machine, old and new run in
    turn four times: one hash 350 ms before and about 200 after; four side by
    side 161 and 149 each; eight side by side 140 and 131 each. The
    twenty hashes timed are the same before and after. A new test holds
    each of the hundred pairs to the two steps done one at a time; the
    tests there were hold the items and the hashes. Not yet measured on
    the pool's server. No `PARITY.md` row: every answer is unchanged.

74. **The CVN Testnet has a start: Bitcoin block 982,000.** Named on
    20 December 2026 on Nikola's word, with Bitcoin at block 980,867 and
    that block looked for on 28 December, most likely between 00:00 and
    05:00 UTC. The earliest date its header may carry is 20 December
    2026, 00:00 UTC, the day the height was named, and on purpose not the
    day it is looked for: a header that carries an earlier date is
    refused for good (`use_anchor_header` in `genesis.rs`), so a date
    near the start would leave the network with no start at all had
    Bitcoin run ahead. Tests written first and seen to fail
    (`testnet_start.rs` in `cvn-core`): the height and the date under
    every name of the network, a real Bitcoin header of the evening before
    refused and one of the day taken, the first block dated two hours
    before it, and the network as the Go program has it still without a
    start. Five tests of the start (`start.rs` and `start_by_hand.rs`
    in `cvn-node`) held the Rust program to the Go program's answer
    there, "has not been scheduled yet", and failed: the Go program's
    answers in `vectors/start.json` are left as they are, the two tests
    held to them count the cases of the CVN Testnet and say what
    differs, and a new test holds what the Rust program does in each
    (a node that does not mine is started and waits; `--show-genesis`
    says which block is waited for). A backup command refused with the
    start is now tried with a Bitcoin header that is none. The headers a node follows still begin at block 975,744, and
    the starting difficulty is still 2,500,000: both were left as they
    are on 17 December. **Not seen anywhere but in tests:** a node
    waiting for a Bitcoin block and starting by itself on a server, which
    is what the rehearsal on the development network is for. `PARITY.md`
    number 202.

75. **A Windows package is for the CVN Testnet, and there are two of
    them.** On Nikola's word, 20 December 2026, after release candidate
    24 unpacked into an ordinary folder brought Windows Defender's
    warning about the fast miner. `LaunchMinerDevnet.bat` and
    `LaunchWalletDevnet.bat` are gone; `LaunchMinerPool.bat` asks for no
    network (the CVN Testnet, unless one is given or was kept by an
    earlier release); `Check.bat` holds the six seeds itself and asks
    them on port 18080, and before 28 December 2026 counts none
    answering as a note and no problem. The release workflow packs
    `cvn_rust_windows.zip` as before and
    `cvn_rust_windows_no_fast_miner.zip`, the same folder without
    `xmrig-cvn`, and sums, publishes and signs both. A test written
    first and seen to fail holds these (`windows_launchers.rs` in
    `cvn-net`): the seeds in `Check.bat` are the program's, no launcher
    names the development network, and the workflow names both
    packages. `Check.bat` was run once on the project's machine, in a
    folder without the fast miner, eight days before the start: every
    line as meant, answer 0. **Not tried:** the workflow's new steps
    (they run on a tag alone), `Check.bat` against seeds that answer,
    `LaunchMinerPool.bat` without its question, and whether Defender
    is silent about the package without the fast miner on a machine
    not the project's. No `PARITY.md` row: no program is changed.

### After the change-over, and not before

None of these is a rule of the chain, and none is done while porting. The
first four change what nodes say to each other, and wait on Nikola's
decision of 3 December 2026 (see "What waits until the Go program is
frozen"). The other nine were found while the public pages were written,
and handed to this port in a note so that each is mended once, on purpose.
The last was found in a trial of the port.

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
   today. Done on 13 December 2026: follow-up 49.
8. A node does not tell its owner that a newer release exists, and does
   not tell other nodes which release it runs. The first half is done
   (follow-up 44); the second waits.
9. A release that carries a rule change does not count down to its height.
10. A node left behind by a rule change is told only in part: not which
    release to install, and nothing when a change only forbids something.
11. A node that does not mine never drops a waiting transfer for its age.
    Whether to drop by age everywhere is a question, not a decision.
12. Nothing signs a transfer unattended, so an exchange has only an
    example script. A small signing program is wanted.
13. A pool's figures under the names trackers read (`/pool/stats.json`).
    Done on 13 December 2026: follow-up 42.
14. **A node does not close the ports it had the router open.** It asks
    for an hour and renews every twenty minutes, and a router is trusted
    to let the hour run out once the node is gone. Nikola's router did
    not (follow-up 19): the ports stayed passed to his machine for hours
    after the node had stopped, and any node knowing the address could
    call whatever was started there next. Wanted: on an orderly stop,
    ask the router to close them. Found on 6 December 2026; the Go
    program is the same, so it is no part of the port. Done on
    13 December 2026, and not yet tried against that router:
    follow-up 41.

Decisions of Nikola's that touch the program's words and guides, to be
used when the Rust program comes to say them: exchanges are advised to
wait 100 blocks; `/peers` stays public and lists only seeds; the ticker
stays CVN; the seeds are six rented servers; and the statement "From the
maintainer" is the one in the Go README as changed on 3 December 2026.

Done since this list was first written, all on 2 December 2026: a block for
the newest block's own place and taking blocks off again; the three weak Go
tests strengthened; RandomX in its checking form; and storage.
