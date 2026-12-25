use serde::{Deserialize, Serialize};
use std::mem::ManuallyDrop;
use std::panic::{RefUnwindSafe, UnwindSafe};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// Provisional (#263): a list that copies share until one of them changes. A clone of the list is a clone of a pointer; a
/// change through `DerefMut` (or `Extend` and the like) copies the list first when another holds it. Reads see a
/// `Vec<T>`. Serialized as a plain list, so documents do not change. Graph edges are kept in it, so that the view a
/// structure derives from a source graph (communities as containers) shares the source's edges instead of copying them.
///
/// Provisional (#580, ADR 0053 amendment "now writes on chunks"): `append` adds to the end of a list another revision holds
/// without copying it. The lists then share one storage with room to grow, and each sees only its own first `len` entries (the
/// entries below `len` of a storage are never written again while a list reads them, so a list that kept an older length is
/// unchanged by a longer one). The first append to a list that is held elsewhere copies it once, with room for the next
/// appends; a change by index, a removal or any other `DerefMut` use copies a shared list as before.
pub struct SharedVec<T>(Repr<T>);

enum Repr<T> {
    Plain(Arc<Vec<T>>),
    Prefix(Prefix<T>),
    Linked(Arc<Linked<T>>),
}

/// Marks an entry type whose values may be read through a bitwise copy of them (`Linked`).
///
/// # Safety
/// The type must have no interior mutability (nothing changes a value through `&T`), so that a bitwise copy of a value reads
/// the same as the value for as long as the value lives.
pub unsafe trait Shareable:
    Clone + Send + Sync + UnwindSafe + RefUnwindSafe + 'static
{
    /// The bytes of the text the value owns beside its header: what a replaced or removed entry that a list still keeps weighs
    /// (`SharedVec::kept_text_bytes`, #1219).
    fn text_bytes(&self) -> usize {
        0
    }
}

/// A block of entries a `Linked` list keeps alive (the auto traits of a list of them are those of a plain list).
trait Owner: Send + Sync + UnwindSafe + RefUnwindSafe {}
impl<T: Send + Sync + UnwindSafe + RefUnwindSafe> Owner for T {}
// SAFETY: plain data with owned strings and boxes, without cells or locks.
unsafe impl Shareable for String {
    fn text_bytes(&self) -> usize {
        self.len()
    }
}
// SAFETY: as above.
unsafe impl Shareable for crate::Node {
    fn text_bytes(&self) -> usize {
        self.id.len()
            + self.parent_id.as_ref().map_or(0, String::len)
            + self.kind.len()
            + self.label.len()
    }
}
// SAFETY: as above.
unsafe impl Shareable for crate::Edge {
    fn text_bytes(&self) -> usize {
        self.id.len()
            + self.source.len()
            + self.target.as_ref().map_or(0, String::len)
            + self.kind.len()
    }
}
#[cfg(test)]
// SAFETY: plain values.
unsafe impl Shareable for () {}
#[cfg(test)]
// SAFETY: plain values.
unsafe impl Shareable for u8 {}

/// Lists with more blocks than this are copied as a whole instead (the price of a copy, spread over the writes before it).
const MAX_BLOCKS: usize = 256;

/// Provisional (#580, ADR 0053 amendment "changed entries"): a list whose entries are bitwise copies of entries that `keep`
/// owns. Only the entry headers are contiguous here (so a reader still gets a slice); the strings behind them are not copied.
struct Linked<T> {
    /// The headers. Never dropped as entries, never written after the list is made.
    items: ManuallyDrop<Vec<T>>,
    /// What owns the entries `items` reads: immutable while this list holds them.
    keep: Vec<Kept>,
    /// How many entries `keep` owns that `items` no longer reads (replaced or removed ones).
    stale: usize,
    /// The text of those of them that were replaced or removed (`Shareable::text_bytes`).
    stale_text: usize,
}

/// A block a `Linked` list keeps, with the entry headers it was made with.
#[derive(Clone)]
struct Kept {
    /// Only held, never read through.
    _owner: Arc<dyn Owner>,
    block: KeptBlock,
}

/// Provisional (#1219): a block that a list keeps alive beside its own entry headers, for memory accounting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeptBlock {
    /// The address of the block: the same for every list that keeps it, and `SharedVec::storage_id` of a list it is the
    /// storage of.
    pub id: usize,
    /// The entry headers in the block.
    pub len: usize,
    /// The headers it has room for.
    pub room: usize,
}

fn kept<B: Owner + 'static>(owner: Arc<B>, len: usize, room: usize) -> Kept {
    let id = Arc::as_ptr(&owner) as usize;
    Kept {
        _owner: owner,
        block: KeptBlock { id, len, room },
    }
}

impl<T> Drop for Linked<T> {
    fn drop(&mut self) {
        // SAFETY: the entries belong to `keep`; with the length at 0 only the header storage is freed.
        unsafe {
            self.items.set_len(0);
            ManuallyDrop::drop(&mut self.items);
        }
    }
}

/// Appends bitwise copies of `entries` to `headers`.
///
/// # Safety
/// `headers` must never drop these entries, and whatever owns `entries` must live, unchanged, as long as `headers` is read.
unsafe fn copy_headers<T>(headers: &mut Vec<T>, entries: &[T]) {
    headers.reserve(entries.len());
    let len = headers.len();
    std::ptr::copy_nonoverlapping(
        entries.as_ptr(),
        headers.as_mut_ptr().add(len),
        entries.len(),
    );
    headers.set_len(len + entries.len());
}

/// A list that reads the first `view.len()` entries of a storage that other lists read as well.
struct Prefix<T> {
    buf: Arc<Buf<T>>,
    /// A `Vec` header over the first entries of `buf` for `Deref`. Never dropped, never changed through a reference: it only
    /// lends its slice.
    view: ManuallyDrop<Vec<T>>,
}

/// The storage of lists that share their prefixes: `committed` entries are initialised, the first `len` of each list are
/// immutable while any list reads them.
struct Buf<T> {
    ptr: NonNull<T>,
    cap: usize,
    committed: AtomicUsize,
}

// The entries are reached only through shared slices of their lists or by the one list that claimed the slots after them.
unsafe impl<T: Send + Sync> Send for Buf<T> {}
unsafe impl<T: Send + Sync> Sync for Buf<T> {}

impl<T> Drop for Buf<T> {
    fn drop(&mut self) {
        // SAFETY: `ptr` and `cap` come from a `Vec` of this type whose storage `Buf::new` took over, and the first `committed`
        // entries are initialised.
        unsafe {
            drop(Vec::from_raw_parts(
                self.ptr.as_ptr(),
                *self.committed.get_mut(),
                self.cap,
            ));
        }
    }
}

impl<T> Buf<T> {
    fn new(list: Vec<T>) -> Buf<T> {
        let mut list = ManuallyDrop::new(list);
        Buf {
            // SAFETY: a `Vec`'s pointer is never null.
            ptr: unsafe { NonNull::new_unchecked(list.as_mut_ptr()) },
            cap: list.capacity(),
            committed: AtomicUsize::new(list.len()),
        }
    }
}

impl<T> Prefix<T> {
    /// A list over the first `len` entries of `buf`.
    ///
    /// # Safety
    /// `len` must not exceed the entries of `buf` that are initialised and stay unchanged while the list lives.
    unsafe fn over(buf: Arc<Buf<T>>, len: usize) -> Prefix<T> {
        let view = ManuallyDrop::new(Vec::from_raw_parts(buf.ptr.as_ptr(), len, buf.cap));
        Prefix { buf, view }
    }
}

impl<T> Clone for Prefix<T> {
    fn clone(&self) -> Self {
        // SAFETY: the same length over the same storage.
        unsafe { Prefix::over(self.buf.clone(), self.view.len()) }
    }
}

/// Whether lists of `T` may share a storage: not for zero-sized entries (a `Vec` of them has no storage to share).
const fn shares<T>() -> bool {
    std::mem::size_of::<T>() != 0
}

impl<T> SharedVec<T> {
    /// Provisional (#1219): the blocks this list keeps beside its own entry headers (none unless it is linked). A block can be
    /// kept by several lists: count each `id` once.
    pub fn kept_blocks(&self) -> impl Iterator<Item = KeptBlock> + '_ {
        let keep: &[Kept] = match &self.0 {
            Repr::Linked(l) => &l.keep,
            _ => &[],
        };
        keep.iter().map(|k| k.block)
    }
    /// Provisional (#1219): the text of the replaced and removed entries that the kept blocks still own.
    pub fn kept_text_bytes(&self) -> usize {
        match &self.0 {
            Repr::Linked(l) => l.stale_text,
            _ => 0,
        }
    }
    /// Provisional (#1219): the address of the storage the list's clones share (the `KeptBlock::id` of a list linked to it).
    pub fn storage_id(&self) -> usize {
        match &self.0 {
            Repr::Plain(a) => Arc::as_ptr(a) as usize,
            Repr::Prefix(p) => Arc::as_ptr(&p.buf) as usize,
            Repr::Linked(l) => Arc::as_ptr(l) as usize,
        }
    }
    /// Whether both hold the same list in memory.
    pub fn ptr_eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Repr::Plain(a), Repr::Plain(b)) => Arc::ptr_eq(a, b),
            (Repr::Prefix(a), Repr::Prefix(b)) => {
                Arc::ptr_eq(&a.buf, &b.buf) && a.view.len() == b.view.len()
            }
            (Repr::Linked(a), Repr::Linked(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
    /// Provisional (ADR 0054, S0): how many leading entries both lists hold in the same memory (all of them for the same list, the
    /// shorter length for lists over one storage, `0` otherwise): what a held revision shares with the published one.
    pub fn shared_prefix(&self, other: &Self) -> usize {
        match (&self.0, &other.0) {
            (Repr::Plain(a), Repr::Plain(b)) if Arc::ptr_eq(a, b) => a.len(),
            (Repr::Prefix(a), Repr::Prefix(b)) if Arc::ptr_eq(&a.buf, &b.buf) => {
                a.view.len().min(b.view.len())
            }
            (Repr::Linked(a), Repr::Linked(b)) if Arc::ptr_eq(a, b) => a.items.len(),
            _ => 0,
        }
    }
    /// Trims the list's room to its length, unless another copy shares it (trimming would copy it for nothing).
    pub fn shrink_to_fit_if_unshared(&mut self) {
        if let Repr::Plain(list) = &mut self.0 {
            if let Some(list) = Arc::get_mut(list) {
                list.shrink_to_fit();
            }
        }
    }
    /// Trims the list's room to its length. A list another copy holds is copied only when more than half of its room is
    /// slack (a small view's edges, projected from a list that grew for a large graph); else it is left as it is. A list
    /// that shares its storage with others (`append`) keeps the little room it has.
    pub fn trim(&mut self)
    where
        T: Clone,
    {
        if let Repr::Plain(list) = &mut self.0 {
            if let Some(list) = Arc::get_mut(list) {
                list.shrink_to_fit();
            } else if list.capacity() > 2 * list.len() {
                let mut exact = Vec::with_capacity(list.len());
                exact.extend_from_slice(list);
                *list = Arc::new(exact);
            }
        }
    }
    /// The list itself, copied only if it is shared.
    pub fn into_vec(mut self) -> Vec<T>
    where
        T: Clone,
    {
        let list = self.plain();
        Arc::try_unwrap(std::mem::take(list)).unwrap_or_else(|shared| (*shared).clone())
    }

    /// The list as a plain list of its own: a list over a shared storage is moved out of it when no other list reads it, and
    /// copied otherwise.
    fn plain(&mut self) -> &mut Arc<Vec<T>>
    where
        T: Clone,
    {
        if let Repr::Prefix(p) = &self.0 {
            let len = p.view.len();
            let list = Self::unshared_vec(&mut self.0, len).unwrap_or_else(|| self.to_vec());
            self.0 = Repr::Plain(Arc::new(list));
        }
        if let Repr::Linked(l) = &self.0 {
            // The entries are not this list's to change: a copy of its own.
            self.0 = Repr::Plain(Arc::new(l.items.to_vec()));
        }
        match &mut self.0 {
            Repr::Plain(list) => list,
            Repr::Prefix(_) | Repr::Linked(_) => unreachable!(),
        }
    }

    /// The storage as a `Vec` when this list is its only reader and its whole content.
    fn unshared_vec(repr: &mut Repr<T>, len: usize) -> Option<Vec<T>> {
        let Repr::Prefix(p) = repr else {
            return None;
        };
        if Arc::strong_count(&p.buf) != 1 || p.buf.committed.load(Ordering::Acquire) != len {
            return None;
        }
        let Repr::Prefix(p) = std::mem::replace(repr, Repr::Plain(Arc::new(Vec::new()))) else {
            unreachable!()
        };
        let Ok(buf) = Arc::try_unwrap(p.buf) else {
            unreachable!("the count was 1 and a storage has no weak holders")
        };
        let buf = ManuallyDrop::new(buf);
        // SAFETY: the storage came from a `Vec` with this pointer and capacity, `len` entries of it are initialised, and the
        // `Buf` is not dropped (so nothing frees them twice).
        Some(unsafe { Vec::from_raw_parts(buf.ptr.as_ptr(), len, buf.cap) })
    }

    fn plain_mut(&mut self) -> &mut Vec<T>
    where
        T: Clone,
    {
        Arc::make_mut(self.plain())
    }
}
impl<T: Shareable> SharedVec<T> {
    /// Provisional (#580): adds `items` to the end. A list that nobody else holds grows in place. A list another holds is not
    /// copied when it shares a storage with room behind its end that no other list has claimed: the entries are written there
    /// (O(items)), and the other lists keep reading their own first entries. Otherwise the list is copied once into a storage with
    /// room for later appends (an eighth of its length, at least the items), O(length). The result is the list the same
    /// `Extend::extend` gives.
    pub fn append(&mut self, items: Vec<T>) {
        if items.is_empty() {
            return;
        }
        if !shares::<T>() {
            return self.plain_mut().extend(items);
        }
        let n = items.len();
        match &mut self.0 {
            Repr::Linked(_) => return self.append_linked(items),
            Repr::Plain(list) => {
                if let Some(list) = Arc::get_mut(list) {
                    list.extend(items);
                    return;
                }
            }
            Repr::Prefix(p) => {
                let len = p.view.len();
                if len + n <= p.buf.cap
                    && p.buf
                        .committed
                        .compare_exchange(len, len + n, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
                {
                    // SAFETY: the slots `len..len + n` are in the storage and claimed by the exchange above, so no other
                    // list reads or writes them; the entries are written before the list reads them.
                    unsafe {
                        let dst = p.buf.ptr.as_ptr().add(len);
                        for (i, item) in items.into_iter().enumerate() {
                            dst.add(i).write(item);
                        }
                        *p = Prefix::over(p.buf.clone(), len + n);
                    }
                    return;
                }
            }
        }
        let old: &[T] = self;
        let mut list = Vec::with_capacity(old.len() + n + (old.len() / 8).max(n));
        list.extend_from_slice(old);
        list.extend(items);
        let len = list.len();
        // SAFETY: all `len` entries are initialised and nobody else reads this storage yet.
        self.0 = Repr::Prefix(unsafe { Prefix::over(Arc::new(Buf::new(list)), len) });
    }

    /// The entries of `blocks` one after the other, without those at `skip` (ascending positions in that sequence), as one list
    /// that shares what the entries own with the blocks: O(entries) header copies, nothing behind the headers is copied.
    pub fn linked(blocks: Vec<Arc<Vec<T>>>, skip: &[usize]) -> Self {
        let total: usize = blocks.iter().map(|b| b.len()).sum();
        // Never dropped as entries, not by a panic below either.
        let mut items = ManuallyDrop::new(Vec::with_capacity(total.saturating_sub(skip.len())));
        let skip_again = skip;
        let mut skip = skip.iter().copied().peekable();
        let mut at = 0;
        for block in &blocks {
            let mut from = 0;
            while let Some(dead) = skip.next_if(|&d| d < at + block.len()) {
                // SAFETY: `items` lives in a `Linked` that keeps the block.
                unsafe { copy_headers(&mut items, &block[from..dead - at]) };
                from = dead - at + 1;
            }
            // SAFETY: as above.
            unsafe { copy_headers(&mut items, &block[from..]) };
            at += block.len();
        }
        let stale = total - items.len();
        let mut stale_text = 0;
        let mut dead = skip_again.iter().copied().peekable();
        let mut at = 0;
        for block in &blocks {
            while let Some(d) = dead.next_if(|&d| d < at + block.len()) {
                stale_text += block[d - at].text_bytes();
            }
            at += block.len();
        }
        let keep = blocks
            .into_iter()
            .map(|b| {
                let (len, room) = (b.len(), b.capacity());
                kept(b, len, room)
            })
            .collect();
        SharedVec(Repr::Linked(Arc::new(Linked {
            items,
            keep,
            stale,
            stale_text,
        })))
    }

    /// Puts the given entries at their positions (each in range). A list others hold is not copied behind its entry headers:
    /// O(length) header copies and O(changes). The result is the list that writing through `DerefMut` gives.
    pub fn replace_shared(&mut self, changes: Vec<(usize, T)>) {
        if changes.is_empty() {
            return;
        }
        let Some(list) = self.link(changes.len()) else {
            let list = self.plain_mut();
            for (at, value) in changes {
                list[at] = value;
            }
            return;
        };
        let (positions, values): (Vec<usize>, Vec<T>) = changes.into_iter().unzip();
        let values = Arc::new(values);
        // Kept before a header reads them: a panic on a position out of range must not free what a header points to.
        list.keep
            .push(kept(values.clone(), values.len(), values.capacity()));
        for (at, value) in positions.into_iter().zip(values.iter()) {
            list.stale_text += list.items[at].text_bytes();
            // SAFETY: `value` stays in `keep`. The header overwritten is not dropped: what it read is owned by `keep`.
            unsafe { std::ptr::write(&mut list.items[at], std::ptr::read(value)) };
        }
        list.stale += values.len();
    }

    /// Removes the entries marked in `gone` (by position; shorter than the list means the rest stays), keeping the order. A list
    /// others hold is not copied behind its entry headers.
    pub fn remove_marked(&mut self, gone: &[bool]) {
        let removed = gone.iter().filter(|&&g| g).count();
        if removed == 0 {
            return;
        }
        let keeps = |i: usize| !gone.get(i).copied().unwrap_or(false);
        let Some(list) = self.link(removed) else {
            let mut i = 0;
            self.plain_mut().retain(|_| {
                i += 1;
                keeps(i - 1)
            });
            return;
        };
        list.stale_text += list
            .items
            .iter()
            .enumerate()
            .filter(|(i, _)| !keeps(*i))
            .map(|(_, v)| v.text_bytes())
            .sum::<usize>();
        let len = list.items.len();
        let p = list.items.as_mut_ptr();
        let mut to = 0;
        for i in 0..len {
            if keeps(i) {
                // SAFETY: `to <= i < len`; a header is moved, and none is dropped.
                unsafe { std::ptr::copy(p.add(i), p.add(to), 1) };
                to += 1;
            }
        }
        // SAFETY: the first `to` headers are the kept ones; the others are forgotten (their entries are owned by `keep`).
        unsafe { list.items.set_len(to) };
        list.stale += removed;
    }

    fn append_linked(&mut self, items: Vec<T>) {
        let Some(list) = self.link(0) else {
            self.plain_mut().extend(items);
            return;
        };
        let block = Arc::new(items);
        list.keep
            .push(kept(block.clone(), block.len(), block.capacity()));
        // SAFETY: the block stays in `keep`.
        unsafe { copy_headers(&mut list.items, &block) };
    }

    /// This list as a linked list of its own to edit, sharing what the entries own with the list it was. `None` where a plain
    /// edit is the better way: a list nobody else holds grows and changes in place, and one with too many blocks or too much that
    /// is no longer read (`outgoing` more after this edit) is copied as a whole, which lets the old entries go.
    fn link(&mut self, outgoing: usize) -> Option<&mut Linked<T>> {
        if !shares::<T>() {
            return None;
        }
        let len = self.len();
        let keep: Vec<Kept>;
        let stale;
        let mut stale_text = 0;
        match &mut self.0 {
            Repr::Plain(list) => {
                if Arc::get_mut(list).is_some() {
                    return None;
                }
                keep = vec![kept(list.clone(), list.len(), list.capacity())];
                stale = 0;
            }
            Repr::Prefix(p) => {
                let committed = p.buf.committed.load(Ordering::Acquire);
                keep = vec![kept(p.buf.clone(), committed, p.buf.cap)];
                stale = committed - len;
            }
            Repr::Linked(l) => {
                if l.keep.len() >= MAX_BLOCKS || l.stale + outgoing > len / 8 {
                    return None;
                }
                if Arc::get_mut(l).is_some() {
                    let Repr::Linked(l) = &mut self.0 else {
                        unreachable!()
                    };
                    return Arc::get_mut(l);
                }
                keep = l.keep.clone();
                stale = l.stale;
                stale_text = l.stale_text;
            }
        }
        if stale + outgoing > len / 8 {
            return None;
        }
        // Room for the entries of the edit at hand, so that an append does not move the headers again.
        let mut items = Vec::with_capacity(len + len / 64 + 16);
        // SAFETY: `keep` owns the entries of the list this one was.
        unsafe { copy_headers(&mut items, self) };
        self.0 = Repr::Linked(Arc::new(Linked {
            items: ManuallyDrop::new(items),
            keep,
            stale,
            stale_text,
        }));
        match &mut self.0 {
            Repr::Linked(l) => Arc::get_mut(l),
            _ => unreachable!(),
        }
    }
}

impl<T> Clone for SharedVec<T> {
    fn clone(&self) -> Self {
        SharedVec(match &self.0 {
            Repr::Plain(list) => Repr::Plain(list.clone()),
            Repr::Prefix(p) => Repr::Prefix(p.clone()),
            Repr::Linked(l) => Repr::Linked(l.clone()),
        })
    }
}
impl<T> Default for SharedVec<T> {
    fn default() -> Self {
        SharedVec(Repr::Plain(Arc::new(Vec::new())))
    }
}
impl<T: std::fmt::Debug> std::fmt::Debug for SharedVec<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}
impl<T: PartialEq> PartialEq for SharedVec<T> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}
impl<T> std::ops::Deref for SharedVec<T> {
    type Target = Vec<T>;
    fn deref(&self) -> &Vec<T> {
        match &self.0 {
            Repr::Plain(list) => list,
            Repr::Prefix(p) => &p.view,
            Repr::Linked(l) => &l.items,
        }
    }
}
impl<T: Clone> std::ops::DerefMut for SharedVec<T> {
    fn deref_mut(&mut self) -> &mut Vec<T> {
        self.plain_mut()
    }
}
impl<T> From<Vec<T>> for SharedVec<T> {
    fn from(list: Vec<T>) -> Self {
        SharedVec(Repr::Plain(Arc::new(list)))
    }
}
impl<T> FromIterator<T> for SharedVec<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        SharedVec::from(iter.into_iter().collect::<Vec<T>>())
    }
}
impl<T: Clone> IntoIterator for SharedVec<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;
    fn into_iter(self) -> Self::IntoIter {
        self.into_vec().into_iter()
    }
}
impl<'a, T> IntoIterator for &'a SharedVec<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        (**self).iter()
    }
}
impl<'a, T: Clone> IntoIterator for &'a mut SharedVec<T> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.plain_mut().iter_mut()
    }
}
impl<T: Clone> Extend<T> for SharedVec<T> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) {
        self.plain_mut().extend(iter)
    }
}
impl<T: Serialize> Serialize for SharedVec<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        (**self).serialize(serializer)
    }
}
impl<'de, T: Deserialize<'de>> Deserialize<'de> for SharedVec<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<T>::deserialize(deserializer).map(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny deterministic generator for the random streams.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0 >> 33
        }
    }

    #[test]
    fn append_equals_extend_and_leaves_held_lists_alone() {
        for seed in 0..if cfg!(miri) { 3 } else { 20 } {
            let mut rng = Lcg(seed);
            let mut oracle: Vec<Vec<String>> = vec![vec![]];
            let mut lists: Vec<SharedVec<String>> = vec![SharedVec::default()];
            for step in 0..300 {
                // A write on a random held list (a fork when it is not the last), or a clone is held.
                let at = rng.next() as usize % lists.len();
                match rng.next() % 6 {
                    0 => {
                        let c = lists[at].clone();
                        let o = oracle[at].clone();
                        lists.push(c);
                        oracle.push(o);
                    }
                    1 if !oracle[at].is_empty() => {
                        let i = rng.next() as usize % oracle[at].len();
                        lists[at][i] = format!("set{step}");
                        oracle[at][i] = format!("set{step}");
                    }
                    2 if !oracle[at].is_empty() => {
                        lists[at].retain(|s| !s.ends_with('7'));
                        oracle[at].retain(|s| !s.ends_with('7'));
                    }
                    3 if lists.len() > 1 => {
                        lists.remove(at);
                        oracle.remove(at);
                    }
                    _ => {
                        let n = 1 + rng.next() as usize % 5;
                        let items: Vec<String> = (0..n).map(|i| format!("n{step}-{i}")).collect();
                        oracle[at].extend(items.clone());
                        lists[at].append(items);
                    }
                }
                for (l, o) in lists.iter().zip(&oracle) {
                    assert_eq!(&***l, o, "seed {seed} step {step}");
                }
            }
        }
    }

    #[test]
    fn append_shares_the_storage_and_the_old_length_stays() {
        let mut a: SharedVec<String> = (0..100).map(|i| i.to_string()).collect();
        let held = a.clone();
        a.append(vec!["x".into()]);
        // The first append to a held list copies it, with room.
        assert!(!a.ptr_eq(&held));
        let held2 = a.clone();
        let before = a.as_ptr();
        a.append(vec!["y".into(), "z".into()]);
        assert_eq!(
            a.as_ptr(),
            before,
            "the second append does not move the entries"
        );
        assert_eq!(held2.len(), 101);
        assert_eq!(a.len(), 103);
        assert_eq!(held.len(), 100);
        // A second writer on the same prefix cannot claim the slots a first one took: it copies.
        let mut fork = held2.clone();
        fork.append(vec!["w".into()]);
        assert_eq!(fork.last().map(String::as_str), Some("w"));
        assert_eq!(a.last().map(String::as_str), Some("z"));
        assert_ne!(fork.as_ptr(), a.as_ptr());
        // Changes by index copy the list and leave the others alone.
        a[0] = "changed".into();
        assert_eq!(held2[0], "0");
        assert_eq!(a.into_vec().len(), 103);
    }

    #[test]
    fn zero_sized_entries_and_empty_appends_work() {
        let mut z: SharedVec<()> = SharedVec::default();
        z.append(vec![(), ()]);
        let held = z.clone();
        z.append(vec![()]);
        assert_eq!((z.len(), held.len()), (3, 2));
        let mut s: SharedVec<u8> = vec![1u8].into();
        let held = s.clone();
        s.append(vec![]);
        assert!(s.ptr_eq(&held));
    }

    #[test]
    fn edits_of_held_lists_equal_plain_edits_and_leave_the_others_alone() {
        // Miri runs a short form of it (hours otherwise).
        let (seeds, steps) = if cfg!(miri) { (4, 400) } else { (40, 1500) };
        for seed in 0..seeds {
            let mut rng = Lcg(seed);
            let start: Vec<String> = (0..rng.next() % 80).map(|i| i.to_string()).collect();
            let mut oracle = vec![start.clone()];
            // Seeds alternate between a plain list and one linked to blocks with dead positions.
            let mut lists: Vec<SharedVec<String>> = vec![if seed % 2 == 0 {
                start.into()
            } else {
                let blocks = start.chunks(7).map(|c| Arc::new(c.to_vec())).collect();
                let dead: Vec<usize> = (0..start.len()).filter(|i| i % 5 == 2).collect();
                oracle[0] = start
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| i % 5 != 2)
                    .map(|(_, s)| s.clone())
                    .collect();
                SharedVec::linked(blocks, &dead)
            }];
            assert_eq!(&**lists[0], &oracle[0]);
            // Long enough to pass the block and the stale limits.
            for step in 0..steps {
                let at = rng.next() as usize % lists.len();
                let len = oracle[at].len();
                match rng.next() % 10 {
                    0 if lists.len() < 6 => {
                        lists.push(lists[at].clone());
                        oracle.push(oracle[at].clone());
                    }
                    1 if lists.len() > 1 => {
                        lists.remove(at);
                        oracle.remove(at);
                    }
                    2 if len > 0 => {
                        let i = rng.next() as usize % len;
                        lists[at][i] = format!("set{step}");
                        oracle[at][i] = format!("set{step}");
                    }
                    3 | 4 if len > 0 => {
                        let i = rng.next() as usize % len;
                        let j = rng.next() as usize % len;
                        let mut changes = vec![(i, format!("r{step}"))];
                        if j != i {
                            changes.push((j, format!("s{step}")));
                        }
                        for (p, v) in &changes {
                            oracle[at][*p] = v.clone();
                        }
                        lists[at].replace_shared(changes);
                    }
                    5 if len > 0 => {
                        let gone: Vec<bool> = (0..len).map(|_| rng.next() % 16 == 0).collect();
                        let mut i = 0;
                        oracle[at].retain(|_| {
                            i += 1;
                            !gone[i - 1]
                        });
                        lists[at].remove_marked(&gone);
                    }
                    _ => {
                        let n = 1 + rng.next() as usize % 3;
                        let items: Vec<String> = (0..n).map(|i| format!("n{step}-{i}")).collect();
                        oracle[at].extend(items.clone());
                        lists[at].append(items);
                    }
                }
                for (l, o) in lists.iter().zip(&oracle) {
                    assert_eq!(&***l, o, "seed {seed} step {step}");
                }
            }
        }
    }

    #[test]
    fn a_change_of_a_held_list_shares_the_text_of_the_other_entries() {
        let held: SharedVec<String> = (0..100).map(|i| i.to_string()).collect::<Vec<_>>().into();
        let mut next = held.clone();
        next.replace_shared(vec![(3, "x".into())]);
        assert_eq!((held[3].as_str(), next[3].as_str()), ("3", "x"));
        assert_eq!(held[4].as_ptr(), next[4].as_ptr());
        // The list that was read from may go: the entries stay.
        drop(held);
        assert_eq!(next[4], "4");
        // A write through `DerefMut` takes a copy of its own.
        let other = next.clone();
        next[4].push('!');
        assert_eq!((next[4].as_str(), other[4].as_str()), ("4!", "4"));
        assert_ne!(next[5].as_ptr(), other[5].as_ptr());
    }

    #[test]
    fn a_linked_list_reports_the_blocks_it_keeps() {
        let held: SharedVec<String> = (0..100).map(|_| "abcd".to_string()).collect();
        assert_eq!(held.kept_blocks().count(), 0);
        let mut next = held.clone();
        next.replace_shared(vec![(3, "x".into())]);
        let blocks: Vec<KeptBlock> = next.kept_blocks().collect();
        assert_eq!(blocks[0].id, held.storage_id());
        assert_eq!((blocks[0].len, blocks[1].len, blocks.len()), (100, 1, 2));
        assert_eq!(next.kept_text_bytes(), 4);
        let mut later = next.clone();
        later.remove_marked(&[true]);
        assert_eq!(later.kept_text_bytes(), 8);
        // A copy of its own keeps nothing.
        later.push("y".into());
        assert_eq!(
            (later.kept_blocks().count(), later.kept_text_bytes()),
            (0, 0)
        );
        let dead = SharedVec::linked(vec![Arc::new(vec!["ab".to_string(), "cde".into()])], &[1]);
        assert_eq!(dead.kept_text_bytes(), 3);
    }

    #[test]
    fn a_change_out_of_range_panics_and_leaves_the_lists_readable() {
        let held: SharedVec<String> = vec!["a".to_string(), "b".to_string()].into();
        let mut next = held.clone();
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            next.replace_shared(vec![(0, "x".into()), (9, "y".into())])
        }));
        assert!(done.is_err());
        assert_eq!((next[0].as_str(), held[0].as_str()), ("x", "a"));
    }

    /// Entries that own a `Box` (`Node::points`) stay readable in every list, whichever list goes first (for Miri: a header must
    /// not claim the box another header reads).
    #[test]
    fn nodes_with_polygon_points_are_read_from_every_list() {
        let node = |i: usize| -> crate::Node {
            let mut n: crate::Node = serde_json::from_value(serde_json::json!({
                "id": format!("n{i}"), "kind": "k", "label": "l"
            }))
            .expect("a node");
            n.points = Some(Box::new(vec![[i as f64, 0.5]]));
            n
        };
        let held: SharedVec<crate::Node> = (0..40).map(node).collect();
        let mut next = held.clone();
        next.replace_shared(vec![(3, node(100)), (4, node(101))]);
        let mut later = next.clone();
        later.replace_shared(vec![(3, node(102))]);
        later.remove_marked(&[true]);
        later.append(vec![node(103)]);
        let x = |n: &crate::Node| n.points.as_ref().expect("points")[0][0];
        assert_eq!(
            (x(&held[3]), x(&next[3]), x(&later[2])),
            (3.0, 100.0, 102.0)
        );
        assert_eq!(
            (x(&next[4]), x(&later[3]), x(&held[4])),
            (101.0, 101.0, 4.0)
        );
        drop(held);
        assert_eq!((x(&next[5]), x(&later[4])), (5.0, 5.0));
        drop(next);
        assert_eq!((x(&later[3]), x(&later[39])), (101.0, 103.0));
    }
}
