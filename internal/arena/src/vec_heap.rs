//! A list that is its own heap allocation (a standard "Vec"). The other way
//! of storing a list is in "vec_bump.rs", and both have the same interface.

use std::fmt;
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};

use crate::Alloc;

/// A list with one owner. See the top of "lib.rs".
///
/// This has the parts of the interface of the standard "Vec" that are used.
/// Add more as they are needed, to both ways of storing a list. Everything
/// that a slice can do is available too.
pub struct Vec<'a, T> {
    inner: std::vec::Vec<T>,
    marker: PhantomData<&'a mut T>,
}

pub type IntoIter<'a, T> = std::vec::IntoIter<T>;

impl<'a, T> Vec<'a, T> {
    #[inline]
    pub(crate) fn new_in(_alloc: Alloc<'a>) -> Self {
        Vec { inner: std::vec::Vec::new(), marker: PhantomData }
    }

    #[inline]
    pub(crate) fn with_capacity_in(capacity: usize, _alloc: Alloc<'a>) -> Self {
        Vec { inner: std::vec::Vec::with_capacity(capacity), marker: PhantomData }
    }

    #[inline]
    pub(crate) fn from_std_in(items: std::vec::Vec<T>, _alloc: Alloc<'a>) -> Self {
        Vec { inner: items, marker: PhantomData }
    }

    #[inline]
    pub fn push(&mut self, _alloc: Alloc<'a>, value: T) {
        self.inner.push(value);
    }

    pub fn insert(&mut self, _alloc: Alloc<'a>, index: usize, value: T) {
        self.inner.insert(index, value);
    }

    pub fn extend(&mut self, _alloc: Alloc<'a>, items: impl IntoIterator<Item = T>) {
        self.inner.extend(items);
    }

    /// Moves everything out of the other list and onto the end of this one
    pub fn append(&mut self, _alloc: Alloc<'a>, other: &mut Vec<'a, T>) {
        self.inner.append(&mut other.inner);
    }

    pub fn reserve(&mut self, _alloc: Alloc<'a>, additional: usize) {
        self.inner.reserve(additional);
    }

    #[inline]
    pub fn pop(&mut self) -> Option<T> {
        self.inner.pop()
    }

    pub fn remove(&mut self, index: usize) -> T {
        self.inner.remove(index)
    }

    pub fn truncate(&mut self, len: usize) {
        self.inner.truncate(len);
    }

    pub fn clear(&mut self) {
        self.inner.clear();
    }

    pub fn retain(&mut self, keep: impl FnMut(&T) -> bool) {
        self.inner.retain(keep);
    }
}

// An empty list doesn't need any memory, so it doesn't need an arena
impl<T> Default for Vec<'_, T> {
    fn default() -> Self {
        Vec { inner: std::vec::Vec::new(), marker: PhantomData }
    }
}

impl<T> Deref for Vec<'_, T> {
    type Target = [T];

    #[inline]
    fn deref(&self) -> &[T] {
        &self.inner
    }
}

impl<T> DerefMut for Vec<'_, T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut [T] {
        &mut self.inner
    }
}

impl<'a, T> IntoIterator for Vec<'a, T> {
    type Item = T;
    type IntoIter = IntoIter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.inner.into_iter()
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
