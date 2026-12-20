# How to check that the start is fair

A coin is launched fairly when three things are true. Nobody mined before everybody could. Nobody was given coins. And the first blocks were not cheap for whoever happened to be there first.

This page says how Covenant Standard is built to meet each of those, where the rule is in the code, and how you can check it yourself without taking anyone's word. It ends with what the design does not promise.

**Status.** These rules run today on a development network. Since 11 December 2026 that network is run by this program, the Rust writing of CVN, which took the place of the first program, written in Go (archived at https://github.com/kalashnikovski/cvn_node). It has four rules the Go program does not have, each from a block height the network names ([UPGRADES.md](UPGRADES.md)): three since its first block, and from block 4,000 an address three keys share, spent by any two of them. None of the four changes what a coin, a reward or a fee is. A Go node cannot join it. The public test, the CVN Testnet, starts from Bitcoin block 982,000, expected on 28 December 2026, a height named on 20 December 2026. Its coins will have no value. The main network will start the same way, later, from zero for everyone.

## 1. Nobody can mine before the start

The first block is tied to a Bitcoin block that has not been mined when the start is announced.

- The start is announced as a Bitcoin block height, in a published release of the software. Nobody can know a future Bitcoin block, so nobody can build the first CVN block, or anything on top of it, early.
- That Bitcoin block's hash is written into the first CVN block. The first mining key is made from the first block, so nobody can even prepare to mine early.
- The release also fixes the earliest date that Bitcoin block may carry: the moment of the announcement. An older Bitcoin block cannot be passed off as the starting point.
- A node does not take anyone's word for which Bitcoin block stands at that height. It follows Bitcoin's own headers up to it and checks each one, as a Bitcoin node does.
- A node started before that block exists waits for it. When it appears, every waiting node starts within seconds, the maintainer's included.
- If Bitcoin replaces that block moments later, the rule is fixed in advance: the network is the one that begins from the block still in Bitcoin's chain six blocks later.

In the code: `crates/cvn-core/src/genesis.rs`, `crates/cvn-core/src/bitcoin_chain.rs`, `crates/cvn-node/src/genesis_watch.rs` and `crates/cvn-node/src/anchor_wait.rs`. In the design paper: section 11.

**Check it.** Run the program with `--show-genesis`. It prints the Bitcoin height, hash and header the network started from. Look that block up on any Bitcoin block explorer and compare. The script at the end of this page does the same against a running node.

## 2. Nobody was given coins

- The first block pays nobody.
- There is no allocation for founders, developers or investors, no treasury and no foundation. No coins have been sold, promised or set aside, and none will be.
- Every coin is paid by the rules to whoever mines a block: 50 CVN a block for the first seven years, halving every seven years, 486,727,500 CVN in all.
- Coins on the test networks carry over to nothing.

In the code: the first block in `crates/cvn-core/src/genesis.rs`, the reward schedule in `crates/cvn-core/src/economics.rs`. The maintainer's statement is in the [Go repository's README](https://github.com/kalashnikovski/cvn_node#readme), and section 5 repeats it.

**Check it.** The script adds up every reward from the first block and compares the total with what the rules allow.

## 3. The first blocks are not cheap

A new chain has to guess how much mining power will arrive. If the guess is low and nothing else is done, the first miners take a long run of nearly free blocks before difficulty catches up. This is the most common way a launch with no pre-mine still ends up unfair.

Covenant Standard does four things about it.

- **Difficulty starts at a real level.** The CVN Testnet starts at 2,500,000, which about 55,000 hashes a second meets once every 45 seconds: one fast desktop and a dozen ordinary ones. The main network's starting figure will be set from what the CVN Testnet's first day shows.
- **Difficulty moves on every block.** A block found quickly raises it, by about 5% at most, and a chain running ahead of its schedule raises it by up to 1% more. Nobody can keep producing fast blocks without out-mining a difficulty that rises each time.
- **The first 20 blocks cannot be made easy.** In those blocks difficulty never goes below the starting figure, and a late block gets no relief. Over the next 40 blocks that relief comes back one step at a time.
- **Dates from before the start buy nothing.** For the difficulty rule, a block dated earlier than the Bitcoin block's own time counts as dated at that time. A miner cannot date the first blocks in the past to make the next ones look late.

In the code: `crates/cvn-core/src/difficulty.rs` and the network settings in `crates/cvn-core/src/network.rs`. In the design paper: section 9.3.

### What that gives in numbers

The table shows how many blocks the opening holds when more mining power turns up than the starting figure expects. It comes from a test in the Go repository, `TestFirstDaysTable` in [`node/first_days_sim_test.go`](https://github.com/kalashnikovski/cvn_node/blob/main/node/first_days_sim_test.go). Every block's difficulty in it is worked out by the Go node's own difficulty function. Only the finding of blocks is simulated, with miners dating their blocks honestly. Each line is the average of 5 runs. This program's difficulty function is held to the Go one's answers, block for block (`vectors/difficulty.json`, and the Go program's difficulty tests translated in `crates/cvn-core/tests/go_difficulty`), so the table holds for it too; the simulation itself has not been written again here.

| Mining power at the start, against what was expected | Blocks in the first hour | Blocks in the first day | Blocks in the first 30 days |
|---|---|---|---|
| As expected | 77 | 1,920 | 57,601 |
| 10 times as much | 117 | 1,937 | 57,619 |
| 100 times as much | 153 | 1,939 | 57,621 |
| 1,000 times as much | 193 | 1,939 | 57,621 |
| On schedule, one block every 45 seconds | 80 | 1,920 | 57,600 |

So with a thousand times the expected power, the first hour holds about 110 blocks more than its schedule, and by the end of the first day the chain is about 20 blocks ahead and stays there. In coins, even then: about 97,000 CVN in the first day, 673,000 in the first week and 2,881,000 in the first 30 days. That is 0.02%, 0.14% and 0.59% of all the coins there will ever be.

**Seen in practice.** The development network was restarted on 27 November 2026 from Bitcoin block 977,797, with a starting difficulty of 5,000, set low on purpose so that one machine could mine. Difficulty has since stood at about 200 times that figure for most blocks, so the start was too low by about that much. Its first hour held 161 blocks and its first day 1,940, against 80 and 1,920 on schedule. The table's line for 100 times the expected power says 153 and 1,939.

The development network was begun afresh on 11 December 2026 by this program, from Bitcoin block 979,721 and again at 5,000. It was started by hand some hours after that Bitcoin block, not by nodes waiting for it, so its first hour and day, counted from the Bitcoin block, say nothing about an opening. `check_launch.py` (below), run on 16 December 2026 against one of its seeds, passed every check on its first 1,920 blocks: the first block pays nobody and names that Bitcoin block, which is the one at that height; 96,000 CVN created and no more; difficulty never below 5,000 in the first 20 blocks, and never a step above the rule's; 44.7 seconds a block on average.

**Check it.** The script reports the starting difficulty, checks that it never fell in the first 20 blocks and never rose faster than the rule allows, and counts the blocks in the first hour, day and week.

## 4. Nobody has a faster miner or a better seat

- Two miners are published, both open source: the one built into the node, and a CVN edition of XMRig, which is somewhat faster. Publishing the faster one is a fairness measure. Without it, the few people able to adapt XMRig themselves would out-mine everyone else.
- The mining algorithm, RandomX, favours ordinary processors. CVN changes two of its settings so that hardware and software prepared for another coin do not work on it, and nothing else. They are the whole of one function, `Settings::cvn` in `crates/cvn-randomx/src/lib.rs`, and [MINING_SOFTWARE.md](MINING_SOFTWARE.md) states them.
- Every release lists the SHA-256 sums of its programs, and the programs can be rebuilt from the source to the same bytes.
- The seed nodes do not mine. They are rented servers that keep the chain and pass blocks on.

**Check it.** Compare a download with its published sum. Build from the release's tag and compare again.

## 5. What the maintainer will do

From the [Go repository's README](https://github.com/kalashnikovski/cvn_node#readme), by the person who designed this software, wrote it with AI, and runs its seed nodes:

- I will mine from the first block, like anyone else, with the programs published here. At the start that is one home computer (a 16-core desktop processor). I may add machines later.
- Every address I mine to will be published before it is used, so that anyone can see what I earned.
- No machine I mine with is a seed, and none has a better place on the network than yours.

**Check it.** Run the script with `--address` and each such address. It reports what the address was paid and what share of the blocks that is.

## 6. What this does not promise

- **More mining power earns more coins.** That is what proof of work means. RandomX keeps the contest to ordinary processors, but a person with a hundred of them, or with rented servers, will earn more than a person with one.
- **Being first to fetch the Bitcoin block is worth a few seconds.** Against a 45-second block, at a difficulty that cannot fall for 20 blocks, that is little. Anyone may supply the header by hand, and the guide says how.
- **A miner may date a block up to two minutes ahead.** Every chain that takes its time from its miners gives them some latitude. Three rounds of review found it bounded and could not name a better rule.
- **All six seed nodes are run by the maintainer.** A seed has no authority: every block it sends is checked like any other, and a node follows the chain with the most work, whoever it came from. You can start from other nodes with `--connect`. Seeds run by others will be added as they are offered.
- **The numbers in section 3 come from a simulated opening.** The difficulty rule in it is the program's own, but the arrival of blocks is not real mining, and the miners in it keep honest clocks. One real start on the development network agrees with it. They are not a guarantee.
- **Not audited.** The rules have been reviewed in several rounds by AI models, and the record of what they found is in the Go repository's [`audit/FINDINGS_FAIR_LAUNCH.md`](https://github.com/kalashnikovski/cvn_node/blob/main/audit/FINDINGS_FAIR_LAUNCH.md); this program was read in four more rounds ([PORTING.md](PORTING.md), follow-ups 59 and 60). They have not been audited by an independent firm or person, and will not be before the launch: an audit led by people is intended after it, once CVN can be exchanged to pay for one ([ROADMAP.md](ROADMAP.md), Phase 5; [HARD_QUESTIONS.md](HARD_QUESTIONS.md), question 12).

## Run the check yourself

The script is [check_launch.py](check_launch.py) in this repository, brought over from the Go repository unchanged but for one comment; it asks a node only what the Go node and this one answer alike. It needs Python 3 and nothing else. It asks a node for its first blocks and checks them on your computer. It changes nothing.

```
python check_launch.py http://NODE:18081 --bitcoin
python check_launch.py http://NODE:18081 --bitcoin --address CVN_...
```

`NODE` is the address of any node that accepts connections: a seed, or better, one run by someone else. `18081` is the CVN Testnet's port; the development network's is `28081`. Ask more than one node. A single node can only show you the chain it holds.

It prints PASS or FAIL for each of these: the first block pays nobody; it names a Bitcoin block, and that block is the one at that height; every block follows the one before; no more than 50 CVN a block has been created; difficulty never fell below its start in the first 20 blocks; difficulty never rose faster than the rule allows. Then it prints, for you to judge, how many blocks the first hour, day and week held, and which addresses mined them.

## Where the detail is

- The rules in full: [WHITEPAPER.md](WHITEPAPER.md), sections 9.3 and 11.
- What three rounds of fair-launch review found, and what was done about each finding: the Go repository's [audit/FINDINGS_FAIR_LAUNCH.md](https://github.com/kalashnikovski/cvn_node/blob/main/audit/FINDINGS_FAIR_LAUNCH.md).
- The maintainer's statement: the [Go repository's README](https://github.com/kalashnikovski/cvn_node#readme).
