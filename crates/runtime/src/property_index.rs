//! Provisional (#304, #344): the property indexes of the query store, made from a typed column and carried over a `patch`.
//!
//! An index ([`NodeOrder`]) lists the positions (in the graph's node list) of the nodes that have a value of one key,
//! ascending by value and, among equal values, by position. It is derived from three things: the column (its `stamp`), the
//! assignment of ids to content rows (its `layout`), and the graph's node list. A `patch` leaves the first two alone and
//! changes the third in a way `ModelIndex::apply_patch` already relies on: the nodes that stay keep their order, removed ones
//! are gone, added ones come last. So the index is carried over by renumbering its positions and merging the added nodes that
//! have a value in; the result is, element for element, what [`build_order`] gives for the new graph (`QueryCache::verify`
//! and the twin test of `tests/content_columns.rs` check it).
use crate::content::{Cell as Stored, Kind};
use crate::property_columns::Column;
use arqlet_query_model::NodeOrder;
use std::cmp::Ordering;

/// The content row of a node or edge the content has none for.
pub(crate) const NONE: u32 = u32::MAX;
/// The new position of a node or edge a patch removed.
pub(crate) const GONE: u32 = u32::MAX;

type Read<'a, T> = fn(Stored<'a>) -> Option<T>;

fn int(c: Stored<'_>) -> Option<i64> {
    match c {
        Stored::Int(i) => Some(i),
        _ => None,
    }
}
fn boolean(c: Stored<'_>) -> Option<bool> {
    match c {
        Stored::Bool(b) => Some(b),
        _ => None,
    }
}
fn float(c: Stored<'_>) -> Option<f64> {
    match c {
        Stored::Float(f) => Some(f),
        _ => None,
    }
}
fn text(c: Stored<'_>) -> Option<&str> {
    match c {
        Stored::Str(s) => Some(s),
        _ => None,
    }
}

/// The value of the column at the node at `position` (through `rows`), if it has one.
fn value_at<'a, T>(
    column: &'a Column,
    rows: &[u32],
    position: u32,
    read: Read<'a, T>,
) -> Option<T> {
    let row = *rows.get(position as usize)?;
    if row == NONE {
        return None;
    }
    read(column.cell(row as usize)?)
}

/// Equal values (`0.0` and `-0.0` are) tie; a value that does not compare (it cannot be, JSON has no NaN) ties too.
fn by_value<T: PartialOrd>(a: &T, b: &T) -> Ordering {
    a.partial_cmp(b).unwrap_or(Ordering::Equal)
}

fn set_bit(bits: &mut [u64], i: usize) {
    bits[i / 64] |= 1 << (i % 64);
}

/// The index of values already sorted: where runs of equal values start, which nodes have a value.
fn finish<T: PartialOrd>(sorted: &[(T, u32)], nodes: usize) -> NodeOrder {
    let mut run_start = vec![0u64; sorted.len().div_ceil(64)];
    let mut present = vec![0u64; nodes.div_ceil(64)];
    for (i, (value, p)) in sorted.iter().enumerate() {
        if i == 0 || sorted[i - 1].0 != *value {
            set_bit(&mut run_start, i);
        }
        set_bit(&mut present, *p as usize);
    }
    NodeOrder {
        order: sorted.iter().map(|(_, p)| *p).collect(),
        run_start,
        present,
    }
}

/// The index of an order of positions, read again from the column (the runs and the presence are made from the values).
fn finish_order<'a, T: PartialOrd>(
    order: Vec<u32>,
    nodes: usize,
    column: &'a Column,
    rows: &[u32],
    read: Read<'a, T>,
) -> NodeOrder {
    let mut run_start = vec![0u64; order.len().div_ceil(64)];
    let mut present = vec![0u64; nodes.div_ceil(64)];
    let mut previous: Option<T> = None;
    for (i, &p) in order.iter().enumerate() {
        let value = value_at(column, rows, p, read);
        let differs = match (&previous, &value) {
            (Some(a), Some(b)) => a != b,
            _ => true,
        };
        if i == 0 || differs {
            set_bit(&mut run_start, i);
        }
        set_bit(&mut present, p as usize);
        previous = value;
    }
    NodeOrder {
        order,
        run_start,
        present,
    }
}

fn build_typed<'a, T: PartialOrd + Copy>(
    column: &'a Column,
    rows: &[u32],
    read: Read<'a, T>,
) -> NodeOrder {
    let mut v: Vec<(T, u32)> = (0..rows.len() as u32)
        .filter_map(|p| Some((value_at(column, rows, p, read)?, p)))
        .collect();
    v.sort_unstable_by(|a, b| by_value(&a.0, &b.0).then(a.1.cmp(&b.1)));
    finish(&v, rows.len())
}

/// Positions of the nodes that have a value of the (typed) column, ascending by value, ties by position. `rows` is the content
/// row of each node of the graph, by position.
pub(crate) fn build_order(column: &Column, kind: Kind, rows: &[u32]) -> NodeOrder {
    match kind {
        Kind::Int => build_typed(column, rows, int),
        Kind::Bool => build_typed(column, rows, boolean),
        Kind::Float => build_typed(column, rows, float),
        Kind::Str => build_typed(column, rows, text),
    }
}

/// `order` after a patch. `map` renumbers the nodes that were there (`None`: nothing was removed, they keep their positions);
/// the nodes at `kept..nodes` are new. `column` and `rows` are the column and the content rows of the new graph's nodes.
fn carry_typed<'a, T: PartialOrd + Copy>(
    mut order: std::sync::Arc<NodeOrder>,
    map: Option<&[u32]>,
    kept: usize,
    column: &'a Column,
    rows: &[u32],
    read: Read<'a, T>,
) -> NodeOrder {
    let nodes = rows.len();
    // The new nodes that have a value, by value and position.
    let mut added: Vec<(T, u32)> = (kept as u32..nodes as u32)
        .filter_map(|p| Some((value_at(column, rows, p, read)?, p)))
        .collect();
    added.sort_unstable_by(|a, b| by_value(&a.0, &b.0).then(a.1.cmp(&b.1)));
    let Some(map) = map else {
        // Nothing renumbered: the order stays, the new nodes with a value are merged in.
        if added.is_empty() {
            let o = std::sync::Arc::make_mut(&mut order);
            o.present.resize(nodes.div_ceil(64), 0);
            return std::mem::take(o);
        }
        let merged = merge(&order.order, &added, column, rows, read);
        return finish_order(merged, nodes, column, rows, read);
    };
    // The nodes that stay, renumbered. A run flag survives when the element before it survives too; otherwise the two
    // values that now meet are compared.
    let old = &*order;
    let mut stay: Vec<u32> = Vec::with_capacity(old.order.len());
    let mut flags = vec![0u64; old.order.len().div_ceil(64)];
    let mut before: Option<usize> = None;
    for (i, &p) in old.order.iter().enumerate() {
        let q = map[p as usize];
        if q == GONE {
            continue;
        }
        let starts = match before {
            None => true,
            Some(b) if b + 1 == i => old.starts_run(i),
            Some(_) => {
                let last = *stay.last().expect("an element stayed before");
                value_at(column, rows, last, read) != value_at(column, rows, q, read)
            }
        };
        if starts {
            set_bit(&mut flags, stay.len());
        }
        stay.push(q);
        before = Some(i);
    }
    let mut present = vec![0u64; nodes.div_ceil(64)];
    for &p in &stay {
        set_bit(&mut present, p as usize);
    }
    if added.is_empty() {
        flags.truncate(stay.len().div_ceil(64));
        return NodeOrder {
            order: stay,
            run_start: flags,
            present,
        };
    }
    let merged = merge(&stay, &added, column, rows, read);
    finish_order(merged, nodes, column, rows, read)
}

/// The positions of `base` (sorted by value, ties by position) with `added` (sorted the same, every position beyond those of
/// `base`) merged in: an element of `base` goes first among equal values, as its position is lower.
fn merge<'a, T: PartialOrd + Copy>(
    base: &[u32],
    added: &[(T, u32)],
    column: &'a Column,
    rows: &[u32],
    read: Read<'a, T>,
) -> Vec<u32> {
    let mut out = Vec::with_capacity(base.len() + added.len());
    let mut at = 0;
    for (value, p) in added {
        while at < base.len() {
            let Some(held) = value_at(column, rows, base[at], read) else {
                break;
            };
            if by_value(&held, value) == Ordering::Greater {
                break;
            }
            out.push(base[at]);
            at += 1;
        }
        out.push(*p);
    }
    out.extend_from_slice(&base[at..]);
    out
}

/// The index `order` of the column, carried over a patch (see [`carry_typed`]); `None` when the column is not typed any more.
pub(crate) fn carry_order(
    order: std::sync::Arc<NodeOrder>,
    column: &Column,
    map: Option<&[u32]>,
    kept: usize,
    rows: &[u32],
) -> Option<NodeOrder> {
    Some(match column.kind()? {
        Kind::Int => carry_typed(order, map, kept, column, rows, int),
        Kind::Bool => carry_typed(order, map, kept, column, rows, boolean),
        Kind::Float => carry_typed(order, map, kept, column, rows, float),
        Kind::Str => carry_typed(order, map, kept, column, rows, text),
    })
}

/// For each of the `old_len` positions of a list, its position in the list after a patch that removed some of them
/// (`GONE`) and appended others: the `kept` first of the new list are those that stayed, in order. `None` when the lists do not
/// say so. `old_id` and `new_id` name the element at a position.
pub(crate) fn renumbering<'a>(
    old_len: usize,
    old_id: impl Fn(usize) -> &'a str,
    kept: usize,
    new_id: impl Fn(usize) -> &'a str,
) -> Option<Vec<u32>> {
    let mut map = vec![GONE; old_len];
    let mut j = 0usize;
    for (i, slot) in map.iter_mut().enumerate() {
        if j < kept && new_id(j) == old_id(i) {
            *slot = j as u32;
            j += 1;
        }
    }
    (j == kept).then_some(map)
}
