# Hard questions

These are the questions a sceptic would ask about Covenant Standard, each with a straight answer. Where an answer rests on something that can be checked, it says where. Where it is the maintainer's own, it says so and is given in his words.

The maintainer does not hold live sessions. Questions are answered in writing, here and on the project's [Discord server](https://discord.gg/7YZwyjnAvF), where an answer stays for everyone to read. A question that belongs on this page and is not here can be asked there.

**Status.** CVN has not launched. Its rules run today on a development network. Since 11 December 2026 that network is run by this program, the Rust writing of CVN, which took the place of the first program, written in Go (archived at https://github.com/kalashnikovski/cvn_node). It has four rules the Go program does not have, each from a block height the network names ([UPGRADES.md](UPGRADES.md)): three since its first block, and from block 4,000 an address three keys share, spent by any two of them. None of the four changes what a coin, a reward or a fee is. A Go node cannot join it. The CVN Testnet, a public test whose coins will have no value, starts from Bitcoin block 982,000, expected on 28 December 2026.

## About the start

**1. Did anyone get coins before the public could mine?**

No. The first block pays nothing, and no coin was sold, promised or set aside for anyone. Coins on the test networks carry over to nothing. Anyone can check this on a running node with the script in [FAIR_LAUNCH.md](FAIR_LAUNCH.md).

**2. How do I know nobody started mining early?**

The first block is tied to a Bitcoin block that has not been mined when the start is announced. Nobody can know that block in advance, so nobody can build on it early. Afterwards anyone can check it against Bitcoin. See the [design paper](WHITEPAPER.md), section 11.

**3. The maintainer knows the program best. Will he take most of the first coins?**

He will mine from the first block, like anyone else, with the published programs: at the start with one home computer, and perhaps with more machines later. Every address he mines to is published before it is used, so anyone can see what he earned and what share of the blocks that was.

The difficulty rule is built so that the first blocks are not cheap. In the project's tests, a thousand times the expected mining power still gives about one day's coins on the first day ([FAIR_LAUNCH.md](FAIR_LAUNCH.md), section 3).

He has the advantage every first miner has: he will be ready on the hour. The published programs give his machines no better place on the network than anyone's, and his miners are not seeds. He does run all six seeds; what a seed can and cannot do is question 10.

**4. What will the maintainer do with the coins he mines? Will he sell?**

The maintainer's answer:

> I intend to mine for as long as I can and as much as I can. I intend to sell some of what I mine, from time to time, to cover what the network costs to run and some of my living expenses when I need to.

Because his mining addresses are published, what he mines and what he moves can be seen on the chain.

## About the people

**5. Who is behind this?**

One person: Nikola Trajanovski, the maintainer. The project's account on GitHub is `kalashnikovski`. Nothing was sold to investors, and there is no foundation's share.

**6. Who wrote the code, and was AI used?**

Yes, AI was used. The maintainer's answer:

> The vision is a person's. It was turned into a design with the help of AI, and the code was written with AI.

The code has also been reviewed in many rounds by several AI models, each testing the others' findings, and every finding and what was done about it is recorded: for the Go program in the [audit folder of its repository](https://github.com/kalashnikovski/cvn_node/tree/main/audit), and for this program, which was read in four rounds of its own by AI reviewers that wrote none of it, in [PORTING.md](PORTING.md). It has not been audited by a person or a firm (question 12).

What can be checked does not depend on who typed it. Every rule is written out in the [design paper](WHITEPAPER.md). The tests run on every change. The programs can be rebuilt from the source to the same bytes.

**7. What happens if the maintainer stops?**

The maintainer's answer:

> I intend to work on CVN for as long as a lead developer is needed to grow and maintain the network. Once CVN can stand without a leader, I may step away, keep working on it as an enthusiast, or carry on as before.

What the design already provides: the source is open under the MIT licence, the programs can be rebuilt from it, and no key or account of his is needed for the chain to run. Nodes find each other through public nodes when the seeds cannot be reached.

What it does not provide: today one person publishes the releases and runs the seeds, the site and the pool. If he stopped tomorrow, others would have to take those up.

**8. Who pays for the seeds, the site, the pool and the explorer, and for how long?**

The maintainer's answer:

> I do, for as long as they are needed. Seeds, explorers and pools run by others may appear and leave no need for mine. Even then I will weigh whether keeping mine up still helps the network.

The six seeds are servers rented from Vultr ([SEED_HOSTS.md](SEED_HOSTS.md)). Part of the cost is to be met from coins he sells (question 4). The project has no funds of its own.

## About control

**9. Can the maintainer change the rules, freeze coins or reverse a transfer?**

No. There is no key, vote or authority that changes the rules of a running node. A rule changes only when the people running nodes install a program that has the new rule, at a height announced in advance ([UPGRADES.md](UPGRADES.md)).

What he does control is what the project's releases contain and what the six seeds run. That is influence, and it is why the pages on upgrades and on seed hosts exist.

**10. All six seeds are run by one person. What can he do with that?**

A seed cannot change a rule, make a bad block valid or spend anyone's coins. It does see the internet addresses of the private miners that connect to it, and once a miner finds a block it can tell which CVN address that miner pays. It is never shut out by other nodes. And two seeds together settle what a newly started private node first downloads.

A public node is not settled by the seeds alone: it waits for one node that is not a seed to hold the same chain. A private node's owner can name a node they trust with `--connect`, which adds a second way to be settled. One outside host will be taken on the CVN Testnet, on published conditions. All of this is in [SEED_HOSTS.md](SEED_HOSTS.md).

**11. The maintainer runs a pool as well. Why should I trust it?**

Nobody has to use it: mining by yourself works the same. The pool takes no fee. Every block it finds pays the miners in the block itself, so those coins never pass through the pool. Parts under 0.01 CVN, and the parts of miners beyond the fifty a block can pay, go to the pool's address and are paid on from there. Each such payment carries a transfer fee of 0.001 CVN, shared among those it pays, which goes to whoever mines the block that holds it. All of it can be checked on the pool's page and on the chain. Anyone may run a pool with the same program ([POOL_GUIDE.md](POOL_GUIDE.md)).

## About safety

**12. Has the code been audited?**

Not by a person or a firm. It has been reviewed in many rounds by several AI models, with the findings published: the Go program's in the [audit folder of its repository](https://github.com/kalashnikovski/cvn_node/tree/main/audit), this program's in [PORTING.md](PORTING.md). The design paper lists "Not audited" among its limits, in section 13.

That is a decision and not an oversight. An audit by a security firm costs thousands of dollars, often tens of thousands, and the project has no funds. The maintainer put what he could into access to the strongest AI models available and had the whole of the code read by them, round after round. He believes that read more of the code, more times, than an audit he could have paid for; that is his belief, not a proven thing, since AI reviewers may share a blind spot and none answers for its work as a firm does. An audit led by people is intended after the launch, once CVN can be turned into something an auditor takes: once it is listed on an exchange, or once there is a peer-to-peer exchange for CVN against BTC, XMR or USDT. He may sell part of what he has mined himself to pay for it (question 4). No auditor is chosen and no date is set ([ROADMAP.md](ROADMAP.md), Phase 5).

**13. Can a small proof-of-work chain be attacked?**

Yes. Anyone with more mining power than everyone else together can rewrite recent blocks. A node will not replace more than 100 of its own blocks, which limits the damage and does not remove the risk. The risk shrinks as honest mining grows. An exchange is advised to wait 100 blocks, about 75 minutes, before crediting a deposit ([EXCHANGE_GUIDE.md](EXCHANGE_GUIDE.md)).

**14. Is RandomX still for processors only? Machines built to mine it are on sale.**

Trackers of mining hardware list machines built to mine RandomX, sold for Monero. CVN uses RandomX with two settings changed, so a machine or a program prepared for Monero does not produce valid CVN work as it is. Whether such a machine's maker could adapt it to CVN is not known to the project.

The design paper says, in section 13, that RandomX favouring processors is an observation about today's hardware and not a guarantee. If hardware arrives that defeats the purpose, the mining algorithm can be replaced at an announced height (section 9.2).

**15. If I lose my key, can anyone help?**

No. There is no recovery. The 24 words and the private key are the key, written two ways, and either opens the wallet. Both are shown once and saved nowhere, and nobody from the project can restore them.

## About the design

**16. Is the seven-year rule a way of taking people's coins?**

A coin that its owner moves is never touched: moving it, even to yourself, starts the count again. A coin left unmoved for seven years has a fifth set aside, and its owner has seven more years to take that fifth back, losing nothing. Only after that does it go, slowly, to the miners. A coin too small to lose a fifth and still be a coin, under about 0.000125 CVN, has all of it set aside, on the same terms.

The purpose is that coins lost for good return to the people securing the network, where on other chains they are simply gone. See the design paper, sections 5 and 6.

**17. Why another coin?**

It is for one thing: a coin ordinary people can mine on ordinary computers, with a fixed supply and nobody given a head start. It leaves out smart contracts, staking, a treasury, a foundation's share and a vote, because each is a place where a small group ends up with a lasting advantage.

**18. Other projects already use "CVN" and "Covenant". Is this one of them?**

No. CVN is a coin with a chain of its own and has no contract address on any other chain. The address `covenantstandard.com` belongs to someone else. The project's addresses all end in `covenantstandard.online`.

**19. When does the main network start?**

After the CVN Testnet, which starts from Bitcoin block 982,000, expected on 28 December 2026. The main network has no date. Its start will be announced in advance as a Bitcoin block height, in a tagged release, as the CVN Testnet's was.
