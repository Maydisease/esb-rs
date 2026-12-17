/// Declares a set of bit flags the way Go code does with a named integer
/// type and a block of "1 << iota" constants. The constants are declared
/// next to the type (not as associated constants) because Go constants are
/// package-level names.
///
/// ```
/// esbuild_go_std::go_flags! {
///     pub struct Flags(u8);
///     /// The first flag
///     const FIRST = 1 << 0;
///     const SECOND = 1 << 1;
/// }
///
/// let mut flags = FIRST;
/// flags |= SECOND;
/// assert!(flags.has(SECOND));
/// flags &= !FIRST;
/// assert!(!flags.has(FIRST));
/// ```
#[macro_export]
macro_rules! go_flags {
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident($ty:ty);
        $(
            $(#[$flag_meta:meta])*
            const $flag:ident = $value:expr;
        )*
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
        $vis struct $name(pub $ty);

        $(
            $(#[$flag_meta])*
            $vis const $flag: $name = $name($value);
        )*

        impl $name {
            #[inline]
            pub const fn has(self, flag: $name) -> bool {
                (self.0 & flag.0) != 0
            }
        }

        impl ::std::ops::BitOr for $name {
            type Output = $name;
            #[inline]
            fn bitor(self, rhs: $name) -> $name {
                $name(self.0 | rhs.0)
            }
        }

        impl ::std::ops::BitOrAssign for $name {
            #[inline]
            fn bitor_assign(&mut self, rhs: $name) {
                self.0 |= rhs.0;
            }
        }

        impl ::std::ops::BitAnd for $name {
            type Output = $name;
            #[inline]
            fn bitand(self, rhs: $name) -> $name {
                $name(self.0 & rhs.0)
            }
        }

        impl ::std::ops::BitAndAssign for $name {
            #[inline]
            fn bitand_assign(&mut self, rhs: $name) {
                self.0 &= rhs.0;
            }
        }

        impl ::std::ops::Not for $name {
            type Output = $name;
            #[inline]
            fn not(self) -> $name {
                $name(!self.0)
            }
        }

        impl ::std::fmt::Debug for $name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                write!(f, concat!(stringify!($name), "({:#b})"), self.0)
            }
        }
    };
}
