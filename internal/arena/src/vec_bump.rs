//! A list that is stored in the arena. The other way of storing a list is in
//! "vec_heap.rs", and both have the same interface.
//!
//! The list is a block of arena memory and the number of items in it. It
//! doesn't keep a reference to the arena, so growing it needs an "Alloc".
//! Nothing in an arena is ever dropped or given back: a block that the list
//! has outgrown, and an item that is removed without being returned, are
//! left where they are until the arena is freed.

use std::fmt;
use std::mem::MaybeUninit;
use std::ops::{Deref, DerefMut};

use crate::Alloc;

/// A list with one owner. See the top of "lib.rs".
///
/// This has the parts of the interface of the standard "Vec" that are used.
/// Add more as they are needed, to both ways of storing a list. Everything
/// that a slice can do is available too.
pub struct Vec<'a, T> {
    // Invariant: the first "len" items of this are initialized
    buffer: &'a mut [MaybeUninit<T>],
    len: usize,
}

#[cold]
#[inline(never)]
unsafe fn grow_raw<'a>(
    alloc: Alloc<'a>,
    old_ptr: *const u8,
    len: usize,
    old_cap: usize,
    additional: usize,
    elem_size: usize,
    elem_align: usize,
) -> (*mut u8, usize) {
    let needed = len.checked_add(additional).expect("capacity overflow");
    let capacity = needed.max(old_cap * 2).max(4);
    let new_ptr = alloc.alloc_raw_uninit(capacity, elem_size, elem_align);
    if len > 0 && elem_size > 0 {
        std::ptr::copy_nonoverlapping(old_ptr, new_ptr, len * elem_size);
    }
    (new_ptr, capacity)
}

impl<'a, T> Vec<'a, T> {
    #[inline]
    pub(crate) fn new_in(_alloc: Alloc<'a>) -> Self {
        Vec { buffer: &mut [], len: 0 }
    }

    #[inline]
    pub(crate) fn with_capacity_in(capacity: usize, alloc: Alloc<'a>) -> Self {
        Vec { buffer: alloc.uninit_slice(capacity), len: 0 }
    }

    pub(crate) fn from_std_in(items: std::vec::Vec<T>, alloc: Alloc<'a>) -> Self {
        let mut vec = Vec::with_capacity_in(items.len(), alloc);
        for item in items {
            vec.buffer[vec.len].write(item);
            vec.len += 1;
        }
        vec
    }

    #[cold]
    #[inline(never)]
    fn grow(&mut self, alloc: Alloc<'a>, additional: usize) {
        // SAFETY: The first `self.len` items are initialized and `MaybeUninit<T>` is moved
        // bitwise once into the new bump allocation; the old buffer is abandoned immediately.
        let (new_ptr, capacity) = unsafe {
            grow_raw(
                alloc,
                self.buffer.as_ptr() as *const u8,
                self.len,
                self.buffer.len(),
                additional,
                std::mem::size_of::<T>(),
                std::mem::align_of::<T>(),
            )
        };
        self.buffer = unsafe { std::slice::from_raw_parts_mut(new_ptr as *mut MaybeUninit<T>, capacity) };
    }

    #[inline]
    pub fn push(&mut self, alloc: Alloc<'a>, value: T) {
        if self.len == self.buffer.len() {
            self.grow(alloc, 1);
        }
        self.buffer[self.len].write(value);
        self.len += 1;
    }

    pub fn insert(&mut self, alloc: Alloc<'a>, index: usize, value: T) {
        assert!(index <= self.len, "insertion index (is {index}) should be <= len (is {})", self.len);
        self.push(alloc, value);
        self[index..].rotate_right(1);
    }

    pub fn extend(&mut self, alloc: Alloc<'a>, items: impl IntoIterator<Item = T>) {
        let items = items.into_iter();
        self.reserve(alloc, items.size_hint().0);
        for item in items {
            self.push(alloc, item);
        }
    }

    /// Moves everything out of the other list and onto the end of this one
    pub fn append(&mut self, alloc: Alloc<'a>, other: &mut Vec<'a, T>) {
        self.reserve(alloc, other.len);
        let count = std::mem::replace(&mut other.len, 0);
        for item in &other.buffer[..count] {
            // SAFETY: These items were initialized, and the other list has
            // given them up (its length was set to zero first)
            self.push(alloc, unsafe { item.assume_init_read() });
        }
    }

    pub fn reserve(&mut self, alloc: Alloc<'a>, additional: usize) {
        if self.buffer.len() - self.len < additional {
            self.grow(alloc, additional);
        }
    }

    #[inline]
    pub fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        self.len -= 1;

        // SAFETY: This item was initialized, and it's no longer part of the list
        Some(unsafe { self.buffer[self.len].assume_init_read() })
    }

    pub fn remove(&mut self, index: usize) -> T {
        assert!(index < self.len, "removal index (is {index}) should be < len (is {})", self.len);
        self[index..].rotate_left(1);
        self.pop().unwrap()
    }

    pub fn truncate(&mut self, len: usize) {
        self.len = self.len.min(len);
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&T) -> bool) {
        let mut kept = 0;
        for i in 0..self.len {
            if keep(&self[i]) {
                self.buffer.swap(kept, i);
                kept += 1;
            }
        }
        self.len = kept;
    }
}

// An empty list doesn't need any memory, so it doesn't need an arena
impl<T> Default for Vec<'_, T> {
    fn default() -> Self {
        Vec { buffer: &mut [], len: 0 }
    }
}

impl<T> Deref for Vec<'_, T> {
    type Target = [T];

    #[inline]
    fn deref(&self) -> &[T] {
        let items: *const [MaybeUninit<T>] = &self.buffer[..self.len];

        // SAFETY: The first "len" items are initialized, and "MaybeUninit<T>"
        // has the same layout as "T"
        unsafe { &*(items as *const [T]) }
    }
}

impl<T> DerefMut for Vec<'_, T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut [T] {
        let items: *mut [MaybeUninit<T>] = &mut self.buffer[..self.len];

        // SAFETY: The first "len" items are initialized, and "MaybeUninit<T>"
        // has the same layout as "T"
        unsafe { &mut *(items as *mut [T]) }
    }
}

pub struct IntoIter<'a, T> {
    // Invariant: all of these are initialized
    items: std::slice::IterMut<'a, MaybeUninit<T>>,
}

impl<T> Iterator for IntoIter<'_, T> {
    type Item = T;

    #[inline]
    fn next(&mut self) -> Option<T> {
        // SAFETY: The item is initialized, and the iterator never returns it again
        self.items.next().map(|item| unsafe { item.assume_init_read() })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.items.size_hint()
    }
}

impl<T> DoubleEndedIterator for IntoIter<'_, T> {
    fn next_back(&mut self) -> Option<T> {
        // SAFETY: The item is initialized, and the iterator never returns it again
        self.items.next_back().map(|item| unsafe { item.assume_init_read() })
    }
}

impl<T> ExactSizeIterator for IntoIter<'_, T> {}

impl<'a, T> IntoIterator for Vec<'a, T> {
    type Item = T;
    type IntoIter = IntoIter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        IntoIter { items: self.buffer[..self.len].iter_mut() }
    }
}

impl<'b, T> IntoIterator for &'b Vec<'_, T> {
    type Item = &'b T;
    type IntoIter = std::slice::Iter<'b, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'b, T> IntoIterator for &'b mut Vec<'_, T> {
    type Item = &'b mut T;
    type IntoIter = std::slice::IterMut<'b, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl<T: fmt::Debug> fmt::Debug for Vec<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        (**self).fmt(f)
    }
}

impl<T: PartialEq> PartialEq for Vec<'_, T> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}
