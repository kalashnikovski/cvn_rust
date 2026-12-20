# How a change to the rules is announced

A rule of the chain decides which blocks and transfers are valid. If such a rule changes, every miner, pool, exchange and node has to change programs before it takes effect, or be left behind. This page says how much warning they get, where it is given, and what each of them should do.

**Status.** CVN has not launched. No rule has ever been changed on a public CVN network, so this procedure has not been used on one. On the development network, until 16 December 2026, every rule change meant starting the network afresh; the latest start was on 11 December 2026, by this program, the Rust writing of CVN, with three rules the Go program does not have. The first change at a height on a running network is a fourth rule, transfers from an address three keys share, from the development network's block 4,000: release candidate 18 carried it on 16 December 2026, a few hours of blocks before that height, and the project's machines ran it before the height was reached. The development network is promised no warning (section 2), so that was not a trial of this page's figures.

Until 16 December 2026 this page was the Go repository's (https://github.com/kalashnikovski/cvn_node), and this repository's `UPGRADES.md` said only what is particular to the Rust program. The Go repository is archived, so the two are one page here: sections 1 to 8 are how a change is announced, whichever program a node runs, and sections 9 to 11 how a height is written into this program.

## 1. What cannot happen

- **Nobody can change a rule for you.** There is no key, vote or authority that changes the rules of a running node. A rule changes only when the people running nodes install a program that has the new rule.
- **No change without a program.** A rule changes only at a block height written into a published release, with the change described in plain words. Nothing is switched on from outside.
- **No change by surprise.** The height is announced as this page says, before it is reached.

A node that is not updated keeps the old rules. That is every node's right. It also means the node may part from the others at the height of the change; section 5 says what follows.

## 2. How much warning

The warning runs from the day the release that carries the change is published, with its programs and their sums, to the height at which the change takes effect. It is counted in blocks. The days are what those blocks come to at one block every 45 seconds.

| Network | Least warning | In blocks |
|---|---|---|
| Main network | 30 days | 57,600 |
| CVN Testnet | 7 days | 13,440 |
| Development network | none promised | |

The development network exists to try things. It may be changed or started afresh at any time.

The CVN Testnet may also be started afresh in place of a change at a height. That too is announced at least 7 days ahead. Its coins have no value, so nothing is lost.

A main network is never started afresh.

**An urgent repair.** A fault that puts coins or the chain at risk while it stays open may not allow 30 days. Then the warning is as long as the fault allows, the notice says plainly that it is shorter than this page promises and why, and a full account of the fault is published once the repair is in place. This is the only exception.

## 3. Where it is announced

All of these, on the same day:

- the release itself, at https://github.com/kalashnikovski/cvn_rust/releases. A release that changes a rule says so in the first lines of its notes;
- the site, https://covenantstandard.online;
- [@CVNStandard on X](https://x.com/CVNStandard);
- the project's [Discord server](https://discord.gg/7YZwyjnAvF);
- the project's [Telegram group](https://t.me/+l8vOa5OJzi43ZjRl).

Pools, exchanges and seed hosts that have asked to be told are also told directly, where they said to reach them. The project sends no email.

A reminder is posted about a week before the height, and again about a day before.

## 4. What a notice says

Every notice of a rule change gives:

1. what changes, in plain words, and why;
2. the height, and the date and hour it is expected, with the caution that the height decides and the date is an estimate;
3. the release to install, where to get it, and the SHA-256 sums of its programs;
4. what happens to a node that is not updated;
5. what a miner, a pool, an exchange and a seed host each have to do;
6. whether anything changes for coins already held or for wallets.

A notice, as it would be written:

```
RULE CHANGE on the CVN Testnet at block 250,000

What changes: [one or two plain sentences].
Why: [one or two plain sentences].

When: at block 250,000, expected about 14 March, 09:00 UTC. The block
height decides. The date is an estimate and will move a little.

What to do: install release v5.1.0 before then.
  https://github.com/kalashnikovski/cvn_rust/releases/tag/v5.1.0
  The SHA-256 sums of its programs are in the release.

If you do not update: your node keeps the old rule. From block 250,000
it may judge blocks differently from nodes that updated, and may stop
following their chain.

Miners: update and start as usual. Nothing else changes.
Pools: update the pool's node before the height.
Exchanges: update before the height. Stop deposits and withdrawals 100
blocks before it, and open them again 100 blocks after it.
Seed hosts: update before the height.

Coins and wallets: [nothing changes / what changes].
```

The release and the height in it are made up, to show the form.

## 5. If a node is not updated in time

The old program keeps the old rule. From the height on, it and the updated nodes can disagree about which blocks are valid. What follows depends on the change:

- **The change allows something the old rule forbids.** The old node refuses the new blocks. It either stops receiving blocks it accepts, or follows a chain made only by others who did not update.
- **The change only forbids something the old rule allows.** The old node still accepts the updated nodes' blocks, and goes on following their chain while it has the most work. Blocks the old node mines itself may be refused by everyone else.

Coins held before the height are the same coins on the updated chain. Updating late does not lose them.

What to do: install the release and start the program. If the node had gone on for more than 100 blocks under the old rule, it will usually not give those blocks up by itself, because a node does not replace more than 100 of its own blocks. Its log says so when that happens, and says what to do: stop it, delete its chain file, and start it again, and it downloads the chain afresh. Your wallet is not in that file. The one exception is a node whose first download had not yet been confirmed by another node: it does not count those blocks as its own, and takes up the updated chain by itself.

What a late miner does lose is the blocks it mined after the height under the old rule. They are not part of the updated chain.

## 6. What each should do

- **Miners.** Update when the release is published. There is no reason to wait for the height: the release follows the old rule until then.
- **Pools.** Update the pool's node well before the height, and tell your miners when you have. A miner at a pool needs no update for a rule change unless the notice says so.
- **Exchanges.** Update before the height. Stop deposits and withdrawals 100 blocks before it, and open them again once your node has passed it by 100 blocks. When a deposit is final in ordinary times is in [EXCHANGE_GUIDE.md](EXCHANGE_GUIDE.md).
- **Seed hosts.** Update before the height, always. A seed on the old rule would send new nodes the wrong way. See [SEED_HOSTS.md](SEED_HOSTS.md).

## 7. Releases that change no rule

Most releases change no rule. They mend faults, add features or improve speed. They need no warning and no height: install them when it suits you. A release that does change a rule says so in the first lines of its notes; one that says nothing of the kind changes none.

## 8. What the program does not do yet

These would make a rule change safer, and none of them is built in full:

- **A node does not say which release it runs, and does not learn what others run.** It does tell its own owner, once a day, when a newer release of this program is out: since release candidate 18 it asks GitHub, and says so in one line. A node started `--private` never asks, and `CVN_NO_RELEASE_CHECK` switches the asking off. It does not say whether the newer release carries a rule change; its notes do.
- **No countdown.** A release that carries a rule change does not yet print how many blocks remain until its height.
- **A node left behind is told only in part.** When a seed sends it a block that it reads as breaking a rule, it says on its screen that it and the network may be reading the rules differently, and to check that it runs the release the network runs. It does not name the release to install. And it says nothing when a change only forbids something, because then it sees no block it would refuse.

Until they are built, the places in section 3 are the only way to learn of a change. Follow at least one of them.

## 9. Two programs, one set of rules

While the Go program and the Rust program both run on a network, a rule changes in both at the same height or in neither. If one took a block that the other refused, the network would part in two. So nothing in this repository switches a rule on by itself.

Since 11 December 2026 no network has both. The development network is run by the Rust program alone (section 10), and the CVN Testnet, which starts from Bitcoin block 982,000, will be run by the Rust program alone.

## 10. Where a height is written

Every setting of a network is in one place, `crates/cvn-core/src/network.rs`. A rule that begins at a height has a setting there that is either empty or a block height. The mining algorithm has had one from the start (the schedule that says which algorithm applies from which height). Three more were added in December 2026:

| Setting | From the height |
|---|---|
| `plain_sizes_from` | a block is refused if a transfer in it came with its size written as anything but `0` |
| `published_randomx_from` | a block's proof of work is worked out with the key's programs made as published RandomX makes them |
| `transactions_root_from` | the digest of a block's transactions in its header is made from the root of a tree of them |

On the development network (`devnet`) all three are height 1 since release candidate 16: the network was begun afresh in December 2026 from a new first block, with Rust nodes alone, so every block it has follows the three rules. A Go node, or an earlier release of this program, takes none of its blocks. A fourth setting, `shared_addresses_from` (transfers from an address three keys share), came with release candidate 18: the development network names block 4,000 for it (decided 16 December 2026, so that the network need not be begun again), and its six seeds, its pool and the project's miner ran release candidate 18 before that block. On the CVN Testnet (`cvn_testnet`), which has not started, all four are height 1 since 14 and 15 December 2026. The Go program has none of the four, so no Go node takes a Testnet block. Tests hold both networks. With them empty, the Rust program gives every block the verdict and the identifier the Go program gives it, and the development network as the Go program ran it is kept in the code that way (`Network::devnet_as_go`) for the tests that replay the Go program's answers. `PARITY.md` describes each rule exactly.

## 11. Before a network names a height

1. **Every node of that network has the rule.** Either the Go program is given the same rule from the same height, or the height is named only once Rust nodes alone run the network.
2. **The rule has been read from outside.** A new rule gets a review round of its own before it is switched on anywhere.
3. **It is announced** as sections 2 to 4 say: in a published release, in plain words, with the height, and with the warning section 2 promises for the network (30 days on a main network, 7 on the CVN Testnet, none promised on the development network).
4. **Or the network starts with it.** A network that has not started can name height 1, and then every block it ever has follows the rule. The CVN Testnet does so for all four: it starts from Bitcoin block 982,000, expected on 28 December 2026.

Once a public network runs, the only way a rule changes is at a height written into a release, announced ahead. Nobody can change a rule on a running node from outside, in this program as in the Go one.

## Not checked

- This procedure has never been used. The first rule change on the CVN Testnet will be its first trial.
- The figures (30 days, 7 days, 100 blocks around the height for exchanges) are first settings. They may change before the main network, and this page will say so if they do.
- How a node of an older release behaves at the height of a change, and how it comes back after a late update, have not been tried on a network, because no public network has had a rule change.
- Until the development network was begun afresh on 11 December 2026, no height had been named for any of the first three rules outside a test. In that network's first day, with one miner, its six seeds and its pool held the same blocks, and a wallet's balance was the reward times the blocks mined. That is all that has been seen: no block has tried to break one of the rules there, and no other program checks a block under them. The third round of outside review read the size rule and shared addresses (part R9) and the RandomX engine (R12); `PORTING.md`, follow-ups 59 and 60, says what it found. Shared addresses run on the development network since block 4,000; the first transfer from one, signed by two of its three keys, was mined in block 4,037 on 16 December 2026, and every seed and the pool held it; a second, begun by the third key and signed by the first, paid another address in block 5,348 on 17 December. What a Go node and a Rust node do beside each other at such a height has been tried in tests of this repository only, with a Rust chain on each side.
