# Hosting a seed node

A seed node is where a new node looks first. The seeds are a list of addresses inside the program, so whoever runs one is named in the program everybody downloads.

This page says what a seed is trusted with, what is asked of someone who wants to host one, and how a seed gets onto the list and comes off it. The conditions are the same for everyone, and nothing is arranged in private.

**Status.** All six seeds are run by the project's maintainer today, with this program, the Rust writing of CVN, since 11 and 12 December 2026, and on release candidate 18 since 16 December 2026. Nobody else has hosted one yet. The first outside host will be taken on the CVN Testnet, as a rehearsal, before the main network. The CVN Testnet has not been scheduled.

## 1. What a seed is

- It keeps the whole chain, checks every block and passes blocks on.
- It does not mine. A seed is the best-connected place on the network to mine from, and nobody should have that.
- It has no say over the rules. Every node checks every block itself and follows the chain with the most work, wherever it came from.
- It is on the list `PUBLIC_SEED_HOSTS` in [crates/cvn-net/src/params.rs](crates/cvn-net/src/params.rs). A test (`crates/cvn-net/tests/seed_hosts_page.rs`) holds the table below to that list. Changing that list is a change to the program, and it is made in a release.

A server set up with the project's installer and not on that list is a public node. What makes it a seed is the list.

## 2. The seeds today

| Place | Address | Run by |
|---|---|---|
| Singapore | `207.148.67.11` | the maintainer |
| Atlanta, United States | `64.177.44.185` | the maintainer |
| Los Angeles, United States | `149.28.69.173` | the maintainer |
| Toronto, Canada | `149.248.54.9` | the maintainer |
| Amsterdam, Netherlands | `95.179.179.191` | the maintainer |
| Mumbai, India | `65.20.67.25` | the maintainer |

All six are servers rented from Vultr.

What each one holds at this moment is shown at https://covenantstandard.online/explorer/.

## 3. What a seed is trusted with

A seed cannot change a rule, make a bad block valid or spend anyone's coins.

The program does treat a seed differently from other nodes in three ways. These are what a host is being trusted with, and what a miner should know.

1. **A seed is never shut out.** A node refuses, for a while, another node that keeps sending it bad messages. It never refuses a seed: when a seed sends something wrong, the likelier cause is that the two run different releases. So a faulty seed can waste other nodes' time without being dropped.
2. **A seed sees the internet addresses of private miners, and can tie them to their coins.** A miner is private unless its owner chooses otherwise: it connects to the seeds and is passed on to nobody. The seeds have to see its address to send it blocks. A private miner also sends the blocks it finds up to the seeds, so a seed can tell which internet address a block came from, and the block names the CVN address it pays. A wallet that asks a seed for a balance shows it the same link. A host is asked not to keep any of this or pass it on (section 5). Nothing in the program can make sure of that.
3. **Two seeds settle a new private node's first download.** A private node asks nobody but the seeds, so it takes the chain it first downloads as its own once two different seeds hold it. One faulty seed cannot hold it on a wrong chain. Two seeds acting together could.

A public node is settled differently: it waits until one node that is not a seed holds the same chain. That node can be anyone's, a seed host's own second machine included, so this protects against the seeds alone and against nothing more. A private node whose owner names another node with `--connect` is settled by that node or by two seeds, whichever answers first. Naming a node you trust adds a way; it does not take the seeds' way out. See "Private or public" and `--connect` in section 5 of the [Installation Guide](Installation_Guide.md).

**For miners.** Each seed you connect to sees your internet address, and can tell which CVN address you mine to once you find a block. This page says who runs each one. More hosts means more people who see it. That is the cost of not depending on one person. Two more things to know: if no seed answers for a minute and a half, a private node connects to the public nodes it knows of as well, and those see its address; and a seed still running a release from before private nodes existed passes addresses on as it always did.

## 4. Start with a public node

Anyone can run a public node today, without asking, and no trust is placed in it. Public nodes are what holds the network together when the seeds cannot be reached. If you want to help, this is the thing to do first, and it is worth more than one more seed.

A public node that does not mine runs well on a small rented server: `cvn_miner --no-mining` is public unless told otherwise (section 5 of the [Installation Guide](Installation_Guide.md)). On a Linux server, `deploy/install_seed.sh` sets one up as a service ([deploy/README.md](deploy/README.md)); a server it sets up is not a seed unless it is on the list.

Someone who wants to host a seed runs a public node for at least four weeks first. That gives a record of it staying up and keeping in step with the network.

## 5. What is asked of a host

- **A rented server with a fixed address.** Not a home connection: the address is published in the program.
- **Installed from a tagged release.** With `deploy/install_seed.sh` and the release's tag (`bash install_seed.sh NETWORK TAG`), which fetches that release's package and checks its sum ([deploy/README.md](deploy/README.md)); not from the newest source.
- **It does not mine.**
- **Kept up to date.** Updated within 7 days of a release, and always before a height at which a rule changes ([UPGRADES.md](UPGRADES.md) says how such a change is announced).
- **The host can be reached.** On the project's Discord or on GitHub, and answers within 7 days.
- **What it sees stays with it.** The host does not keep, publish or pass on the internet addresses of the nodes that connect to the seed, or which CVN address any of them mines to.
- **Named in public.** By name, or by a handle people know, with the place the server is in. This page lists every seed and who runs it.
- **One seed for each host.** In a different hosting company and a different country from the seeds already on the list. Today that means not Vultr, and not one of the five countries in section 2.

Nobody is paid to host a seed. The project has no funds, and a seed does not mine.

## 6. How a seed is added and removed

A seed is added or removed only in a tagged release, with a line in the release's notes saying who and why.

A seed comes off the list at the next release when:

- it cannot be reached for more than 7 days;
- it is behind the network, or on another chain, for more than 24 hours;
- it is not updated in time;
- it is found mining;
- its host keeps, publishes or passes on the addresses it sees;
- its host cannot be reached.

A host may stop at any time. Say so, and the seed is taken off the list in the next release. Keep it running until then if you can, because older programs still look for it.

## 7. Only one outside host for now

With all six seeds run by one person, "two seeds hold it" guards against one broken server. That is what it was built for.

With two outside hosts, those two together could settle a newly started private node onto a chain of their own. One outside host cannot: a second seed must agree, and the others are the maintainer's.

So one outside host is taken first. Before a second, the program has to count hosts and not machines for this rule. That is a change to how a node behaves and not to the rules of the chain. It is not written yet.

## 8. How to ask

1. Run a public node for at least four weeks.
2. Write on the project's [Discord server](https://discord.gg/7YZwyjnAvF), or open an issue at https://github.com/kalashnikovski/cvn_rust/issues. Say who you are, where the server is and with which company, the address of your public node and since when it has run.
3. The first host is taken on the CVN Testnet, so that the installer, these conditions and the release note have each been done once before the main network.

## Not checked

- No outside host has been taken yet. This procedure has not been used.
- That two seeds acting together could hold a new private node on their own chain follows from reading the program. It has not been tried in a test.
- The figures here (four weeks, 7 days, 24 hours) are first settings. They may change before the main network, and this page will say so if they do.
