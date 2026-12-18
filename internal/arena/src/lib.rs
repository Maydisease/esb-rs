//! Where the memory for an AST comes from. This isn't a port of a Go package.
//! Go has a garbage collector, and this is what the port uses in its place.
//!
//! Everything that is part of an AST lives as long as an "Arena", which is
//! the lifetime "'a" on the AST types:
//!
//! - Text and other plain data (names, the code units of a string) is always
//!   allocated in the arena itself and is referred to with "&'a".
//! - Nodes and lists are a "Box<'a, T>" and a "Vec<'a, T>". Each of them has
//!   exactly one owner and is changed through "&mut", like the types of the
//!   same name in the standard library. Where they are stored is decided in
//!   this crate, by the "bump-nodes" feature:
//!
//!   - Without it (the default), each one is its own heap allocation that is
//!     freed when its owner is dropped.
//!   - With it, they are allocated in the arena too, and all of it is freed
//!     at once when the arena is dropped.
//!
//! Both have been measured (see "AGENTS.md"). Which one is better depends on
//! the platform, so code that uses an AST is written against this interface
//! and the decision stays in one place. The rules that make that possible:
//!
//! - Only make these with an "Alloc" (there is no "Box::new"). Operations that
//!   can make a list longer take the "Alloc" too. A list doesn't keep a
//!   reference to the arena, because an arena can only be used by one thread
//!   at a time and an AST has to be able to move to another thread.
//! - Don't put anything that owns heap memory inside an AST (no "String" or
//!   standard "Vec"), and don't rely on "Drop" for anything in an AST. With
//!   "bump-nodes", nothing in the arena is ever dropped.
//! - Copy an AST with "CloneIn" instead of "Clone", because a copy needs to
//!   know which arena to go in.

use std::fmt;
use std::marker::PhantomData;
use std::mem::ManuallyDrop;
use std::ops::{Deref, DerefMut};

use bumpalo::Bump;

#[cfg(feature = "bump-nodes")]
use std::mem::MaybeUninit;

#[cfg(not(feature = "bump-nodes"))]
type BoxImpl<'a, T> = std::boxed::Box<T>;
#[cfg(feature = "bump-nodes")]
type BoxImpl<'a, T> = &'a mut T;

#[cfg(not(feature = "bump-nodes"))]
#[path = "vec_heap.rs"]
mod vec;
#[cfg(feature = "bump-nodes")]
#[path = "vec_bump.rs"]
mod vec;

pub use vec::{IntoIter, Vec};

/// True if nodes and lists are allocated in the arena
pub const BUMP_NODES: bool = cfg!(feature = "bump-nodes");

#[derive(Default)]
pub struct Arena {
    bump: Bump,
}

impl Arena {
    pub fn new() -> Arena {
        Arena { bump: Bump::new() }
    }

    #[inline]
    pub fn alloc(&self) -> Alloc<'_> {
        Alloc { bump: &self.bump }
    }

    /// The number of bytes that have been requested from the system
    pub fn allocated_bytes(&self) -> usize {
        self.bump.allocated_bytes()
    }
}

/// This is how everything in an AST is allocated. It's a reference to an
/// arena, so it's cheap to copy and pass around.
#[derive(Clone, Copy)]
pub struct Alloc<'a> {
    bump: &'a Bump,
}

impl<'a> Alloc<'a> {
    #[inline]
    pub fn new_box<T>(self, value: T) -> Box<'a, T> {
        #[cfg(not(feature = "bump-nodes"))]
        let inner = std::boxed::Box::new(value);
        #[cfg(feature = "bump-nodes")]
        let inner = self.bump.alloc(value);
        Box { inner, marker: PhantomData }
    }

    #[inline]
    pub fn new_vec<T>(self) -> Vec<'a, T> {
        Vec::new_in(self)
    }

    #[inline]
    pub fn vec_with_capacity<T>(self, capacity: usize) -> Vec<'a, T> {
        Vec::with_capacity_in(capacity, self)
    }

    pub fn vec_from_iter<T>(self, items: impl IntoIterator<Item = T>) -> Vec<'a, T> {
        let items = items.into_iter();
        let mut vec = self.vec_with_capacity(items.size_hint().0);
        vec.extend(self, items);
        vec
    }

    #[cfg(feature = "bump-nodes")]
    #[inline(never)]
    pub(crate) fn alloc_raw_uninit(self, len: usize, elem_size: usize, elem_align: usize) -> *mut u8 {
        if len == 0 || elem_size == 0 {
            return std::ptr::without_provenance_mut(elem_align);
        }
        let byte_len = len.checked_mul(elem_size).expect("capacity overflow");
        let layout = std::alloc::Layout::from_size_align(byte_len, elem_align).expect("capacity overflow");
        self.bump.alloc_layout(layout).as_ptr()
    }

    #[cfg(feature = "bump-nodes")]
    #[inline]
    pub(crate) fn uninit_slice<T>(self, len: usize) -> &'a mut [MaybeUninit<T>] {
        let ptr =
            self.alloc_raw_uninit(len, std::mem::size_of::<T>(), std::mem::align_of::<T>()) as *mut MaybeUninit<T>;
        // SAFETY: `alloc_raw_uninit` returns a properly aligned pointer into `self.bump`
        // valid for `len` elements of `MaybeUninit<T>` (or a dangling aligned pointer when empty/ZST).
        unsafe { std::slice::from_raw_parts_mut(ptr, len) }
    }

    /// Turns a list that was built somewhere else into part of an AST. This is
    /// free when lists are on the heap, and a copy when they are in the arena.
    #[inline]
    pub fn vec_from_std<T>(self, items: std::vec::Vec<T>) -> Vec<'a, T> {
        Vec::from_std_in(items, self)
    }

    /// Copies text into the arena
    #[inline]
    pub fn str(self, text: &str) -> &'a str {
        self.bump.alloc_str(text)
    }

    /// Copies plain data into the arena
    #[inline]
    pub fn slice<T: Copy>(self, items: &[T]) -> &'a [T] {
        self.bump.alloc_slice_copy(items)
    }

    #[inline]
    pub fn slice_from_iter<T: Copy>(self, items: impl ExactSizeIterator<Item = T>) -> &'a [T] {
        self.bump.alloc_slice_fill_iter(items)
    }
}

/// A node with one owner. See the top of this file.
pub struct Box<'a, T> {
    inner: BoxImpl<'a, T>,

    // This makes the type behave the same way to the compiler no matter where
    // the node is stored
    marker: PhantomData<&'a mut T>,
}

impl<T> Box<'_, T> {
    /// Takes the value out of the box
    #[inline]
    pub fn into_inner(self) -> T {
        #[cfg(not(feature = "bump-nodes"))]
        return *self.inner;

        // SAFETY: This is the only reference to the value (it's a "&mut"),
        // and it's given up here without the value being dropped, so the
        // value is moved out exactly once.
        #[cfg(feature = "bump-nodes")]
        return unsafe { std::ptr::read(self.inner) };
    }
}

impl<T> Deref for Box<'_, T> {
    type Target = T;

    #[inline]
    #[allow(clippy::explicit_auto_deref)] // This is needed for one of the two ways of storing a node
    fn deref(&self) -> &T {
        &*self.inner
    }
}

impl<T> DerefMut for Box<'_, T> {
    #[inline]
    #[allow(clippy::explicit_auto_deref)] // This is needed for one of the two ways of storing a node
    fn deref_mut(&mut self) -> &mut T {
        &mut *self.inner
    }
}

impl<T: fmt::Debug> fmt::Debug for Box<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        (**self).fmt(f)
    }
}

impl<T: PartialEq> PartialEq for Box<'_, T> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

/// Makes a deep copy of part of an AST. This is what to use where the Go
/// code has the same node in two places and both of them are needed.
pub trait CloneIn<'a>: Sized {
    fn clone_in(&self, alloc: Alloc<'a>) -> Self;
}

impl<'a, T: CloneIn<'a>> CloneIn<'a> for Box<'a, T> {
    fn clone_in(&self, alloc: Alloc<'a>) -> Self {
        alloc.new_box((**self).clone_in(alloc))
    }
}

impl<'a, T: CloneIn<'a>> CloneIn<'a> for Vec<'a, T> {
    fn clone_in(&self, alloc: Alloc<'a>) -> Self {
        alloc.vec_from_iter(self.iter().map(|item| item.clone_in(alloc)))
    }
}

impl<'a, T: CloneIn<'a>> CloneIn<'a> for Option<T> {
    fn clone_in(&self, alloc: Alloc<'a>) -> Self {
        self.as_ref().map(|value| value.clone_in(alloc))
    }
}

// Data in the arena is immutable, so a copy can share it
impl<'a, T: ?Sized> CloneIn<'a> for &'a T {
    fn clone_in(&self, _alloc: Alloc<'a>) -> Self {
        self
    }
}

/// Implements "CloneIn" for types that are "Copy"
#[macro_export]
macro_rules! clone_in_by_copy {
    ($($ty:ty),* $(,)?) => {
        $(
            impl<'a> $crate::CloneIn<'a> for $ty {
                #[inline]
                fn clone_in(&self, _alloc: $crate::Alloc<'a>) -> Self {
                    *self
                }
            }
        )*
    };
}

clone_in_by_copy!((), bool, char, u8, u16, u32, u64, usize, i8, i16, i32, i64, isize, f32, f64);

/// Type constructor for an immutable value whose lifetime `'a` is tied to an [`Arena`].
///
/// # Safety
///
/// `Value<'a>` must have identical layout for every lifetime `'a` (standard for
/// lifetime-parameterized structs/enums without specialization) and must not
/// contain interior mutability that could store a shorter-lived `'a` reference
/// through a shared `&Value<'a>`.
pub unsafe trait ArenaValue {
    type Value<'a>;
}

/// An [`Arena`] together with an immutable value allocated inside it.
///
/// Used by caches and the build graph to own both an AST and its arena and
/// share immutable references (`&Value<'_>`) across threads via `Arc<Frozen<_>>`.
/// Once constructed, the arena is never allocated from again.
pub struct Frozen<T: ArenaValue> {
    // Dropped first (in Drop) while `owner` and `arena` are still alive.
    value: ManuallyDrop<T::Value<'static>>,
    // Optional heap-allocated owner (e.g., `Source`) kept as a raw pointer so
    // moving `Frozen` never retags or invalidates borrows into it.
    owner: Option<*mut (dyn std::any::Any + Send + Sync)>,
    // Heap-allocated `Arena` kept as a raw pointer so moving `Frozen` never
    // retags or invalidates pointers into the arena.
    arena: *mut Arena,
}

// SAFETY: `Arena` is `Send`, `owner` (when present) is `Send + Sync`, and once
// frozen no further allocations happen, so moving `Frozen<T>` across threads is
// sound whenever `Value<'static>: Send`.
unsafe impl<T: ArenaValue> Send for Frozen<T> where T::Value<'static>: Send {}

// SAFETY: Once frozen, `arena` and `owner` are never mutated or allocated from
// again, so sharing `&Frozen<T>` across threads is sound whenever `Value<'static>: Sync`.
unsafe impl<T: ArenaValue> Sync for Frozen<T> where T::Value<'static>: Sync {}

struct RawArenaGuard {
    owner: Option<*mut (dyn std::any::Any + Send + Sync)>,
    arena: *mut Arena,
}

impl Drop for RawArenaGuard {
    fn drop(&mut self) {
        // SAFETY: Only runs if `build` unwinds or returns Err before ownership transfers to `Frozen`.
        unsafe {
            if let Some(owner) = self.owner {
                drop(std::boxed::Box::from_raw(owner));
            }
            drop(std::boxed::Box::from_raw(self.arena));
        }
    }
}

impl<T: ArenaValue> Frozen<T> {
    /// Allocates a new [`Arena`], runs `build` to produce a value in it, and
    /// freezes both together.
    pub fn new<F>(build: F) -> Self
    where
        F: for<'a> FnOnce(Alloc<'a>) -> T::Value<'a>,
    {
        let arena = std::boxed::Box::into_raw(std::boxed::Box::new(Arena::new()));
        let guard = RawArenaGuard { owner: None, arena };
        // SAFETY: `arena` points to a live heap-allocated `Arena` that will not
        // move and will only be dropped after `value` is dropped. The higher-
        // ranked closure cannot observe `'static`, and `get` shortens the
        // lifetime back to `&self`.
        let value = unsafe {
            let alloc: Alloc<'static> = (*arena).alloc();
            build(alloc)
        };
        std::mem::forget(guard);
        Self { value: ManuallyDrop::new(value), owner: None, arena }
    }

    /// Allocates a new [`Arena`] alongside a pinned `owner` (for example a
    /// `Source` whose bytes the frozen AST borrows zero-copy), runs `build`,
    /// and freezes all three together.
    pub fn new_with<O, F>(owner: O, build: F) -> Self
    where
        O: Send + Sync + 'static,
        F: for<'a> FnOnce(Alloc<'a>, &'a O) -> T::Value<'a>,
    {
        let arena = std::boxed::Box::into_raw(std::boxed::Box::new(Arena::new()));
        let owner_typed: *mut O = std::boxed::Box::into_raw(std::boxed::Box::new(owner));
        let owner_any: *mut (dyn std::any::Any + Send + Sync) = owner_typed;
        let guard = RawArenaGuard { owner: Some(owner_any), arena };
        // SAFETY: Both `arena` and `owner_typed` point to live heap allocations
        // that will not move and will only be dropped after `value` is dropped.
        // We derive `&'static O` from `owner_typed` (the same allocation stored
        // as `owner_any` without creating a conflicting mutable alias). The
        // higher-ranked closure cannot observe `'static`, and `get` shortens
        // the lifetime back to `&self`.
        let value = unsafe {
            let alloc: Alloc<'static> = (*arena).alloc();
            let owner_ref: &'static O = &*owner_typed;
            build(alloc, owner_ref)
        };
        std::mem::forget(guard);
        Self { value: ManuallyDrop::new(value), owner: Some(owner_any), arena }
    }

    /// Fallible version of [`Frozen::new`].
    pub fn try_new<E, F>(build: F) -> Result<Self, E>
    where
        F: for<'a> FnOnce(Alloc<'a>) -> Result<T::Value<'a>, E>,
    {
        let arena = std::boxed::Box::into_raw(std::boxed::Box::new(Arena::new()));
        let guard = RawArenaGuard { owner: None, arena };
        // SAFETY: Same as `Frozen::new`; if `build` returns `Err` or unwinds,
        // `guard` frees `arena`.
        let value = unsafe {
            let alloc: Alloc<'static> = (*arena).alloc();
            build(alloc)?
        };
        std::mem::forget(guard);
        Ok(Self { value: ManuallyDrop::new(value), owner: None, arena })
    }

    /// Returns a shared reference to the frozen value, tied to the borrow of `self`.
    #[inline]
    pub fn get<'a>(&'a self) -> &'a T::Value<'a> {
        // SAFETY: Per `ArenaValue`'s safety contract, `Value<'a>` has the same
        // layout as `Value<'static>` and cannot store `'a` through `&self`, so
        // shortening the lifetime to `'a` (the borrow of `self`) is sound.
        unsafe {
            let ptr: *const T::Value<'static> = &*self.value;
            &*ptr.cast::<T::Value<'a>>()
        }
    }
}

impl<T: ArenaValue> Drop for Frozen<T> {
    fn drop(&mut self) {
        // SAFETY: Drop `value` first while `owner` and `arena` are still alive,
        // then free `owner` and `arena`.
        unsafe {
            ManuallyDrop::drop(&mut self.value);
            if let Some(owner) = self.owner {
                drop(std::boxed::Box::from_raw(owner));
            }
            drop(std::boxed::Box::from_raw(self.arena));
        }
    }
}

impl<T: ArenaValue> fmt::Debug for Frozen<T>
where
    for<'a> T::Value<'a>: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.get().fmt(f)
    }
}
