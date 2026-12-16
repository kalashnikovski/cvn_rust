#!/usr/bin/env python3
"""Check the start of a Covenant Standard (CVN) network against what was promised.

    python check_launch.py http://HOST:PORT
    python check_launch.py http://HOST:PORT --bitcoin --address CVN_...

It asks one node for the first blocks of its chain and checks them itself. It
needs Python 3 and nothing else, changes nothing, and sends the node nothing but
requests for blocks. Ask more than one node: a single node can only show you
the chain it holds.

What it checks:

  1. The first block pays nobody, and names the Bitcoin block it starts from.
  2. With --bitcoin: that Bitcoin block is the one at that height on a public
     Bitcoin explorer, and the first block is dated two hours before it.
  3. Blocks follow one another, each dated later than the one before.
  4. No more than 50 CVN of new coins per block has been created, in total.
  5. Difficulty in the first 20 blocks never went below where it started.
  6. Difficulty never rose faster than the rule allows (about 6% a block).
  7. How many blocks the first hour, day and week really held, beside the
     schedule of one every 45 seconds.
  8. Which addresses mined the first hour and the first day, and with
     --address, what one address earned.

Checks 1 to 6 pass or fail. 7 and 8 are figures for you to judge.
"""

import argparse
import json
import sys
import urllib.request

UNITS_PER_CVN = 100_000_000
REWARD_UNITS = 50 * UNITS_PER_CVN  # the reward for the first seven years
BLOCK_SECONDS = 45
LAUNCH_BLOCKS = 20                 # difficulty cannot fall below its start in these
RELIEF_AFTER_SECONDS = 360         # a block this late is mined at a halved difficulty
BITCOIN_ALLOWANCE = 2 * 60 * 60    # the first block is dated this long before its Bitcoin block
# The largest step up in one block: e^((44*200 + 1800) / 180000), see
# retarget_anchored in crates/cvn-core/src/difficulty.rs (heartbeatRetargetAnchored
# in the Go program).
MAX_RISE = 1.06066


def fetch_json(url, timeout=30):
    request = urllib.request.Request(url, headers={"User-Agent": "cvn-check-launch"})
    with urllib.request.urlopen(request, timeout=timeout) as answer:
        return json.loads(answer.read().decode("utf-8"))


def fetch_text(url, timeout=30):
    request = urllib.request.Request(url, headers={"User-Agent": "cvn-check-launch"})
    with urllib.request.urlopen(request, timeout=timeout) as answer:
        return answer.read().decode("utf-8").strip()


def fetch_blocks(node, last_height):
    """Blocks 0 to last_height, in the batches the node hands out."""
    blocks = []
    while len(blocks) <= last_height:
        batch = fetch_json(f"{node}/blocks/batch?start={len(blocks)}")
        if not batch:
            break
        for block in batch:
            if block["current_height"] != len(blocks):
                raise SystemExit(f"The node sent block {block['current_height']} where block {len(blocks)} was asked for.")
            blocks.append(block)
            if len(blocks) > last_height:
                break
    return blocks


def reward_and_fees(block):
    """What a block's reward transaction pays, and the fees of its transfers, in units."""
    paid = 0
    fees = 0
    for position, tx in enumerate(block["transactions"]):
        outputs = sum(int(o["amount"]) for o in tx.get("outputs") or [])
        inputs = tx.get("inputs") or []
        if position == 0 and not inputs:
            paid = outputs
            continue
        fees += sum(int(i.get("amount_units", 0)) for i in inputs) - outputs
    return paid, fees


def cvn(units):
    return f"{units / UNITS_PER_CVN:,.4f}".rstrip("0").rstrip(".")


class Report:
    def __init__(self):
        self.failed = 0

    def check(self, passed, text):
        if not passed:
            self.failed += 1
        print(("  PASS  " if passed else "  FAIL  ") + text)

    def note(self, text):
        print("        " + text)


def main():
    parser = argparse.ArgumentParser(description="Check the start of a CVN network against what was promised.")
    parser.add_argument("node", help="a node's address, for example http://207.148.67.11:18081")
    parser.add_argument("--days", type=float, default=7, help="how many days of blocks to check from the start (default 7)")
    parser.add_argument("--bitcoin", action="store_true", help="also look the Bitcoin block up on mempool.space")
    parser.add_argument("--address", help="report what this mining address earned in the blocks checked")
    parser.add_argument("--start-difficulty", type=int, help="the starting difficulty the network published, to compare")
    args = parser.parse_args()
    node = args.node.rstrip("/")
    report = Report()

    tip = fetch_json(f"{node}/tip")
    tip_height = int(tip["current_height"])
    wanted = min(tip_height, int(args.days * 86400 / BLOCK_SECONDS))
    print(f"Node {node} holds {tip_height:,} blocks. Checking the first {wanted:,}.")
    blocks = fetch_blocks(node, wanted)
    if len(blocks) < 2:
        raise SystemExit("The node has no blocks after the first one yet. There is nothing to check.")
    first = blocks[0]

    print("\n1. The first block")
    paid_out = sum(int(o["amount"]) for tx in first["transactions"] for o in tx.get("outputs") or [])
    spends = sum(len(tx.get("inputs") or []) for tx in first["transactions"])
    report.check(paid_out == 0 and spends == 0, f"The first block pays nobody (it pays {cvn(paid_out)} CVN).")
    statement = first.get("guard_matrix", "")
    report.note(f"Written in it: {statement}")
    parts = [p.strip() for p in statement.split("|")]
    bitcoin_height = bitcoin_hash = None
    if len(parts) == 4 and parts[2].startswith("Bitcoin block "):
        bitcoin_height, bitcoin_hash = int(parts[2].split()[-1]), parts[3]
        report.check(True, f"It names Bitcoin block {bitcoin_height:,} as its starting point.")
    else:
        report.check(False, "It names no Bitcoin block, so it proves nothing about when it started.")

    launch_time = first["timestamp"] + BITCOIN_ALLOWANCE if bitcoin_height else blocks[1]["timestamp"]

    if args.bitcoin and bitcoin_height:
        print("\n2. The Bitcoin block (asked of mempool.space)")
        found = fetch_text(f"https://mempool.space/api/block-height/{bitcoin_height}")
        report.check(found == bitcoin_hash, f"Bitcoin block {bitcoin_height:,} is {found}, the hash written in the first block.")
        details = fetch_json(f"https://mempool.space/api/block/{bitcoin_hash}")
        report.check(first["timestamp"] == details["timestamp"] - BITCOIN_ALLOWANCE,
                     "The first block is dated two hours before that Bitcoin block.")
        launch_time = details["timestamp"]
    else:
        print("\n2. The Bitcoin block: not looked up (run again with --bitcoin, or compare the hash above on any Bitcoin explorer).")

    print("\n3. The chain")
    linked = all(blocks[h]["prev_hash"] == blocks[h - 1]["block_hash"] for h in range(1, len(blocks)))
    report.check(linked, "Every block names the block before it.")
    in_order = all(blocks[h]["timestamp"] > blocks[h - 1]["timestamp"] for h in range(1, len(blocks)))
    report.check(in_order, "Every block is dated later than the one before it.")

    print("\n4. New coins")
    created = 0
    most_over = 0
    mined_by = {}
    for block in blocks[1:]:
        paid, fees = reward_and_fees(block)
        created += paid - fees
        allowed = REWARD_UNITS * block["current_height"]
        most_over = max(most_over, created - allowed)
        reward_tx = block["transactions"][0]
        for output in reward_tx.get("outputs") or []:
            mined_by.setdefault(block["current_height"], []).append((output["recipient"], int(output["amount"])))
    last = blocks[-1]["current_height"]
    report.check(most_over <= 0, f"New coins through block {last:,}: {cvn(created)} CVN. The rules allow at most {cvn(REWARD_UNITS * last)} CVN.")
    report.note("(New coins are what reward transactions paid, less the fees in their blocks. A block may pay less than it could.)")

    print("\n5. Difficulty at the start")
    start = blocks[1]["difficulty"]
    report.note(f"Block 1 was mined at difficulty {start:,}: the starting difficulty.")
    if args.start_difficulty:
        report.check(start == args.start_difficulty, f"That is the published starting difficulty ({args.start_difficulty:,}).")
    window = blocks[1:LAUNCH_BLOCKS + 1]
    lowest = min(b["difficulty"] for b in window)
    report.check(lowest >= start, f"In the first {len(window)} blocks difficulty never went below it (lowest {lowest:,}).")

    print("\n6. How fast difficulty rose")
    worst = 0.0
    for h in range(2, len(blocks)):
        parent_was_late = blocks[h - 1]["timestamp"] - blocks[h - 2]["timestamp"] >= RELIEF_AFTER_SECONDS
        if parent_was_late:
            continue  # the block after a late one starts from what the late one would have had without relief
        # Difficulty is a whole number, so allow for the rounding of one unit.
        worst = max(worst, (blocks[h]["difficulty"] - 1) / blocks[h - 1]["difficulty"])
    report.check(worst <= MAX_RISE, f"No block raised difficulty by more than the rule allows (largest step x{worst:.5f}, limit x{MAX_RISE}).")
    report.note(f"Difficulty now, at block {last:,}: {blocks[-1]['difficulty']:,} ({blocks[-1]['difficulty'] / start:,.1f} times the start).")

    print("\n7. How many blocks the start held (for you to judge)")
    report.note(f"Counted from {launch_time} (seconds since 1970): " + ("the Bitcoin block's own time." if bitcoin_height else "the date of block 1."))
    for label, seconds in (("hour", 3600), ("day", 86400), ("7 days", 7 * 86400)):
        if blocks[-1]["timestamp"] < launch_time + seconds:
            report.note(f"First {label}: not over yet in the blocks checked.")
            continue
        held = sum(1 for b in blocks[1:] if b["timestamp"] <= launch_time + seconds)
        schedule = seconds // BLOCK_SECONDS
        report.note(f"First {label}: {held:,} blocks, {cvn(held * REWARD_UNITS)} CVN at most. On schedule: {schedule:,} blocks.")
    span = blocks[-1]["timestamp"] - blocks[1]["timestamp"]
    if last > 1:
        report.note(f"Average time between blocks 1 and {last:,}: {span / (last - 1):.1f} seconds (the target is 45).")

    print("\n8. Who mined the start (for you to judge)")
    for label, upto in (("an hour of blocks on schedule", 80), ("a day of blocks on schedule", 1920)):
        if last < upto:
            continue
        totals = {}
        for h in range(1, upto + 1):
            for recipient, amount in mined_by.get(h, []):
                totals[recipient] = totals.get(recipient, 0) + amount
        everything = sum(totals.values()) or 1
        report.note(f"Blocks 1 to {upto:,} ({label}): addresses paid: {len(totals)}.")
        for recipient, amount in sorted(totals.items(), key=lambda item: -item[1])[:5]:
            report.note(f"   {recipient}  {cvn(amount)} CVN  {amount * 100 / everything:.1f}%")
    if args.address:
        earned = sum(amount for outputs in mined_by.values() for recipient, amount in outputs if recipient == args.address)
        everything = sum(amount for outputs in mined_by.values() for _, amount in outputs) or 1
        report.note(f"{args.address} was paid {cvn(earned)} CVN in blocks 1 to {last:,}: {earned * 100 / everything:.1f}% of what was paid.")

    print()
    if report.failed:
        print(f"{report.failed} check(s) FAILED on this node's chain.")
        return 1
    print("Every check passed on this node's chain. Ask another node as well.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
