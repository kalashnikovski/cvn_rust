"""Answers for the root of a block's transactions, worked out apart from the
Rust code (crates/cvn-core/src/transactions_root.rs) and by another way: row
by row from the bottom, with a hash left over at the end of a row going up
unpaired. The Rust code splits a list from the top. The two ways give the
tree of RFC 6962. Run: python root_answers.py
"""
import hashlib

def h(text):
    return hashlib.sha256(text.encode()).hexdigest()

def content(i):
    return h(f"transaction {i}")

def leaf(c):
    return h("CVN_TX_LEAF_V1|" + c)

def pair(a, b):
    return h("CVN_TX_PAIR_V1|" + a + "|" + b)

def rows(leaves):
    out = [list(leaves)]
    while len(out[-1]) > 1:
        row = out[-1]
        up = [pair(row[i], row[i + 1]) for i in range(0, len(row) - 1, 2)]
        if len(row) % 2:
            up.append(row[-1])
        out.append(up)
    return out

def root(leaves):
    return h("CVN_TX_NONE_V1|") if not leaves else rows(leaves)[-1][0]

def digest(n):
    return h(f"CVN_BLOCK_TXS_V3|{n}|" + root([leaf(content(i)) for i in range(n)]))

def path(n, place):
    out = []
    for row in rows([leaf(content(i)) for i in range(n)])[:-1]:
        other = place ^ 1
        if other < len(row):
            out.append(row[other])
        place //= 2
    return out

for n in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 500, 501]:
    print(f'    ({n}, "{digest(n)}"),')
for n, place in [(1, 0), (2, 1), (5, 4), (7, 2), (500, 499), (500, 255), (501, 500), (501, 255)]:
    print(f"path {n} {place}:")
    for step in path(n, place):
        print(f'        "{step}",')
