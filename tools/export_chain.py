"""Copies a CVN chain out of a running node, for a second program to check.

It asks the node for its blocks the way another node does when it downloads
the chain (GET /blocks/batch?start=N), and keeps every reply exactly as it
came. It only reads: nothing is sent to the node but those requests.

The newest blocks of a chain can still be replaced, so the copy stops a
number of blocks below the newest one (--settle, 100 by default, which is as
far back as a node will ever replace its own blocks).

    python export_chain.py --node http://127.0.0.1:28081 --out FOLDER
        --network devnet --anchor-height N --anchor-header-file FILE

The anchor is the Bitcoin block the network was started from. A program that
replays the chain needs it to build the same first block; leave both out for
a network that has none.
"""
import argparse
import hashlib
import json
import os
import sys
import time
import urllib.request


def get(url):
    with urllib.request.urlopen(url, timeout=60) as reply:
        return reply.read()


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--node", default="http://127.0.0.1:28081", help="the node's download address")
    parser.add_argument("--out", required=True, help="the folder the copy is written to")
    parser.add_argument("--network", required=True, help="the network's name, as the node knows it")
    parser.add_argument("--settle", type=int, default=100, help="how many of the newest blocks to leave out")
    parser.add_argument("--anchor-height", type=int, default=0, help="the Bitcoin height the network started from")
    parser.add_argument("--anchor-header-file", default="", help="a file holding that Bitcoin block's header")
    parser.add_argument("--pause", type=float, default=0.2, help="seconds to wait between requests")
    args = parser.parse_args()

    os.makedirs(args.out, exist_ok=True)
    if any(name.startswith("blocks_") for name in os.listdir(args.out)):
        sys.exit(f"{args.out} already holds a copy of a chain. Choose an empty folder, so that two copies are never mixed.")

    tip = json.loads(get(args.node + "/tip"))
    last_wanted = tip["current_height"] - args.settle
    if last_wanted < 1:
        sys.exit("the chain is too short to have any settled blocks")

    files = []
    previous_hash = None
    genesis_hash = None
    start = 0
    while start <= last_wanted:
        raw = get(f"{args.node}/blocks/batch?start={start}")
        blocks = json.loads(raw)
        if not blocks:
            sys.exit(f"the node sent no blocks from height {start}")
        # The blocks must follow one another with no gap, each naming the one
        # before it. A node that changed its chain between two requests would
        # show here, and the copy is then thrown away, not patched up.
        for offset, block in enumerate(blocks):
            if block["current_height"] != start + offset:
                sys.exit(f"expected block {start + offset} and was sent block {block['current_height']}")
            if previous_hash is not None and block["prev_hash"] != previous_hash:
                sys.exit(f"block {block['current_height']} does not name the block before it: the chain changed while it was being copied. Start again.")
            previous_hash = block["block_hash"]
            if block["current_height"] == 0:
                genesis_hash = block["block_hash"]
        first, last = blocks[0]["current_height"], blocks[-1]["current_height"]
        name = f"blocks_{first:07d}_{last:07d}.json"
        with open(os.path.join(args.out, name), "wb") as f:
            f.write(raw)
        files.append({"file": name, "first_height": first, "last_height": last, "sha256": hashlib.sha256(raw).hexdigest()})
        print(f"{name}  {len(raw):>9} bytes")
        start = last + 1
        time.sleep(args.pause)

    # The last file may run past the last settled block. It is kept whole, as
    # the node sent it, and the list below says where to stop reading.
    last_block = None
    with open(os.path.join(args.out, files[-1]["file"]), "rb") as f:
        for block in json.loads(f.read()):
            if block["current_height"] == last_wanted:
                last_block = block
    if last_block is None:
        sys.exit("the last settled block is missing from what was copied")

    anchor_header = ""
    if args.anchor_header_file:
        with open(args.anchor_header_file, encoding="utf-8") as f:
            anchor_header = f.read().strip().lower()

    manifest = {
        "about": "A copy of a CVN chain, taken from a running node by the requests one node makes of another. "
                 "Each file is one reply, kept byte for byte: a list of blocks. Read the blocks from height 0 to "
                 "last_height and no further; anything above that in the last file was not yet settled.",
        "network": args.network,
        "bitcoin_anchor_height": args.anchor_height,
        "bitcoin_anchor_header": anchor_header,
        "copied_at": int(time.time()),
        "newest_height_when_copied": tip["current_height"],
        "last_height": last_wanted,
        "last_hash": last_block["block_hash"],
        "genesis_hash": genesis_hash,
        "files": files,
    }
    with open(os.path.join(args.out, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(manifest, f, indent=1)
        f.write("\n")
    print(f"blocks 0 to {last_wanted} in {len(files)} files; the last block is {last_block['block_hash']}")


if __name__ == "__main__":
    main()
