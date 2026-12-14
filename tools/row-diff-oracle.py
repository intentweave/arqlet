#!/usr/bin/env python3
"""Independent oracle of `exportRows` and `diffRows` (#592, ADR 0045 I2, hashVersion 1).

It shares no code with the engine: SHA-256 comes from hashlib, the canonical encoding is written here from the description in
`crates/model/src/rowhash.rs`, and the diff is a naive comparison of two dictionaries.

    row-diff-oracle.py export REVISION.json            rows [{kind, id, hash}] in id order
    row-diff-oracle.py diff BASE.json REVISION.json    rows [{op, kind, id, hash}] (and `from` for a change) in id order

A revision file is {"graph": {nodes, edges}, "payload": {"nodes": {id: {...}}, "edges": {id: {...}}}} (payload optional).
Edges whose source or target is not a node are left out, as an import leaves unresolved edges out. Floats are written in the
canonical form `float_text` below (the same as `rowhash::float_text`).
"""
import decimal
import hashlib
import json
import math
import struct
import sys


def s(text):
    raw = text.encode("utf-8")
    return struct.pack("<Q", len(raw)) + raw


def opt(text):
    return b"\x00" if text is None else b"\x01" + s(text)


def float_text(f):
    """The canonical float text of hashVersion 1: shortest round-trip digits, plain decimal for decimal exponents -4..15 (at
    least one digit after the point), otherwise d[.ddd]e<x> with no plus sign and no padding."""
    sign = "-" if math.copysign(1.0, f) < 0 else ""
    sign_, digits, exp = decimal.Decimal(repr(abs(f))).as_tuple()
    digits = "".join(map(str, digits)).rstrip("0") or "0"
    # exponent of d.ddd x 10^x
    x = exp + len("".join(map(str, decimal.Decimal(repr(abs(f))).as_tuple().digits))) - 1
    if f == 0:
        x = 0
    if x < -4 or x >= 16:
        return sign + digits[0] + ("." + digits[1:] if len(digits) > 1 else "") + "e" + str(x)
    if x >= 0:
        body = digits.ljust(x + 1, "0")
        return sign + body[: x + 1] + "." + (body[x + 1 :] or "0")
    return sign + "0." + "0" * (-x - 1) + digits


def canonical(v):
    if v is None:
        return "null"
    if v is True:
        return "true"
    if v is False:
        return "false"
    if isinstance(v, int):
        return str(v)
    if isinstance(v, float):
        return float_text(v)
    if isinstance(v, str):
        return json.dumps(v, ensure_ascii=False)
    if isinstance(v, list):
        return "[" + ",".join(canonical(x) for x in v) + "]"
    keys = sorted(v, key=lambda k: k.encode("utf-8"))
    return "{" + ",".join(json.dumps(k, ensure_ascii=False) + ":" + canonical(v[k]) for k in keys) + "}"


def payload(props):
    if not props:
        return b"\x00"
    return b"\x01" + s(canonical(props))


def digest(raw):
    return hashlib.sha256(raw).digest()[:16].hex()


def node_hash(n, props):
    raw = b"\x01" + s(n["id"]) + s(n["kind"]) + s(n["label"]) + opt(n.get("parentId")) + s(n.get("shape", "rect"))
    return digest(raw + payload(props))


def edge_hash(e, props):
    weight = b"\x00" if e.get("weight") is None else b"\x01" + struct.pack("<I", e["weight"])
    raw = b"\x02" + s(e["id"]) + s(e["kind"]) + s(e["source"]) + opt(e.get("target")) + weight
    return digest(raw + payload(props))


def rows(path):
    with open(path, encoding="utf-8") as f:
        doc = json.load(f)
    graph, props = doc["graph"], doc.get("payload") or {}
    ids = {n["id"] for n in graph["nodes"]}
    out = {}
    for n in graph["nodes"]:
        out[("node", n["id"])] = node_hash(n, (props.get("nodes") or {}).get(n["id"]))
    for e in graph["edges"]:
        if e["source"] in ids and e.get("target") in ids:
            out[("edge", e["id"])] = edge_hash(e, (props.get("edges") or {}).get(e["id"]))
    return out


def order(key):
    # nodes before edges, then the id's UTF-8 bytes
    return (key[0] != "node", key[1].encode("utf-8"))


def main(argv):
    if len(argv) == 3 and argv[1] == "export":
        rev = rows(argv[2])
        result = [{"kind": k, "id": i, "hash": h} for (k, i), h in sorted(rev.items(), key=lambda kv: order(kv[0]))]
    elif len(argv) == 4 and argv[1] == "diff":
        base, head = rows(argv[2]), rows(argv[3])
        result = []
        for key in sorted(set(base) | set(head), key=order):
            kind, ident = key
            if key not in base:
                result.append({"op": "add", "kind": kind, "id": ident, "hash": head[key]})
            elif key not in head:
                result.append({"op": "remove", "kind": kind, "id": ident, "hash": base[key]})
            elif base[key] != head[key]:
                result.append({"op": "change", "kind": kind, "id": ident, "hash": head[key], "from": base[key]})
    else:
        sys.exit(__doc__)
    print(json.dumps(result))


main(sys.argv)
