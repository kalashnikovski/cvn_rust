# Adding Covenant Standard (CVN) to an exchange: the Rust node

This guide is for the engineers of an exchange, or of any service that takes CVN in and pays it out for other people, and who want to know what the Rust node answers.

> **This program has had test releases only, and no exchange should rely on it yet.** Since 11 December 2026 the development network is run by this program alone, and the CVN Testnet has not started. The Go program's guide is [EXCHANGE_GUIDE.md in the Go repository](https://github.com/kalashnikovski/cvn_node/blob/main/EXCHANGE_GUIDE.md), and it is the one to follow. This guide says which of the Go guide's calls the Rust node answers, how it answers them, and what is different. It describes the code as it stands. Coins on a test network have no value: do not list or sell them.

The Rust node is built to give the same answers as the Go node. The rules of the chain (addresses, amounts, the identifier and signature of a transfer, fees, the seven-year rule) are the Go program's, and a test holds each of them to answers the Go program gave ([PARITY.md](PARITY.md) says what must match). So the **Go guide's sections 3 (addresses), 6.1 to 6.4 (the coins, the transfer, its identifier and signature), 7 (the seven-year rule) and 8 (amounts)** apply here word for word, and are not copied here. The Go repository also holds `exchange_example.py`, a working example of building and signing a transfer: https://github.com/kalashnikovski/cvn_node/blob/main/exchange_example.py. It is not copied into this repository.

---

## 1. Running the node

How to build it is in [Installation_Guide.md](Installation_Guide.md). To run a node that does not mine and is not announced to other nodes (typed in the folder that holds the program; on Windows write `.\cvn_miner.exe` in place of `./cvn_miner`, here and below):

```sh
./cvn_miner --network cvn_testnet --no-mining --private
```

A private node takes its chain from the network's seeds and from any node you name with `--connect HOST`. Use `--network devnet` and the lines of "Joining the development network" in the Installation guide for the development network.

| | CVN Testnet | Development network |
|---|---|---|
| Name, as the program and every signature use it | `cvn_testnet` | `devnet` |
| Node to node | port 18080 | port 28080 |
| HTTP: blocks, coins, handing in transfers | port 18081 | port 28081 |
| HTTP: the status page | port 18082 | port 28082 |

**Keep the HTTP ports to yourself.** They need no password, because everything they give out is public and a node signs nothing. But some answers are costly to make. The Rust node opens these ports on **every address of the machine**, and has no option to open them on one address only, so close them in the machine's firewall to everything but your own machines.

To set a node up as a service on a Linux server, `deploy/install_seed.sh` (a seed) and `deploy/install_pool.sh` (a pool) do it from a release's package; `deploy/README.md` says how, and what has not been tried. There is no `update_seed.sh`: running `install_seed.sh` again with a newer tag is the update. `--show-genesis` is there: `./cvn_miner --network NAME --show-genesis` prints the Bitcoin block the network started from and the identifier of its first block, to compare with `GET /blockhash?height=0`.

**Is your node in step?** As in the Go guide's section 2: ask `GET /tip` on your node and on two nodes you do not run, compare the heights, then ask each `GET /blockhash?height=H` for a height a few blocks below the lowest, and stop crediting deposits if the identifiers differ. A node that has been left on a dead branch says so in a line that starts `[REORG LIMIT]` and keeps its chain: stop it, delete its chain file and start it again.

---

## 2. What the node answers

All of these are `GET` unless said, on the HTTP port above. Answers are JSON, one object on a line. Names and amounts are as in the Go guide: an amount is a whole number of units, and 1 CVN is 100,000,000 units.

| Page | What it answers |
|---|---|
| `/tip` | `{"block_hash", "current_height", "timestamp", "total_work"}`: the newest block, in short |
| `/block` | The newest block in full: its identifier, height, date and transactions, with `total_work`, `vault_units`, `held_units`, and `races`, `races_blocks` and `races_since`, which count heights at which this node saw two blocks compete since it started |
| `/blockhash?height=H` | `{"hash", "height"}` for the block at height H. 400 if H is not a whole number from nought up. 404 if the node has no block there |
| `/blocks/batch?start=N` | A list of whole blocks from height N on: at most 512, fewer when they add up to about 4 MiB. `null` when there are none. 400 if N is not a whole number from nought up |
| `/utxos?address=A` | The unspent coins of one address, largest first: `tx_id`, `output_index`, `amount`, `sweep_at`, and `held_units` where there is one. A coin that a waiting transfer already spends is left out |
| `/audit?address=A` | `{"account_status", "address", "balance", "balance_units", "exists"}`. Use `balance_units`: `balance` is a floating-point figure for display. 400 if no address is given |
| `POST /transaction` | Hands in a signed transfer (section 4) |
| `/proof?height=H&tx=ID` | That a transaction is in the block at a height, for one who does not hold the block: `{"height", "block_hash", "tip_height", "header", "tx_id", "content_digest", "place", "count", "path", "transaction"}`. It shows what is in a block, not that the block is in the chain. Only on a network whose blocks carry a root of their transactions (the development network and the CVN Testnet; 404 elsewhere), and from the release after release candidate 17 |
| `/addresses` | Every address with a balance. It reads every coin, at most once every few seconds |
| `/peers` | The network's seeds, and nothing else |
| `/supply` | `{"height", "time", "issued_units", "issued", "vault_units", "vault", "set_aside_units", "set_aside", "circulating_units", "circulating", "max_units", "max"}` as of the newest block. Each amount is given twice: in whole units, and as a text in CVN. Issued is what the reward schedule has issued through that block. Circulating is issued less the vault, which has no owner and no key. What sweeps have set aside is still its owners' and is part of what circulates. `set_aside_units` and `set_aside` are `null` when the node could not count its balances at the last block that moved coins; they are figures again once it has. Since the release after release candidate 17; the Go node has no such page |
| `/supply/circulating`, `/supply/total`, `/supply/max` | One JSON number in CVN and nothing else: what circulates, what has been issued, and the most there will ever be |
| `/network` | `{"network", "algorithm", "height", "block_hash", "time", "difficulty", "hashrate", "hashrate_blocks", "target_block_seconds", "average_block_seconds", "reward_units", "reward", "vault_payout_units", "next_halving_height", "blocks_per_day"}`. `difficulty` is the newest block's, and is the number of hashes a block takes on average. `hashrate` is in hashes a second: the difficulties of the newest blocks added up, but the oldest's, over the seconds from the oldest of them to the newest. That is 120 blocks at the most (`hashrate_blocks` says how many, the oldest among them), and never the network's first block. `reward` is what the next block issues, new coins only; `vault_payout_units` is what the vault adds to it. `next_halving_height` is the first height after the newest block that issues half, which is the next block itself when that block begins a new epoch, or nought when there is none to come. Since the release after release candidate 17 |
| `/` | A block explorer page, if the file `explorer.html` is in the folder the node was started in or beside the program. It is in this repository and, from the release after release candidate 16, in every package beside the program. Without it the page is one line that gives the height |
| `/pool`, `/pool.json`, `/pool/stats.json` | They say this node is not a pool |
| `/status` on the status port | `{"height", "miner_address", "races", "races_blocks", "races_since", "status": "ONLINE", "tip_hash"}`. `miner_address` is filled in only for a request from the node's own machine |

Any other path is answered `404 page not found`. Any page that only reads, asked with a method other than `GET` or `HEAD`, is answered 405 with an `Allow` header. (The Go node answers `POST /tip` like `GET /tip`; the Rust node does not. Every program the project knows of asks with `GET`.)

**Limits you will meet.**

- `/utxos` makes a list by reading every unspent coin on the chain, so a caller is allowed ten in quick succession and then one every two seconds. Past that the node answers 429, "too many requests for coins from this address; try again in a few seconds". It makes four such lists at once at most: past that, 503, "the node is busy listing coins for others; try again in a moment". Do not use it to watch thousands of deposit addresses.
- `/supply`, `/supply/circulating`, `/supply/total` and `/network` are worked out once for each block and kept. An address may ask for them twenty times in quick succession and then once a second; past that the node answers 429, "too many requests for the network's figures from this address; try again in a few seconds". `/supply/max` never changes and has no limit. A program on the node's own machine has no limit.
- Read deposits from blocks, as the Go guide's section 4 describes: `/blocks/batch` from the height after the last block you have read, checking that each block names the one before it as its `prev_hash`, and walking back with `/blockhash` when it does not.
- A block's first transaction is its reward, with no inputs. A deposit can arrive in it.

---

## 3. When a deposit is final

The Go guide's section 5 holds. The Rust node does what the Go node does:

- It will not replace more than 100 of its own most recent blocks, however much work a competing chain shows ([PARITY.md](PARITY.md), "How much of its own chain a node may replace").
- The blocks it downloads when it starts are not counted until the download is settled, and it says when: a line that ends "the same chain as this one, up to block #N".

So the project's advice is the Go guide's: credit a deposit when 100 blocks stand on top of its block, and, after every start of your node, wait for that line first. The Rust node has not run beside a real exchange, and this program has had test releases only, so treat this as advice for trying it and not as a promise.

### What `/proof` shows, and what it does not

`/proof` shows one thing: that a transaction is in a block with the header given. Its path joins the transaction's digest to the digest written in that header, and the header hashes to the block's identifier. It does **not** show that the block was mined with any work, that the block is on the chain the network follows, or that the transaction is one the rules take. `tip_height` is what the node says and proves nothing. So an exchange that trusts `/proof` alone, with no chain of its own, can lose coins in four ways:

1. **A made-up block.** Over plain HTTP, anything between you and a node you do not run can answer for it: a header, a deposit in it and a `tip_height` a hundred above, all made up at no cost. Making up the work as well costs as much as mining it.
2. **A block that was replaced.** A proof stays true after its block has been replaced by another branch. The transaction may then be in no block of the chain.
3. **A transfer the rules refuse.** A miner can put a transfer that spends coins it has no key for, or that do not exist, in a block of its own. Every full node refuses that block, and the proof of the transfer is as good as any other.
4. **Another transaction.** The answer gives `content_digest` and `transaction` both. If you check the path against the `content_digest` you were handed, and do not work the digest out from the transaction yourself, you can be shown one transaction and credited for another.

What to do:

- **Keep your own node** (section 1) and read deposits from its blocks (section 2), which checks every rule and every block's work. Or, if you rely on `/proof`, **check the headers yourself**: every header from the network's first block, each naming the one before and each with its work, and find the proof's block among them.
- **Wait for confirmations** on that chain, not for the `tip_height` you were handed: the project's advice is 100 blocks on top of the deposit's block, as above.
- **Work the digest out from `transaction` itself**, as a node does (`content_digest` in `cvn-core`, `transfer.rs`: of every stored field, the signatures included), check the path against that, and credit the payments of that transaction and no other.

---

## 4. Sending a transfer

Build and sign it yourself as the Go guide's section 6 says, and hand it in:

```
curl -X POST -H "Content-Type: application/json" --data @transfer.json http://127.0.0.1:18081/transaction
```

(28081 on the development network.) The Rust node never signs for you, and the text wallet (`./cvn_miner --wallet`) and the wallet in a window need a person at them ([Installation_Guide.md](Installation_Guide.md), section 8).

**A program that signs unattended, `cvn_sign`,** is in every package from the release after release candidate 17, beside `cvn_miner`, with its SHA-256 in the package's `SHA256SUMS` file. Release candidate 17 does not have it: until the next release, build it with `cargo build --release -p cvn-sign`. It opens no connection, so the machine that holds the key needs no network: the coins come from a file and the signed transfer goes to the output.

```
cvn_sign selftest
cvn_sign new-key hot.key
cvn_sign address hot.key
curl "http://127.0.0.1:18081/utxos?address=CVN_..." > coins.json
cvn_sign build --network cvn_testnet --key hot.key --coins coins.json --fee 0.001 --pay CVN_...=20 --pay CVN_...=5.5 > transfer.json
cvn_sign verify --network cvn_testnet transfer.json
```

It takes the commands of the Go guide's `exchange_example.py` and builds the same transfers to the letter, so what the Go guide's section 6 says of the script holds for it: a key's file is one line of 64 characters and is never shown; the largest coins are spent first; what is left over comes back to the sender as one more coin; change too small to be a coin joins the fee; and fifty payments with change left over are refused. What it spends, pays and leaves as a fee is said beside the output. It ends with 0 when done, 1 when `check` or `verify` says no, and 2 when nothing was done. Keep `transfer.json` until the transfer is in a block: handing the same transfer in twice pays once, and a second one built from other coins pays twice. One transfer it built has been handed to a node and has gone into a block (section 6).

| The node answers | Meaning |
|---|---|
| 201 and `{"status": "accepted", "tx_id": "TX_..."}` | The node has checked the transfer against the chain, holds it for a block, and passes it on to the nodes it is connected to |
| 400 and `{"error": "..."}` | Refused, with the reason in words. Nothing was taken |
| 403 | The node takes nothing from your machine's address for a few minutes. A program on the node's own machine is never refused this way |
| 405 | The request was not a `POST` |

The body may be at most 256 KB. The reasons in a 400 are the Go node's words. The ones you will meet:

- `coin ... does not exist or is already spent`
- `coin ... holds X CVN, not the Y CVN the sender signed for` (or, for a coin past its seven-year date, `coin ... holds X CVN and Y CVN set aside for its owner, Z CVN in all, not the ...`)
- `transfer states a fee of X CVN but leaves Y CVN unaccounted for`
- `signature is not in its lower form`
- `already known`
- `these coins are already being spent by a waiting transfer; to replace it, pay a higher fee than its X CVN`
- `mempool is full; a transfer paying a higher fee than the lowest one waiting would be taken`: the node holds 5,000 waiting transfers
- `transaction is not valid JSON`: the body could not be read, or is too large, or lists more coins than any transfer can

**Accepted is not paid.** Record the identifier before you send, then watch for the transfer in a block, as you watch for deposits.

**A waiting transfer.** The Rust node keeps waiting transfers in memory only, so a restart forgets them. It drops one that has waited two hours when it chooses transfers for a block it is building, and when its list is full and it must make room. A node that does not mine builds no block. So a node that does not mine, as yours is, keeps a waiting transfer until it is in a block, or is replaced, or the list fills, or the node is restarted, and all that time `/utxos` leaves its coins out. As in the Go guide, the sure way to end a transfer that has not been mined is to spend one of its coins in another transfer that pays a higher fee, and to wait until that one is final. (This is the same as the Go node's. [PORTING.md](PORTING.md) lists it among the things to decide after the change-over.)

### An address three keys share

**On the CVN Testnet from its first block, and not on the development network.** A network has the rule only from a block height it names. The CVN Testnet names its first block (decided 14 December 2026), so it will have shared addresses for as long as it runs; it has not started. The development network has them from block 4,000 (decided 16 December 2026, so that the rule is tried there before the CVN Testnet): the wallets show shared addresses and `cvn_sign` builds such a transfer, and a node puts one in no block below 4,000. Every machine on the development network needs release candidate 18 or later before block 4,000: an earlier release refuses the first block that holds such a transfer. The rule is first in release candidate 18. It was tried on 14 December 2026 on a private development network that named a height: an address was made and paid, and transfers from it were begun, signed by a second key, sent and mined, with `cvn_sign` and with the text wallet. The wallet in a window was not part of that trial, and no public network has run it.

Three keys can share one address, and any two of them together spend its coins. No one of them can alone, and if one key is lost or stolen the coins are neither lost nor taken. It suits a store of coins that no single machine or person should be able to move: for instance one key on the machine that pays out, one held by an officer, and one kept offline as a spare.

- **The address looks like any other** and is paid like any other: `CVN_` and 48 characters. Nothing changes for whoever pays it, for `/balance`, or for `/utxos`. You cannot tell from an address that it is shared.
- **Each holder makes a key and gives the others its public key,** which spends nothing. The address is made from the three public keys. With it comes its *keys line*: the three public keys in the one order the address is made from. Every holder must keep the keys line. The coins cannot be spent without it, and the address alone does not tell it. It is not secret.
- **Each holder should make the address themselves** from the three public keys and see that all three got the same one, before any coins go there. A holder who supplied a wrong key in place of their own would otherwise not be found out until the coins are to be spent.
- **Spending takes two steps on two machines.** One holder builds the transfer and signs it. That output is not yet a transfer a node takes. It goes, by any means, to a second holder, who is told what it pays, signs it too, and hands it to a node. It holds no private key at any point.

```
cvn_sign public-key officer.key
cvn_sign shared-address PUBLICKEY1 PUBLICKEY2 PUBLICKEY3
curl "http://127.0.0.1:18081/utxos?address=CVN_...the shared address" > coins.json
cvn_sign build-shared --network NAME --keys "KEYSLINE" --key hot.key --coins coins.json --fee 0.001 --pay CVN_...=20 > begun.json
cvn_sign sign-shared --network NAME --key officer.key begun.json > transfer.json
cvn_sign verify --network NAME transfer.json
```

`shared-address` writes the address on one line and the keys line on the next. `build-shared` chooses coins and makes change as `build` does, the change going back to the shared address. `sign-shared` says beside its output who is paid, how much, the change and the fee: read it, and hand `transfer.json` to a node only if it is what was agreed. It refuses a file that is not what one holder signed, one changed on its way among them, and it will not add a second signature with the key that made the first.

**Know a transfer by its identifier, not by its signatures.** A transfer's identifier (`id`) is made from what it does: the coins, the payments, the fee, the date, the keys and the network. The signatures are not part of it. That is so for every transfer, and it shows with a shared address: the same transfer signed by keys one and two, by one and three, or by two and three is three different texts with one identifier, each of them sound. Nodes hold a waiting transfer by its identifier and keep the signing they were given first, so two nodes may for a while hold different signings of the one transfer; one of them goes into a block, and from then the coins are spent and the others are refused. Nothing about who is paid or how much can differ between them. So match a deposit or a withdrawal by `id`. Do not work out a digest of the whole transfer, signatures included, before it is in a block and expect `/proof` to show the same one: the block holds whichever signing its miner had.

**If your own programs read transfers** from `/block` or `/tx`, note what differs in one from a shared address. Its `version` is 2, where every other transfer's is 1. Its `public_key` holds the three keys with a bar between (386 characters, not 128). Its `signature` holds three places with a comma between, two of them filled and one empty. Its sender is in `witness`, as always. Everything else is as in any transfer, and a deposit paid from a shared address is a deposit like any other. A node that does not have the rule refuses such a transfer with `transfer version 2 is not known`. A node that has it, sent one before the height, answers `transfers from a shared address are taken from block N on, and the next block is below it; send it again then`.

**Combining and renewing its coins.** The coins of a shared address are swept at seven years like any others, and many small ones make a transfer large. Both are mended by one transfer that pays nobody: every coin you give it comes back to the shared address as one new coin, with a new seven-year count.

```
cvn_sign renew-shared --network NAME --keys "KEYSLINE" --key hot.key --coins coins.json --fee 0 > begun.json
cvn_sign sign-shared --network NAME --key officer.key begun.json > transfer.json
```

It spends every coin in `coins.json`, 200 at most, so leave in that file only the coins you mean. `sign-shared` says `Pays nobody` and how much comes back, where it would name who is paid. The coins are renewed only once the second holder has signed and the transfer is in a block. `cvn_sign` keeps no notes and reminds you of nothing: if a renewal with no fee has not been mined after some days, build it again with `--fee 0.001`. To give to a second address in a transfer from the shared address, give `build-shared` a second `--pay`.

**Change cannot be spent until it is in a block.** Pay several withdrawals in one transfer, and keep your paying address's coins in a number of coins, as the Go guide's section 6.5 says.

---

## 5. In the Go guide, not here

| In the Go guide | In the Rust node |
|---|---|
| `exchange_example.py` | Not copied. `cvn_sign` (section 4) takes its commands and builds the same transfers |
| `deploy/install_seed.sh`, `update_seed.sh`, `CVN_VERSION` | `deploy/install_seed.sh` and `deploy/install_pool.sh`, written afresh for this program (`deploy/README.md`). No `update_seed.sh` (run `install_seed.sh` again with the new tag) and no `CVN_VERSION` file (the tag is given on the command line) |
| The explorer's JSON (`/api/address/...`, `/api/tx/...`, `/api/supply`) | The explorer is a separate program, https://github.com/kalashnikovski/cvn_explorer. Whether it works with the Rust node has not been tried. It is not the page `explorer.html` that a node serves at `/`, which is in this repository and asks nothing but its own node |
| Checking a download against published sums, and rebuilding it to the same bytes | A release's packages come with SHA-256 sums and a signed statement of where they were built. `tools/build_release.py` builds the programs again to compare; [Installation_Guide.md](Installation_Guide.md), section 3, says what that comparison shows and what it does not |
| The pool's page and its payments | Ported: a node started with `--pool` answers `/pool`, `/pool.json` and `/pool.json?address=`, with the Go program's names in the same order, and pays out with `--pool-pay`. A pool that is still catching up answers "not a pool" in release candidate 16; from the next release it says it is starting |
| `/supply` and `/network` on the node | The Go node does not answer them. The Rust node does, from the release after release candidate 17 (section 3's table) |

---

## 6. What has not been tried

- **No exchange has used the Rust node,** and nobody outside the project has followed this guide.
- **Its pages were held to the Go node's.** 607 answers of the Go program were put to the Rust pages and none differed. In one real run on the development network, 42 of 43 pages asked of the Rust node and of a seed were the same to the byte. The one that differed was `/block`, which holds a count each node keeps for itself ([PORTING.md](PORTING.md), "What a node answers over HTTP" and "A real run on the development network").
- **That run had no one mining and nothing sent.** So a block arriving live and being passed on, a change of branch, a transfer handed in, and another node calling the Rust node were not shown. **No transfer from the Rust wallet had been handed to a real node.** No block made by the Rust program had been offered to a Go node.
- **`cvn_sign` has signed one transfer that went into a block.** On 13 December 2026, on the development network, a key it made was sent 10 CVN, and a transfer it built from that coin (one payment, change, a fee) was taken by a Rust node and was in block 2,742 half a minute later. Its transfers are the ones the Go guide's script builds, to the letter. Several payments or several coins in one transfer have not been sent on a real chain, and nobody outside the project has used it.
- **It was run on Windows only.** Nothing here has been run on Linux by the project.

To report a problem, open an issue at https://github.com/kalashnikovski/cvn_rust. If it could let someone take or create coins, report it privately first, on this repository's Security tab (https://github.com/kalashnikovski/cvn_rust/security). The Go repository is archived and takes no reports.
