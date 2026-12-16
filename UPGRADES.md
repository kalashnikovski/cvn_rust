# How a change to the rules reaches the Rust program

A rule of the chain decides which blocks and transfers are valid. How a change to one is announced, how much warning miners, pools, exchanges and seed hosts get, and what each should do is the same whichever program a node runs. It is in the Go repository's [UPGRADES.md](https://github.com/kalashnikovski/cvn_node/blob/main/UPGRADES.md), and that page is the one that counts. This page adds only what is particular to the Rust program.

**Status.** The Rust program has had test releases only, and CVN has not launched. No rule has been changed on a public CVN network.

## 1. Two programs, one set of rules

While the Go program and the Rust program both run on a network, a rule changes in both at the same height or in neither. If one took a block that the other refused, the network would part in two. So nothing in this repository switches a rule on by itself.

Since 11 December 2026 no network has both. The development network is run by the Rust program alone (section 2), and the CVN Testnet has not started.

## 2. Where a height is written

Every setting of a network is in one place, `crates/cvn-core/src/network.rs`. A rule that begins at a height has a setting there that is either empty or a block height. The mining algorithm has had one from the start (the schedule that says which algorithm applies from which height). Three more were added in December 2026:

| Setting | From the height |
|---|---|
| `plain_sizes_from` | a block is refused if a transfer in it came with its size written as anything but `0` |
| `published_randomx_from` | a block's proof of work is worked out with the key's programs made as published RandomX makes them |
| `transactions_root_from` | the digest of a block's transactions in its header is made from the root of a tree of them |

On the development network (`devnet`) all three are height 1 since release candidate 16: the network was begun afresh in December 2026 from a new first block, with Rust nodes alone, so every block it has follows the three rules. A Go node, or an earlier release of this program, takes none of its blocks. A fourth setting, `shared_addresses_from` (transfers from an address three keys share), came with release candidate 18: the development network names block 4,000 for it (decided 16 December 2026, so that the network need not be begun again), and its six seeds, its pool and the project's miner ran release candidate 18 before that block. On the CVN Testnet (`cvn_testnet`), which has not started, all four are height 1 since 14 and 15 December 2026. The Go program has none of the four, so no Go node takes a Testnet block. Tests hold both networks. With them empty, the Rust program gives every block the verdict and the identifier the Go program gives it, and the development network as the Go program ran it is kept in the code that way (`Network::devnet_as_go`) for the tests that replay the Go program's answers. `PARITY.md` describes each rule exactly.

## 3. Before a network names a height

1. **Every node of that network has the rule.** Either the Go program is given the same rule from the same height, or the height is named only once Rust nodes alone run the network.
2. **The rule has been read from outside.** A new rule gets a review round of its own before it is switched on anywhere.
3. **It is announced** as the Go repository's `UPGRADES.md` says: in a published release, in plain words, with the height, and with the warning that page promises for the network (30 days on a main network, 7 on the CVN Testnet, none promised on the development network).
4. **Or the network starts with it.** A network that has not started can name height 1, and then every block it ever has follows the rule. The CVN Testnet has not started.

Once a public network runs, the only way a rule changes is at a height written into a release, announced ahead. Nobody can change a rule on a running node from outside, in this program as in the Go one.

## 4. What the program does not do yet

A node tells its owner once a day when a newer release of this program is out (since release candidate 18; the Go program does not). As in the Go program, a release that carries a rule change does not count down to its height, and a node left behind by a change is told only in part. These are on the list for after the change-over ([ROADMAP.md](ROADMAP.md)).

## Not checked

- Until the development network was begun afresh on 11 December 2026, no height had been named for any of the first three rules outside a test. In that network's first day, with one miner, its six seeds and its pool held the same blocks, and a wallet's balance was the reward times the blocks mined. That is all that has been seen: no block has tried to break one of the rules there, and no other program checks a block under them. The third round of outside review read the size rule and shared addresses (part R9) and the RandomX engine (R12); `PORTING.md`, follow-ups 59 and 60, says what it found. Shared addresses have run on a private network only until the development network passes block 4,000. What a Go node and a Rust node do beside each other at such a height has been tried in tests of this repository only, with a Rust chain on each side.
- The procedure in the Go repository's `UPGRADES.md` has never been used on a public network.
