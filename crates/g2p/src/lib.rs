//! Arithmetic in fields of 16 and 256 elements, without tables: as much of it as reading QR
//! codes takes.

use std::ops::{Add, AddAssign, Div, Mul, MulAssign};

pub trait GaloisField: Add<Output = Self> + AddAssign + Mul<Output = Self> + MulAssign + Div<Output = Self> + Copy + PartialEq + Eq {
    const ZERO: Self;
    const ONE: Self;
    /// Its powers are all the elements but zero.
    const GENERATOR: Self;
    fn pow(self, n: usize) -> Self;
}

/// Multiply polynomials over two elements, and take the rest after dividing by `modulus`.
pub const fn times(mut a: u32, mut b: u32, bits: u32, modulus: u32) -> u32 {
    let mut out = 0;
    while b > 0 {
        if b & 1 == 1 {
            out ^= a;
        }
        b >>= 1;
        a <<= 1;
        if a >> bits == 1 {
            a ^= modulus;
        }
    }
    out
}

#[macro_export]
macro_rules! g2p {
    ($name:ident, $bits:literal, modulus: $modulus:literal) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub struct $name(pub u8);

        #[allow(clippy::suspicious_arithmetic_impl)]
        impl core::ops::Add for $name {
            type Output = $name;
            fn add(self, o: $name) -> $name {
                $name(self.0 ^ o.0)
            }
        }

        #[allow(clippy::suspicious_op_assign_impl)]
        impl core::ops::AddAssign for $name {
            fn add_assign(&mut self, o: $name) {
                self.0 ^= o.0;
            }
        }

        impl core::ops::Mul for $name {
            type Output = $name;
            fn mul(self, o: $name) -> $name {
                $name($crate::times(self.0 as u32, o.0 as u32, $bits, $modulus) as u8)
            }
        }

        impl core::ops::MulAssign for $name {
            fn mul_assign(&mut self, o: $name) {
                *self = *self * o;
            }
        }

        impl core::ops::Div for $name {
            type Output = $name;
            fn div(self, o: $name) -> $name {
                assert!(o.0 != 0, "division by zero");
                // Every element to the power of how many there are, less one, is one.
                self * $crate::GaloisField::pow(o, (1 << $bits) - 2)
            }
        }

        impl $crate::GaloisField for $name {
            const ZERO: $name = $name(0);
            const ONE: $name = $name(1);
            const GENERATOR: $name = $name(2);

            fn pow(self, n: usize) -> $name {
                let (mut out, mut base, mut n) = ($name(1), self, n % ((1 << $bits) - 1));
                while n > 0 {
                    if n & 1 == 1 {
                        out *= base;
                    }
                    base *= base;
                    n >>= 1;
                }
                out
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::GaloisField;

    g2p!(GF16, 4, modulus: 0b1_0011);
    g2p!(GF256, 8, modulus: 0b1_0001_1101);

    #[test]
    fn the_laws_hold() {
        // Known values from the QR code's own tables.
        assert_eq!(GF256::GENERATOR.pow(8), GF256(29));
        assert_eq!(GF256::GENERATOR.pow(25), GF256(3));
        assert_eq!(GF16::GENERATOR.pow(4), GF16(3));
        for a in 1..=255u8 {
            assert_eq!(GF256(a) * (GF256::ONE / GF256(a)), GF256::ONE);
            assert_eq!((GF256(a) * GF256(77)) / GF256(77), GF256(a));
        }
        let all: std::collections::HashSet<u8> = (0..255).map(|n| GF256::GENERATOR.pow(n).0).collect();
        assert_eq!(all.len(), 255);
        assert_eq!((1..16).filter(|&a| GF16(a) / GF16(a) == GF16::ONE).count(), 15);
    }
}
