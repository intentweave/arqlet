use serde::{Deserialize, Serialize};
use std::mem::ManuallyDrop;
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
    /// Whether both hold the same list in memory.
    pub fn ptr_eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Repr::Plain(a), Repr::Plain(b)) => Arc::ptr_eq(a, b),
            (Repr::Prefix(a), Repr::Prefix(b)) => {
                Arc::ptr_eq(&a.buf, &b.buf) && a.view.len() == b.view.len()
            }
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
            let list = Self::unshared_vec(&mut self.0, len).unwrap_or_else(|| match &self.0 {
                Repr::Prefix(p) => p.view.to_vec(),
                Repr::Plain(_) => unreachable!(),
            });
            self.0 = Repr::Plain(Arc::new(list));
        }
        match &mut self.0 {
            Repr::Plain(list) => list,
            Repr::Prefix(_) => unreachable!(),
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

    /// Provisional (#580): adds `items` to the end. A list that nobody else holds grows in place. A list another holds is not
    /// copied when it shares a storage with room behind its end that no other list has claimed: the entries are written there
    /// (O(items)), and the other lists keep reading their own first entries. Otherwise the list is copied once into a storage with
    /// room for later appends (an eighth of its length, at least the items), O(length). The result is the list the same
    /// `Extend::extend` gives.
    pub fn append(&mut self, items: Vec<T>)
    where
        T: Clone,
    {
        if items.is_empty() {
            return;
        }
        if !shares::<T>() {
            return self.plain_mut().extend(items);
        }
        let n = items.len();
        match &mut self.0 {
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
        let old: &[T] = match &self.0 {
            Repr::Plain(list) => list,
            Repr::Prefix(p) => &p.view,
        };
        let mut list = Vec::with_capacity(old.len() + n + (old.len() / 8).max(n));
        list.extend_from_slice(old);
        list.extend(items);
        let len = list.len();
        // SAFETY: all `len` entries are initialised and nobody else reads this storage yet.
        self.0 = Repr::Prefix(unsafe { Prefix::over(Arc::new(Buf::new(list)), len) });
    }

    fn plain_mut(&mut self) -> &mut Vec<T>
    where
        T: Clone,
    {
        Arc::make_mut(self.plain())
    }
}
impl<T> Clone for SharedVec<T> {
    fn clone(&self) -> Self {
        SharedVec(match &self.0 {
            Repr::Plain(list) => Repr::Plain(list.clone()),
            Repr::Prefix(p) => Repr::Prefix(p.clone()),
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
        for seed in 0..20u64 {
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
}
