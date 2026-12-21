//! Provisional (#592, ADR 0045 I2): the content hash of a node row and of an edge row, for a store that writes only the delta.
//!
//! `HASH_VERSION` 1: the first 128 bits of SHA-256 over a canonical encoding. A record is a tag byte (`1` node, `2` edge) and its
//! fields in a fixed order. A string is its UTF-8 byte length as a `u64` little endian and the bytes; an optional field is `0x00`
//! (absent) or `0x01` and the value; `weight` is four bytes little endian. The payload (the properties) is absent when the element
//! has none, otherwise canonical JSON as a string: keys sorted bytewise, no whitespace, an integer that fits `i64` or `u64` as its
//! decimal digits and any other number as `float_text` writes it (a float with an integer value stays a float, `1.0` and `1` differ). The hash covers
//! kind, label, parent, shape, ends, weight and properties, not layout geometry. A change of the encoding is a new version.
//!
//! More row kinds (ADR 0057, D5; they change no existing hash, so the version stays 1): tag `3` a membership (dimension, group and
//! node as strings), tag `5` an unresolved edge (the fields of an edge). Tag `4` is reserved for the graph-level row, not built.
use crate::{Edge, Node, NodeShape};
use serde_json::Value;
use std::collections::BTreeMap;

/// The version of the encoding and of the function, carried in every answer that holds a hash.
pub const HASH_VERSION: u32 = 1;

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

fn compress(h: &mut [u32; 8], block: &[u8]) {
    let mut w = [0u32; 64];
    for (i, c) in block.chunks_exact(4).enumerate() {
        w[i] = u32::from_be_bytes([c[0], c[1], c[2], c[3]]);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }
    let mut v = *h;
    for i in 0..64 {
        let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
        let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
        let t1 = v[7]
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(K[i])
            .wrapping_add(w[i]);
        let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
        let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
        let t2 = s0.wrapping_add(maj);
        v = [
            t1.wrapping_add(t2),
            v[0],
            v[1],
            v[2],
            v[3].wrapping_add(t1),
            v[4],
            v[5],
            v[6],
        ];
    }
    for (a, b) in h.iter_mut().zip(v) {
        *a = a.wrapping_add(b);
    }
}

/// SHA-256 (FIPS 180-4).
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut blocks = data.chunks_exact(64);
    for block in &mut blocks {
        compress(&mut h, block);
    }
    let rest = blocks.remainder();
    let mut tail = [0u8; 128];
    tail[..rest.len()].copy_from_slice(rest);
    tail[rest.len()] = 0x80;
    let used = if rest.len() < 56 { 64 } else { 128 };
    let bits = (data.len() as u64).wrapping_mul(8);
    tail[used - 8..used].copy_from_slice(&bits.to_be_bytes());
    for block in tail[..used].chunks_exact(64) {
        compress(&mut h, block);
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// The hash of a canonical record: the first 128 bits of its SHA-256 as 32 lower-case hex digits.
fn hash_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let digest = sha256(bytes);
    let mut out = String::with_capacity(32);
    for b in &digest[..16] {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 15) as usize] as char);
    }
    out
}

/// Provisional (#600, ADR 0046 stage 3): the 16 bytes of a hash written as 32 lower-case hex digits.
pub fn hash_to_hex(hash: &[u8; 16]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(32);
    for b in hash {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 15) as usize] as char);
    }
    out
}

/// Provisional (#600): the inverse of `hash_to_hex`; `None` unless the text is 32 lower-case hex digits.
pub fn hex_to_hash(text: &str) -> Option<[u8; 16]> {
    let b = text.as_bytes();
    if b.len() != 32 {
        return None;
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut out = [0u8; 16];
    for i in 0..16 {
        out[i] = digit(b[2 * i])? << 4 | digit(b[2 * i + 1])?;
    }
    Some(out)
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u64).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn put_opt(out: &mut Vec<u8>, s: Option<&str>) {
    match s {
        None => out.push(0),
        Some(s) => {
            out.push(1);
            put_str(out, s);
        }
    }
}

fn json_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The canonical text of a float (`HASH_VERSION` 1), the same in every language: the shortest digits that read back as the same
/// `f64`, written in plain decimal when the decimal exponent `x` (of `d.ddd` times ten to the `x`) is from -4 to 15, with at
/// least one digit after the point (`1000.0`, `0.0001`, `-0.0`); otherwise as `d[.ddd]e<x>` with no `+` and no padding (`1e21`,
/// `1e-7`, `1.5e300`). An integer that fits `i64` or `u64` is not a float: it is its decimal digits.
pub fn float_text(f: f64) -> String {
    let sci = format!("{:e}", f.abs());
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let sign = if f.is_sign_negative() { "-" } else { "" };
    if !(-4..16).contains(&exp) {
        return format!("{sign}{mantissa}e{exp}");
    }
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let body = if exp >= 0 {
        let at = exp as usize + 1;
        let int = format!("{digits:0<at$}");
        let (int, frac) = int.split_at(at);
        format!("{int}.{}", if frac.is_empty() { "0" } else { frac })
    } else {
        format!("0.{}{digits}", "0".repeat((-exp - 1) as usize))
    };
    format!("{sign}{body}")
}

/// Canonical JSON of a value: keys sorted bytewise, no whitespace, only `"`, `\`, `\n`, `\r`, `\t`, `\b`, `\f` and the other control
/// characters (as `\u00xx`) escaped.
pub fn canonical_json(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(i), _) => out.push_str(&i.to_string()),
            (_, Some(u)) => out.push_str(&u.to_string()),
            _ => out.push_str(&float_text(n.as_f64().unwrap_or(0.0))),
        },
        Value::String(s) => json_string(out, s),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical_json(x, out);
            }
            out.push(']');
        }
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort_unstable_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                json_string(out, k);
                out.push(':');
                canonical_json(&m[k], out);
            }
            out.push('}');
        }
    }
}

fn put_payload(out: &mut Vec<u8>, payload: Option<&BTreeMap<String, Value>>) {
    match payload.filter(|p| !p.is_empty()) {
        None => out.push(0),
        Some(p) => {
            let object = Value::Object(p.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
            let mut text = String::new();
            canonical_json(&object, &mut text);
            out.push(1);
            put_str(out, &text);
        }
    }
}

/// The name of a node's shape in the encoding (the serialized name, never a number).
fn shape_name(shape: NodeShape) -> &'static str {
    match shape {
        NodeShape::Rect => "rect",
        NodeShape::Square => "square",
        NodeShape::Circle => "circle",
        NodeShape::BusLine => "busLine",
        NodeShape::Triangle => "triangle",
        NodeShape::Polygon => "polygon",
    }
}

/// The content hash of a node row with its properties (`None`: it has none).
pub fn node_hash(node: &Node, payload: Option<&BTreeMap<String, Value>>) -> String {
    let mut out = vec![1u8];
    put_str(&mut out, &node.id);
    put_str(&mut out, &node.kind);
    put_str(&mut out, &node.label);
    put_opt(&mut out, node.parent_id.as_deref());
    put_str(&mut out, shape_name(node.shape));
    // Provisional (#771): the geometry of a triangle or polygon joins the hash only when present, so other rows keep theirs.
    if node.apex != crate::Apex::default() {
        put_str(&mut out, &format!("{:?}", node.apex));
    }
    if let Some(points) = &node.points {
        for v in points.iter().flatten() {
            out.extend_from_slice(&v.to_bits().to_le_bytes());
        }
    }
    put_payload(&mut out, payload);
    hash_hex(&out)
}

/// The content hash of an edge row with its properties (`None`: it has none).
pub fn edge_hash(edge: &Edge, payload: Option<&BTreeMap<String, Value>>) -> String {
    let mut out = vec![2u8];
    put_str(&mut out, &edge.id);
    put_str(&mut out, &edge.kind);
    put_str(&mut out, &edge.source);
    put_opt(&mut out, edge.target.as_deref());
    match edge.weight {
        None => out.push(0),
        Some(w) => {
            out.push(1);
            out.extend_from_slice(&w.to_le_bytes());
        }
    }
    put_payload(&mut out, payload);
    hash_hex(&out)
}

/// Provisional (ADR 0057, D5): the content hash of a membership row, the pair of a node and a group of a dimension.
pub fn membership_hash(dimension: &str, group: &str, node: &str) -> String {
    let mut out = vec![3u8];
    put_str(&mut out, dimension);
    put_str(&mut out, group);
    put_str(&mut out, node);
    hash_hex(&out)
}

/// Provisional (ADR 0057, D5): the content hash of an unresolved edge row: the encoding of an edge under its own tag, so an edge
/// and an unresolved edge of one id never share a hash.
pub fn unresolved_edge_hash(edge: &Edge, payload: Option<&BTreeMap<String, Value>>) -> String {
    let mut out = vec![5u8];
    put_str(&mut out, &edge.id);
    put_str(&mut out, &edge.kind);
    put_str(&mut out, &edge.source);
    put_opt(&mut out, edge.target.as_deref());
    match edge.weight {
        None => out.push(0),
        Some(w) => {
            out.push(1);
            out.extend_from_slice(&w.to_le_bytes());
        }
    }
    put_payload(&mut out, payload);
    hash_hex(&out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hex(d: [u8; 32]) -> String {
        d.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn sha256_matches_the_fips_vectors() {
        assert_eq!(
            hex(sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        // the padding's edges: 55 bytes fit one block, 56 need two, 63 and 64, and 119 (two blocks, 120 would add a third)
        for (n, want) in [
            (
                55,
                "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318",
            ),
            (
                56,
                "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a",
            ),
            (
                63,
                "7d3e74a05d7db15bce4ad9ec0658ea98e3f06eeecf16b4c6fff2da457ddc2f34",
            ),
            (
                64,
                "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb",
            ),
            (
                119,
                "31eba51c313a5c08226adf18d4a359cfdfd8d2e816b13f4af952f7ea6584dcfb",
            ),
        ] {
            assert_eq!(hex(sha256(&vec![b'a'; n])), want, "{n} bytes");
        }
        assert_eq!(
            hex(sha256(&vec![b'a'; 1_000_000])),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    fn node(parent: Option<&str>) -> Node {
        Node {
            apex: Default::default(),
            points: None,
            id: "n1".into(),
            kind: "k".into(),
            label: "L".into(),
            parent_id: parent.map(String::from),
            shape: Default::default(),
        }
    }

    #[test]
    fn rows_differ_where_their_content_differs() {
        let none = node_hash(&node(None), None);
        assert_eq!(none.len(), 32);
        assert_ne!(
            none,
            node_hash(&node(Some("")), None),
            "absent and empty parent differ"
        );
        let empty = BTreeMap::new();
        assert_eq!(
            none,
            node_hash(&node(None), Some(&empty)),
            "no properties and an empty map are one"
        );
        let a: BTreeMap<String, Value> = [("x".to_string(), json!(1))].into();
        let b: BTreeMap<String, Value> = [("x".to_string(), json!(1.0))].into();
        assert_ne!(
            node_hash(&node(None), Some(&a)),
            node_hash(&node(None), Some(&b)),
            "1 and 1.0 differ"
        );
        let mut other = node(None);
        other.id = "n".into();
        other.kind = "1k".into();
        assert_ne!(
            none,
            node_hash(&other, None),
            "string lengths are part of the encoding"
        );
    }

    /// Pinned (and equal to `tools/row-diff-oracle.py`, which computes it with hashlib): a platform that hashes differently
    /// breaks this, and a change of the encoding must raise `HASH_VERSION`.
    #[test]
    fn a_hash_is_pinned() {
        let p: BTreeMap<String, Value> = [
            ("x".to_string(), json!(1)),
            ("y".to_string(), json!([true, null])),
        ]
        .into();
        assert_eq!(
            node_hash(&node(None), Some(&p)),
            "922b762db8f84e42e52476c60800288e"
        );
    }

    /// Pinned and equal to the oracle's: floats with exponents, an integer-valued float, a negative integer.
    #[test]
    fn a_hash_with_exponent_floats_is_pinned() {
        let p: BTreeMap<String, Value> = [
            ("big", json!(1e21)),
            ("tiny", json!(1e-7)),
            ("edge", json!(1.5e300)),
            ("whole", json!(1000.0)),
            ("neg", json!(-2.5e-10)),
            ("i", json!(-3)),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        assert_eq!(
            node_hash(&node(None), Some(&p)),
            "8eb4858845f8f8cf6fe55ac8de54314d"
        );
    }

    #[test]
    fn floats_have_one_canonical_text() {
        for (f, want) in [
            (1e21, "1e21"),
            (1e-7, "1e-7"),
            (1e16, "1e16"),
            (1e15, "1000000000000000.0"),
            (0.0001, "0.0001"),
            (0.00001, "1e-5"),
            (1.5, "1.5"),
            (-0.0, "-0.0"),
            (0.0, "0.0"),
            (1000.0, "1000.0"),
            (123456.789, "123456.789"),
            (-2.5e-10, "-2.5e-10"),
            (5e-324, "5e-324"),
            (f64::MAX, "1.7976931348623157e308"),
            (0.1, "0.1"),
            (12345678901234567.0, "1.2345678901234568e16"),
            (0.30000000000000004, "0.30000000000000004"),
        ] {
            assert_eq!(float_text(f), want);
        }
        let mut out = String::new();
        canonical_json(
            &json!([
                1,
                1.0,
                1e21,
                1e-7,
                18446744073709551615u64,
                -9223372036854775808i64
            ]),
            &mut out,
        );
        assert_eq!(
            out,
            "[1,1.0,1e21,1e-7,18446744073709551615,-9223372036854775808]"
        );
    }

    #[test]
    fn canonical_json_sorts_keys_and_leaves_no_space() {
        let mut out = String::new();
        canonical_json(
            &json!({"b": [1, 2.5, null], "a": {"z": "q\"\n", "y": true}}),
            &mut out,
        );
        assert_eq!(out, r#"{"a":{"y":true,"z":"q\"\n"},"b":[1,2.5,null]}"#);
    }
}
