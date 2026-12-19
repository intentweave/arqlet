//! Provisional (#304, ADR 0023 R1): the in-memory form of a session's content. The JSON boundary (`payload`, `content`, the
//! change log, export and load) does not see it: what goes in comes out as the same JSON, byte for byte.
//!
//! One side (nodes or edges) holds **rows**, one per id that has (or had) properties, numbered in the order the ids first
//! came; and **columns**, one per property key, indexed by row. A column is typed while its values are uniform (booleans as
//! bits, integers as `i64`, floats as `f64`, strings in one arena) and generic (JSON values) when they are not, with a
//! presence bit per row: a row that lacks the key is not a row that has `null` (a `null` is a present generic value).
//! A numeric JSON value is typed as it is in `serde_json`: an integer that fits `i64` is an integer, any other number
//! with a fraction or exponent is a float, and an integer beyond `i64` stays generic, so reading it back gives the very
//! same JSON number, and the query layer meets the same value it met in the map form (it refuses what it refused).
//!
//! Rows keep their number until the side is cleared (a row whose last key goes is *dead*, not removed, so that a key that
//! comes back finds its row). `layout` names the assignment of ids to rows and `Column::stamp` the contents of one column;
//! both are numbers no two states of a session share (a counter of the process), so that something derived from them (the
//! query layer's row map and property indexes) is valid exactly while the number is unchanged.
use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::{Map, Number, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};

/// Properties by id: id → key → value. Values are JSON (null, boolean, integer, float, string, list, map); an integer stays
/// an integer. The form content is read from and written to; a side keeps columns instead.
pub type Properties = BTreeMap<String, BTreeMap<String, Value>>;

static STAMPS: AtomicU64 = AtomicU64::new(1);

/// A number no state of any column or row assignment had before.
fn fresh() -> u64 {
    STAMPS.fetch_add(1, Ordering::Relaxed)
}

/// What a column holds, when it is typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bool,
    Int,
    Float,
    Str,
}

/// One value of a column, borrowed.
#[derive(Clone, Copy, Debug)]
pub enum Cell<'a> {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(&'a str),
    /// A generic value (a list, a map, `null`, an integer beyond `i64`, or any value of a column that is not uniform).
    Json(&'a Value),
}

/// Strings of a column: one arena and a span per row.
#[derive(Clone, Debug, Default)]
struct StrCol {
    bytes: String,
    span: Vec<(u32, u32)>,
    /// Bytes of the arena no present row refers to any more.
    garbage: usize,
}

#[derive(Clone, Debug)]
enum Data {
    /// No value is present (the column has no type yet).
    Empty,
    Bool(Vec<u64>),
    Int(Vec<i64>),
    Float(Vec<f64>),
    Str(StrCol),
    Any(Vec<Value>),
}

#[derive(Clone, Debug)]
struct Page {
    present: Vec<u64>,
    count: usize,
    data: Data,
}

fn bit(bits: &[u64], i: usize) -> bool {
    bits.get(i / 64).is_some_and(|w| w >> (i % 64) & 1 == 1)
}

fn set_bit(bits: &mut Vec<u64>, i: usize, on: bool) {
    let w = i / 64;
    if bits.len() <= w {
        if !on {
            return;
        }
        bits.resize(w + 1, 0);
    }
    if on {
        bits[w] |= 1 << (i % 64);
    } else {
        bits[w] &= !(1 << (i % 64));
    }
}

fn kind_of(v: &Value) -> Option<Kind> {
    match v {
        Value::Bool(_) => Some(Kind::Bool),
        Value::Number(n) if n.as_i64().is_some() => Some(Kind::Int),
        Value::Number(n) if n.is_f64() => Some(Kind::Float),
        Value::String(_) => Some(Kind::Str),
        _ => None,
    }
}

impl Page {
    fn new() -> Page {
        Page {
            present: Vec::new(),
            count: 0,
            data: Data::Empty,
        }
    }

    /// The type of the values, when the column is uniform (and not empty).
    fn kind(&self) -> Option<Kind> {
        match self.data {
            Data::Bool(_) => Some(Kind::Bool),
            Data::Int(_) => Some(Kind::Int),
            Data::Float(_) => Some(Kind::Float),
            Data::Str(_) => Some(Kind::Str),
            Data::Empty | Data::Any(_) => None,
        }
    }

    fn is_present(&self, row: usize) -> bool {
        bit(&self.present, row)
    }

    /// The value at `row`, if present.
    fn cell(&self, row: usize) -> Option<Cell<'_>> {
        if !bit(&self.present, row) {
            return None;
        }
        Some(match &self.data {
            Data::Empty => return None,
            Data::Bool(b) => Cell::Bool(bit(b, row)),
            Data::Int(v) => Cell::Int(v[row]),
            Data::Float(v) => Cell::Float(v[row]),
            Data::Str(s) => {
                let (at, len) = s.span[row];
                Cell::Str(&s.bytes[at as usize..at as usize + len as usize])
            }
            Data::Any(v) => Cell::Json(&v[row]),
        })
    }

    /// The value at `row` as JSON, if present.
    fn json(&self, row: usize) -> Option<Value> {
        self.cell(row).map(|c| match c {
            Cell::Bool(b) => Value::Bool(b),
            Cell::Int(i) => Value::Number(Number::from(i)),
            Cell::Float(f) => Number::from_f64(f).map_or(Value::Null, Value::Number),
            Cell::Str(s) => Value::String(s.to_string()),
            Cell::Json(v) => v.clone(),
        })
    }

    /// The rows that have a value, ascending.
    fn present_rows(&self) -> impl Iterator<Item = usize> + '_ {
        let top = self.present.len() * 64;
        (0..top).filter(|&r| bit(&self.present, r))
    }

    /// Whether `value` is the one stored at `row` (the equality of JSON values: `1` and `1.0` differ, `0.0` and `-0.0` do not).
    fn same(&self, row: usize, value: &Value) -> bool {
        match (self.cell(row), value) {
            (Some(Cell::Bool(a)), Value::Bool(b)) => a == *b,
            (Some(Cell::Int(a)), Value::Number(n)) => n.as_i64() == Some(a),
            (Some(Cell::Float(a)), Value::Number(n)) => n.as_f64() == Some(a) && n.is_f64(),
            (Some(Cell::Str(a)), Value::String(b)) => a == b,
            (Some(Cell::Json(a)), b) => a == b,
            _ => false,
        }
    }

    /// Turns the column generic (it is not uniform any more), keeping every value.
    fn widen(&mut self, rows: usize) {
        if matches!(self.data, Data::Any(_)) {
            return;
        }
        let mut values = vec![Value::Null; rows];
        for r in 0..rows {
            if let Some(v) = self.json(r) {
                values[r] = v;
            }
        }
        self.data = Data::Any(values);
    }

    /// Stores `value` at `row` (`rows`: the rows of the side, so far). Whether anything changed.
    fn set(&mut self, row: usize, rows: usize, value: &Value) -> bool {
        let was = self.is_present(row);
        if was && self.same(row, value) {
            return false;
        }
        let kind = kind_of(value);
        // The type of an empty column is the type of its first value; a value of another type makes it generic.
        match (&self.data, kind) {
            (Data::Empty, Some(Kind::Bool)) => self.data = Data::Bool(Vec::new()),
            (Data::Empty, Some(Kind::Int)) => self.data = Data::Int(Vec::new()),
            (Data::Empty, Some(Kind::Float)) => self.data = Data::Float(Vec::new()),
            (Data::Empty, Some(Kind::Str)) => self.data = Data::Str(StrCol::default()),
            (Data::Empty, None) => self.data = Data::Any(Vec::new()),
            (Data::Any(_), _) => {}
            (Data::Bool(_), Some(Kind::Bool))
            | (Data::Int(_), Some(Kind::Int))
            | (Data::Float(_), Some(Kind::Float))
            | (Data::Str(_), Some(Kind::Str)) => {}
            _ => self.widen(rows),
        }
        match &mut self.data {
            Data::Empty => unreachable!("a type was chosen above"),
            Data::Bool(bits) => set_bit(bits, row, matches!(value, Value::Bool(true))),
            Data::Int(v) => {
                if v.len() <= row {
                    v.resize(row + 1, 0);
                }
                v[row] = value.as_i64().unwrap_or(0);
            }
            Data::Float(v) => {
                if v.len() <= row {
                    v.resize(row + 1, 0.0);
                }
                v[row] = value.as_f64().unwrap_or(0.0);
            }
            Data::Str(s)
                if s.bytes
                    .len()
                    .saturating_add(value.as_str().map_or(0, str::len))
                    > u32::MAX as usize =>
            {
                // An offset would overflow `u32`: this page keeps its strings as JSON values.
                self.widen(rows);
                let Data::Any(v) = &mut self.data else {
                    unreachable!()
                };
                v[row] = value.clone();
            }
            Data::Str(s) => {
                if s.span.len() <= row {
                    s.span.resize(row + 1, (0, 0));
                }
                let text = value.as_str().unwrap_or("");
                if was {
                    s.garbage += s.span[row].1 as usize;
                }
                s.span[row] = (s.bytes.len() as u32, text.len() as u32);
                s.bytes.push_str(text);
                // The arena is rebuilt when more than half of it is dead.
                if s.garbage > 4096 && s.garbage > s.bytes.len() / 2 {
                    let mut fresh_bytes = String::with_capacity(s.bytes.len() - s.garbage);
                    for r in 0..s.span.len() {
                        if bit(&self.present, r) || r == row {
                            let (at, len) = s.span[r];
                            let at_new = fresh_bytes.len() as u32;
                            fresh_bytes.push_str(&s.bytes[at as usize..(at + len) as usize]);
                            s.span[r] = (at_new, len);
                        }
                    }
                    s.bytes = fresh_bytes;
                    s.garbage = 0;
                }
            }
            Data::Any(v) => {
                if v.len() <= row {
                    v.resize(row + 1, Value::Null);
                }
                v[row] = value.clone();
            }
        }
        if !was {
            set_bit(&mut self.present, row, true);
            self.count += 1;
        }
        true
    }

    /// Removes the value at `row`; whether there was one.
    fn remove(&mut self, row: usize) -> bool {
        if !self.is_present(row) {
            return false;
        }
        set_bit(&mut self.present, row, false);
        self.count -= 1;
        match &mut self.data {
            Data::Str(s) => s.garbage += s.span[row].1 as usize,
            Data::Any(v) => v[row] = Value::Null,
            Data::Bool(bits) => set_bit(bits, row, false),
            _ => {}
        }
        if self.count == 0 {
            // Empty again: free the memory and let the next value choose the type.
            *self = Page::new();
        }
        true
    }

    fn heap_bytes(&self) -> usize {
        let vec = |len: usize, size: usize| len * size;
        self.present.capacity() * 8
            + match &self.data {
                Data::Empty => 0,
                Data::Bool(b) => vec(b.capacity(), 8),
                Data::Int(v) => vec(v.capacity(), 8),
                Data::Float(v) => vec(v.capacity(), 8),
                Data::Str(s) => s.bytes.capacity() + vec(s.span.capacity(), 8),
                Data::Any(v) => {
                    vec(v.capacity(), std::mem::size_of::<Value>())
                        + v.iter().map(crate::memory::value).sum::<usize>()
                }
            }
    }
}

/// Rows per page of a column.
const PAGE: usize = 1024;

/// One key's values over the rows of a side: pages of `PAGE` rows, a page allocated only when one of its rows has a value
/// (a key that one kind of element uses costs memory for the pages that kind's rows fall in, not for every row) and typed
/// per page (a key that is an integer on one kind and a string on another is typed in the pages each kind's rows fill, when
/// the kinds were loaded in blocks, and generic only in a page that mixes them).
#[derive(Clone, Debug)]
pub struct Column {
    pages: Vec<Option<Box<Page>>>,
    count: usize,
    stamp: u64,
}

impl Column {
    fn new() -> Column {
        Column {
            pages: Vec::new(),
            count: 0,
            stamp: fresh(),
        }
    }

    /// The stamp of this column's contents; it changes with every change of a value.
    pub fn stamp(&self) -> u64 {
        self.stamp
    }

    /// The number of rows that have a value.
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// The type of the values, when every page is typed and they agree (and the column is not empty).
    pub fn kind(&self) -> Option<Kind> {
        let mut kind = None;
        for page in self.pages.iter().flatten() {
            let k = page.kind()?;
            if *kind.get_or_insert(k) != k {
                return None;
            }
        }
        kind
    }

    pub fn is_present(&self, row: usize) -> bool {
        matches!(self.pages.get(row / PAGE), Some(Some(p)) if p.is_present(row % PAGE))
    }

    /// The value at `row`, if present.
    pub fn cell(&self, row: usize) -> Option<Cell<'_>> {
        self.pages.get(row / PAGE)?.as_ref()?.cell(row % PAGE)
    }

    /// The value at `row` as JSON, if present.
    pub fn json(&self, row: usize) -> Option<Value> {
        self.pages.get(row / PAGE)?.as_ref()?.json(row % PAGE)
    }

    /// The portable cost of the cell at `row` (zero when it has none): see [`Side::model_bytes`].
    fn cell_model_bytes(&self, row: usize) -> u64 {
        const CELL: u64 = 16;
        match self.cell(row) {
            None => 0,
            Some(c) => {
                CELL + match c {
                    Cell::Bool(_) => 1,
                    Cell::Int(_) | Cell::Float(_) => 8,
                    Cell::Str(s) => s.len() as u64 + 2,
                    Cell::Json(v) => crate::scope::evict::text_len(v),
                }
            }
        }
    }

    /// The rows that have a value, ascending.
    pub fn present_rows(&self) -> impl Iterator<Item = usize> + '_ {
        self.pages
            .iter()
            .enumerate()
            .filter_map(|(i, p)| Some((i, p.as_ref()?)))
            .flat_map(|(i, p)| p.present_rows().map(move |r| i * PAGE + r))
    }

    fn set(&mut self, row: usize, value: &Value) -> bool {
        let at = row / PAGE;
        if self.pages.len() <= at {
            if self.pages.len() <= at && self.pages.capacity() < at + 1 {
                self.pages.reserve(at + 1 - self.pages.len());
            }
            self.pages.resize_with(at + 1, || None);
        }
        let page = self.pages[at].get_or_insert_with(|| Box::new(Page::new()));
        let before = page.count;
        let changed = page.set(row % PAGE, PAGE, value);
        self.count += page.count - before;
        if changed {
            self.stamp = fresh();
        }
        changed
    }

    fn remove(&mut self, row: usize) -> bool {
        let at = row / PAGE;
        let Some(Some(page)) = self.pages.get_mut(at) else {
            return false;
        };
        if !page.remove(row % PAGE) {
            return false;
        }
        self.count -= 1;
        if page.count == 0 {
            self.pages[at] = None;
        }
        self.stamp = fresh();
        true
    }

    fn heap_bytes(&self) -> usize {
        self.pages.capacity() * std::mem::size_of::<Option<Box<Page>>>()
            + self
                .pages
                .iter()
                .flatten()
                .map(|p| std::mem::size_of::<Page>() + p.heap_bytes())
                .sum::<usize>()
    }
}

/// The portable cost of a row with properties beside its id (see [`Side::model_bytes`]).
const MODEL_ROW: u64 = 48;

/// One side of the content: the nodes' or the edges' properties.
#[derive(Clone, Debug)]
pub struct Side {
    /// Id to row, for every id that ever had a property (live or dead).
    rows: HashMap<String, u32>,
    alive: Vec<bool>,
    /// How many keys each row has.
    keys: Vec<u32>,
    live: usize,
    cols: BTreeMap<String, Column>,
    layout: u64,
}

impl Default for Side {
    fn default() -> Side {
        Side {
            rows: HashMap::new(),
            alive: Vec::new(),
            keys: Vec::new(),
            live: 0,
            cols: BTreeMap::new(),
            layout: fresh(),
        }
    }
}

impl Side {
    /// The side of a property table (what `content` and `payload` bring).
    pub fn from_properties(table: &Properties) -> Side {
        let mut side = Side::default();
        for (id, properties) in table {
            let row = side.row_or_create(id);
            side.revive(row);
            for (key, value) in properties {
                side.set_at(row, key, value);
            }
        }
        side
    }

    /// The side as a property table (an empty row is a row with no keys).
    pub fn to_properties(&self) -> Properties {
        self.sorted_rows()
            .into_iter()
            .map(|(id, row)| (id.to_string(), self.row_map(row)))
            .collect()
    }

    /// Provisional (#590): this side in the portable model of `crate::cap` (what a session's byte cap counts): a fixed cost and the
    /// id per row with properties, and per present cell a fixed cost plus its key and the length of its text. Independent of the
    /// pointer width and of how the pages are laid out.
    pub fn model_bytes(&self) -> u64 {
        let mut n: u64 = 0;
        for (id, &r) in &self.rows {
            if self.alive[r as usize] {
                n += MODEL_ROW + id.len() as u64;
            }
        }
        for (key, col) in &self.cols {
            if col.count == 0 {
                continue;
            }
            n += 48 + key.len() as u64;
            for row in col.present_rows() {
                n += col.cell_model_bytes(row);
            }
        }
        n
    }

    /// Provisional (ADR 0049): what the row of `id` adds to [`Side::model_bytes`], without the column headers (48 bytes and the key
    /// per key that has a value), which belong to no row. Zero for an id without a row.
    pub fn row_model_bytes(&self, id: &str) -> u64 {
        let Some(row) = self.row_of(id).filter(|&r| self.alive[r]) else {
            return 0;
        };
        MODEL_ROW
            + id.len() as u64
            + self
                .cols
                .values()
                .map(|col| col.cell_model_bytes(row))
                .sum::<u64>()
    }

    /// The number of ids that have properties.
    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    /// The number that names this assignment of ids to rows.
    pub fn layout(&self) -> u64 {
        self.layout
    }

    /// The row of `id`, live or dead (a dead row has no values).
    pub fn row_of(&self, id: &str) -> Option<usize> {
        self.rows.get(id).map(|&r| r as usize)
    }

    /// Whether `id` has properties (or an empty row).
    pub fn has(&self, id: &str) -> bool {
        self.row_of(id).is_some_and(|r| self.alive[r])
    }

    /// How many rows have a value under `key`, and the heap the column holds (`None`: no such column).
    pub fn column_stats(&self, key: &str) -> Option<(usize, usize)> {
        self.cols.get(key).map(|c| (c.count, c.heap_bytes()))
    }

    pub fn column(&self, key: &str) -> Option<&Column> {
        self.cols.get(key)
    }

    /// The keys that have a value in some row, ascending.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.cols
            .iter()
            .filter(|(_, c)| c.count > 0)
            .map(|(k, _)| k.as_str())
    }

    /// The ids that have properties, in no particular order.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.rows
            .iter()
            .filter(|(_, &r)| self.alive[r as usize])
            .map(|(id, _)| id.as_str())
    }

    /// The live ids with their rows, ascending by id.
    fn sorted_rows(&self) -> Vec<(&str, usize)> {
        let mut rows: Vec<(&str, usize)> = self
            .rows
            .iter()
            .filter(|(_, &r)| self.alive[r as usize])
            .map(|(id, &r)| (id.as_str(), r as usize))
            .collect();
        rows.sort_unstable_by(|a, b| a.0.cmp(b.0));
        rows
    }

    /// The ids that have properties (or an empty row), ascending.
    pub fn sorted_ids(&self) -> Vec<&str> {
        self.sorted_rows().into_iter().map(|(id, _)| id).collect()
    }

    /// The properties of `id` (None when it has none).
    pub fn get(&self, id: &str) -> Option<BTreeMap<String, Value>> {
        let row = self.row_of(id).filter(|&r| self.alive[r])?;
        Some(self.row_map(row))
    }

    /// One property of `id` as JSON.
    pub fn value(&self, id: &str, key: &str) -> Option<Value> {
        self.cols.get(key)?.json(self.row_of(id)?)
    }

    fn row_map(&self, row: usize) -> BTreeMap<String, Value> {
        self.cols
            .iter()
            .filter_map(|(k, c)| Some((k.clone(), c.json(row)?)))
            .collect()
    }

    /// Whether the row has the key.
    pub fn has_key(&self, id: &str, key: &str) -> bool {
        match (self.row_of(id), self.cols.get(key)) {
            (Some(r), Some(c)) => c.is_present(r),
            _ => false,
        }
    }

    fn row_or_create(&mut self, id: &str) -> usize {
        if let Some(&r) = self.rows.get(id) {
            return r as usize;
        }
        let row = self.alive.len();
        self.rows.insert(id.to_string(), row as u32);
        self.alive.push(false);
        self.keys.push(0);
        self.layout = fresh();
        row
    }

    fn revive(&mut self, row: usize) {
        if !self.alive[row] {
            self.alive[row] = true;
            self.live += 1;
        }
    }

    /// Sets a value on a row; whether it changed.
    fn set_at(&mut self, row: usize, key: &str, value: &Value) -> bool {
        let col = match self.cols.get_mut(key) {
            Some(c) => c,
            None => self.cols.entry(key.to_string()).or_insert_with(Column::new),
        };
        let was = col.is_present(row);
        let changed = col.set(row, value);
        if !was {
            self.keys[row] += 1;
        }
        changed
    }

    /// `payload`'s `set` of one id: its keys, all or none of them refused beforehand by the caller. Whether anything changed.
    pub fn set(
        &mut self,
        id: &str,
        properties: &Map<String, Value>,
        lives: &mut dyn FnMut(&str, bool),
    ) -> bool {
        if properties.is_empty() {
            return false;
        }
        let row = self.row_or_create(id);
        if !self.alive[row] {
            lives(id, true);
        }
        self.revive(row);
        let mut changed = false;
        for (key, value) in properties {
            changed |= self.set_at(row, key, value);
        }
        changed
    }

    /// Provisional (#342): `payload`'s columnar `set`: `columns[key][i]` is the value of `key` on `ids[i]`, `null` meaning none
    /// (the key is left alone). The caller has checked that every column has one value per id and no key is reserved. An id
    /// without any value gets no row, as an empty map gets none. Ids that repeat apply in order (a later value of a key
    /// replaces an earlier one). Whether anything changed. Works column by column: each key's column is found once, and no
    /// map is made per id.
    pub fn set_columns(
        &mut self,
        ids: &[&str],
        columns: &Map<String, Value>,
        lives: &mut dyn FnMut(&str, bool),
    ) -> bool {
        let lists: Vec<(&str, &[Value])> = columns
            .iter()
            .filter_map(|(k, v)| Some((k.as_str(), v.as_array()?.as_slice())))
            .collect();
        let mut has = vec![false; ids.len()];
        for (_, values) in &lists {
            for (i, value) in values.iter().enumerate() {
                has[i] |= !value.is_null();
            }
        }
        let mut rows = vec![usize::MAX; ids.len()];
        for (i, id) in ids.iter().enumerate() {
            if has[i] {
                let row = self.row_or_create(id);
                if !self.alive[row] {
                    lives(id, true);
                }
                self.revive(row);
                rows[i] = row;
            }
        }
        let mut changed = false;
        for (key, values) in lists {
            if values.iter().all(Value::is_null) {
                continue;
            }
            let col = self.cols.entry(key.to_string()).or_insert_with(Column::new);
            for (i, value) in values.iter().enumerate() {
                if value.is_null() {
                    continue;
                }
                let row = rows[i];
                let was = col.is_present(row);
                changed |= col.set(row, value);
                if !was {
                    self.keys[row] += 1;
                }
            }
        }
        changed
    }

    /// `payload`'s `unset` of keys of one id; the id has no row any more when none is left (also when none was there to
    /// remove, as a map that is empty is not kept). Whether a key was removed.
    pub fn unset(&mut self, id: &str, keys: &[&str], lives: &mut dyn FnMut(&str, bool)) -> bool {
        let Some(row) = self.row_of(id).filter(|&r| self.alive[r]) else {
            return false;
        };
        let mut changed = false;
        for key in keys {
            if let Some(c) = self.cols.get_mut(*key) {
                if c.remove(row) {
                    self.keys[row] -= 1;
                    changed = true;
                }
            }
        }
        if self.keys[row] == 0 {
            self.alive[row] = false;
            self.live -= 1;
            lives(id, false);
        }
        changed
    }

    /// Forgets `keys` in every row, and the rows that are left with none (also those that were empty). Whether a value went.
    pub fn drop_keys(&mut self, keys: &[&str], lives: &mut dyn FnMut(&str, bool)) -> bool {
        let mut changed = false;
        for key in keys {
            if let Some(col) = self.cols.get_mut(*key) {
                let rows: Vec<usize> = col.present_rows().collect();
                for r in rows {
                    self.keys[r] -= 1;
                }
                changed |= col.count > 0;
                self.cols.remove(*key);
            }
        }
        let mut died = std::collections::HashSet::new();
        for r in 0..self.alive.len() {
            if self.alive[r] && self.keys[r] == 0 {
                self.alive[r] = false;
                self.live -= 1;
                died.insert(r as u32);
            }
        }
        if !died.is_empty() {
            // The ids of the rows that went (a pass over the table: forgetting a key is not a hot path).
            for (id, r) in &self.rows {
                if died.contains(r) {
                    lives(id, false);
                }
            }
        }
        changed
    }

    /// The ids whose row holds a value of one of `keys` (the rows `drop_keys` takes a value from), ascending.
    pub fn ids_with_keys(&self, keys: &[&str]) -> Vec<&str> {
        let rows: std::collections::HashSet<usize> = keys
            .iter()
            .filter_map(|k| self.cols.get(*k))
            .flat_map(|col| col.present_rows())
            .collect();
        let mut ids: Vec<&str> = self
            .rows
            .iter()
            .filter(|(_, &r)| self.alive[r as usize] && rows.contains(&(r as usize)))
            .map(|(id, _)| id.as_str())
            .collect();
        ids.sort_unstable();
        ids
    }

    /// Whether a row has no key (a row an empty map made); `drop_keys` removes those too.
    pub fn has_empty_row(&self) -> bool {
        (0..self.alive.len()).any(|r| self.alive[r] && self.keys[r] == 0)
    }

    /// Removes everything.
    pub fn clear(&mut self) {
        *self = Side::default();
    }

    /// Heap bytes of the representation (capacities, not lengths).
    pub fn heap_bytes(&self) -> usize {
        // A hash table entry: the String header, the row, and a control byte; plus the ids' own heap and the load factor.
        let table = self.rows.capacity() * (std::mem::size_of::<(String, u32)>() + 1)
            + self.rows.keys().map(String::capacity).sum::<usize>();
        table
            + self.alive.capacity()
            + self.keys.capacity() * 4
            + self
                .cols
                .iter()
                .map(|(k, c)| {
                    k.capacity() + std::mem::size_of::<(String, Column)>() + c.heap_bytes()
                })
                .sum::<usize>()
    }
}

impl PartialEq for Side {
    fn eq(&self, other: &Side) -> bool {
        self.to_properties() == other.to_properties()
    }
}

impl Serialize for Side {
    /// `{id: {key: value}}`, ids ascending, as the map form wrote it.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        struct Row<'a>(&'a Side, usize);
        impl Serialize for Row<'_> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut map = serializer.serialize_map(None)?;
                for (key, col) in &self.0.cols {
                    match col.cell(self.1) {
                        None => {}
                        Some(Cell::Bool(b)) => map.serialize_entry(key, &b)?,
                        Some(Cell::Int(i)) => map.serialize_entry(key, &i)?,
                        Some(Cell::Float(f)) => match Number::from_f64(f) {
                            Some(n) => map.serialize_entry(key, &n)?,
                            None => map.serialize_entry(key, &Value::Null)?,
                        },
                        Some(Cell::Str(s)) => map.serialize_entry(key, s)?,
                        Some(Cell::Json(v)) => map.serialize_entry(key, v)?,
                    }
                }
                map.end()
            }
        }
        let rows = self.sorted_rows();
        let mut map = serializer.serialize_map(Some(rows.len()))?;
        for (id, row) in rows {
            map.serialize_entry(id, &Row(self, row))?;
        }
        map.end()
    }
}
