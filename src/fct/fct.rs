/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

#[cfg(test)]
#[path = "test/fct.rs"]
mod tests;

use rust_decimal::prelude::FromPrimitive;
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};

#[macro_export]
macro_rules! fct {
    (-$val:literal) => {{
        let s = concat!("-", stringify!($val));
        $crate::fct::FCT(s.parse::<$crate::rust_decimal::Decimal>().expect("invalid fct literal"))
    }};
    ($val:literal) => {{
        let s = stringify!($val);
        let s = if s.starts_with('"') && s.ends_with('"') { &s[1..s.len() - 1] } else { s };

        $crate::fct::FCT(s.parse::<$crate::rust_decimal::Decimal>().expect("invalid fct literal"))
    }};
    ($val:expr) => {
        $val.parse::<$crate::fct::FCT>().expect("invalid fct value")
    };
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, sqlx::Type)]
#[sqlx(transparent)]
pub struct FCT(pub Decimal);

impl FCT {
    pub fn new(val: Decimal) -> Self {
        Self(val)
    }

    pub fn trim(&self, precision: u32) -> Self {
        if self.0.scale() > precision { Self(self.0.round_dp_with_strategy(precision, RoundingStrategy::ToZero)) } else { *self }
    }

    pub fn to_str(&self, precision: usize) -> String {
        if precision == 0 {
            self.0.normalize().to_string()
        } else {
            let val = self.0.round_dp_with_strategy(precision as u32, RoundingStrategy::ToZero);
            format!("{:.*}", precision, val)
        }
    }

    pub fn to_display(&self, thousand_separator: &str, decimal_separator: &str) -> String {
        let s = self.0.to_string();
        let parts: Vec<&str> = s.split('.').collect();
        let int_part = parts[0];

        // Optimize capacity estimation
        let mut formatted_int = String::with_capacity(int_part.len() + int_part.len() / 3 * thousand_separator.len());
        let mut count = 0;
        let is_negative = int_part.starts_with('-');
        let digits = if is_negative { &int_part[1..] } else { int_part };

        for c in digits.chars().rev() {
            if count == 3 {
                for sc in thousand_separator.chars().rev() {
                    formatted_int.push(sc);
                }
                count = 0;
            }
            formatted_int.push(c);
            count += 1;
        }
        if is_negative {
            formatted_int.push('-');
        }
        let formatted_int: String = formatted_int.chars().rev().collect();

        if parts.len() > 1 { format!("{}{}{}", formatted_int, decimal_separator, parts[1]) } else { formatted_int }
    }

    /// Gives a JSON number, which keeps 15 to 17 digits. A longer value is rounded: `123456789012345.6789` becomes
    /// `123456789012345.67`. Use `to_string()` where every digit counts.
    pub fn to_json(&self) -> crate::json::Value {
        let s = self.0.normalize().to_string();
        crate::json::from_str::<crate::json::Value>(&s).unwrap_or(crate::json::json!(s))
    }

    pub fn to_json_val(val: &str) -> crate::json::Value {
        val.parse::<Self>().map(|fct| fct.to_json()).unwrap_or(crate::json::json!(val))
    }

    pub fn checked_add(self, rhs: Self) -> Option<Self> {
        self.0.checked_add(rhs.0).map(Self)
    }

    pub fn checked_sub(self, rhs: Self) -> Option<Self> {
        self.0.checked_sub(rhs.0).map(Self)
    }

    pub fn checked_mul(self, rhs: Self) -> Option<Self> {
        self.0.checked_mul(rhs.0).map(Self)
    }

    pub fn checked_div(self, rhs: Self) -> Option<Self> {
        self.0.checked_div(rhs.0).map(Self)
    }

    pub fn checked_rem(self, rhs: Self) -> Option<Self> {
        self.0.checked_rem(rhs.0).map(Self)
    }
}

impl From<Decimal> for FCT {
    fn from(val: Decimal) -> Self {
        FCT(val)
    }
}

impl From<FCT> for Decimal {
    fn from(val: FCT) -> Decimal {
        val.0
    }
}

impl std::str::FromStr for FCT {
    type Err = rust_decimal::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let d = Decimal::from_str(s)?;
        Ok(FCT(d))
    }
}

impl std::ops::Deref for FCT {
    type Target = Decimal;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for FCT {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl std::fmt::Display for FCT {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

macro_rules! impl_op {
    ($trait:ident, $method:ident) => {
        impl std::ops::$trait for FCT {
            type Output = Self;
            fn $method(self, rhs: Self) -> Self::Output {
                Self(self.0.$method(rhs.0))
            }
        }
    };
}

macro_rules! impl_op_assign {
    ($trait:ident, $method:ident) => {
        impl std::ops::$trait for FCT {
            fn $method(&mut self, rhs: Self) {
                self.0.$method(rhs.0)
            }
        }
    };
}

impl_op!(Add, add);
impl_op!(Sub, sub);
impl_op!(Mul, mul);
impl_op!(Div, div);
impl_op!(Rem, rem);

impl_op_assign!(AddAssign, add_assign);
impl_op_assign!(SubAssign, sub_assign);
impl_op_assign!(MulAssign, mul_assign);
impl_op_assign!(DivAssign, div_assign);
impl_op_assign!(RemAssign, rem_assign);

impl std::iter::Sum for FCT {
    fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
        iter.fold(Self::default(), |a, b| a + b)
    }
}

impl<'a> std::iter::Sum<&'a FCT> for FCT {
    fn sum<I: Iterator<Item = &'a Self>>(iter: I) -> Self {
        iter.fold(Self::default(), |a, b| a + *b)
    }
}

macro_rules! impl_op_primitive {
    ($trait:ident, $method:ident, $($t:ty),*) => {
        $(
            impl std::ops::$trait<$t> for FCT {
                type Output = Self;
                fn $method(self, rhs: $t) -> Self::Output {
                    Self(self.0.$method(Decimal::from(rhs)))
                }
            }

            impl std::ops::$trait<FCT> for $t {
                type Output = FCT;
                fn $method(self, rhs: FCT) -> Self::Output {
                    FCT(Decimal::from(self).$method(rhs.0))
                }
            }
        )*
    };
}

impl_op_primitive!(Add, add, i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize);
impl_op_primitive!(Sub, sub, i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize);
impl_op_primitive!(Mul, mul, i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize);
impl_op_primitive!(Div, div, i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize);
impl_op_primitive!(Rem, rem, i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize);

macro_rules! impl_op_float {
    ($trait:ident, $method:ident, $($t:ty, $from:ident),*) => {
        $(
            impl std::ops::$trait<$t> for FCT {
                type Output = Self;
                fn $method(self, rhs: $t) -> Self::Output {
                    Self(self.0.$method(Decimal::$from(rhs).unwrap_or_default()))
                }
            }

            impl std::ops::$trait<FCT> for $t {
                type Output = FCT;
                fn $method(self, rhs: FCT) -> Self::Output {
                    FCT(Decimal::$from(self).unwrap_or_default().$method(rhs.0))
                }
            }
        )*
    };
}

impl_op_float!(Add, add, f32, from_f32, f64, from_f64);
impl_op_float!(Sub, sub, f32, from_f32, f64, from_f64);
impl_op_float!(Mul, mul, f32, from_f32, f64, from_f64);
impl_op_float!(Div, div, f32, from_f32, f64, from_f64);
impl_op_float!(Rem, rem, f32, from_f32, f64, from_f64);

macro_rules! impl_cmp_primitive {
    ($($t:ty),*) => {
        $(
            impl std::cmp::PartialEq<$t> for FCT {
                fn eq(&self, other: &$t) -> bool {
                    self.0 == Decimal::from(*other)
                }
            }

            impl std::cmp::PartialEq<FCT> for $t {
                fn eq(&self, other: &FCT) -> bool {
                    Decimal::from(*self) == other.0
                }
            }

            impl std::cmp::PartialOrd<$t> for FCT {
                fn partial_cmp(&self, other: &$t) -> Option<std::cmp::Ordering> {
                    self.0.partial_cmp(&Decimal::from(*other))
                }
            }

            impl std::cmp::PartialOrd<FCT> for $t {
                fn partial_cmp(&self, other: &FCT) -> Option<std::cmp::Ordering> {
                    Decimal::from(*self).partial_cmp(&other.0)
                }
            }
        )*
    };
}

impl_cmp_primitive!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

impl std::cmp::PartialEq<i128> for FCT {
    fn eq(&self, other: &i128) -> bool {
        Decimal::from_i128(*other).is_some_and(|d| self.0 == d)
    }
}

impl std::cmp::PartialEq<FCT> for i128 {
    fn eq(&self, other: &FCT) -> bool {
        Decimal::from_i128(*self).is_some_and(|d| d == other.0)
    }
}

impl std::cmp::PartialOrd<i128> for FCT {
    fn partial_cmp(&self, other: &i128) -> Option<std::cmp::Ordering> {
        match Decimal::from_i128(*other) {
            Some(d) => self.0.partial_cmp(&d),
            None => Some(if *other > 0 { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater }),
        }
    }
}

impl std::cmp::PartialOrd<FCT> for i128 {
    fn partial_cmp(&self, other: &FCT) -> Option<std::cmp::Ordering> {
        match Decimal::from_i128(*self) {
            Some(d) => d.partial_cmp(&other.0),
            None => Some(if *self > 0 { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Less }),
        }
    }
}

impl std::cmp::PartialEq<u128> for FCT {
    fn eq(&self, other: &u128) -> bool {
        Decimal::from_u128(*other).is_some_and(|d| self.0 == d)
    }
}

impl std::cmp::PartialEq<FCT> for u128 {
    fn eq(&self, other: &FCT) -> bool {
        Decimal::from_u128(*self).is_some_and(|d| d == other.0)
    }
}

impl std::cmp::PartialOrd<u128> for FCT {
    fn partial_cmp(&self, other: &u128) -> Option<std::cmp::Ordering> {
        match Decimal::from_u128(*other) {
            Some(d) => self.0.partial_cmp(&d),
            None => Some(std::cmp::Ordering::Less),
        }
    }
}

impl std::cmp::PartialOrd<FCT> for u128 {
    fn partial_cmp(&self, other: &FCT) -> Option<std::cmp::Ordering> {
        match Decimal::from_u128(*self) {
            Some(d) => d.partial_cmp(&other.0),
            None => Some(std::cmp::Ordering::Greater),
        }
    }
}

macro_rules! impl_cmp_float {
    ($($t:ty, $from:ident),*) => {
        $(
            impl std::cmp::PartialEq<$t> for FCT {
                fn eq(&self, other: &$t) -> bool {
                    if other.is_nan() {
                        return false;
                    }
                    match Decimal::$from(*other) {
                        Some(d) if *other != 0.0 && d.is_zero() => false,
                        Some(d) => self.0 == d,
                        None => false,
                    }
                }
            }

            impl std::cmp::PartialEq<FCT> for $t {
                fn eq(&self, other: &FCT) -> bool {
                    other.eq(self)
                }
            }

            impl std::cmp::PartialOrd<$t> for FCT {
                fn partial_cmp(&self, other: &$t) -> Option<std::cmp::Ordering> {
                    if other.is_nan() {
                        return None;
                    }
                    match Decimal::$from(*other) {
                        Some(d) => {
                            if *other != 0.0 && d.is_zero() && self.0.is_zero() {
                                return Some(if *other > 0.0 {
                                    std::cmp::Ordering::Less
                                } else {
                                    std::cmp::Ordering::Greater
                                });
                            }
                            self.0.partial_cmp(&d)
                        }
                        None => Some(if *other > 0.0 {
                            std::cmp::Ordering::Less
                        } else {
                            std::cmp::Ordering::Greater
                        }),
                    }
                }
            }

            impl std::cmp::PartialOrd<FCT> for $t {
                fn partial_cmp(&self, other: &FCT) -> Option<std::cmp::Ordering> {
                    other.partial_cmp(self).map(|ord| ord.reverse())
                }
            }
        )*
    };
}

impl_cmp_float!(f32, from_f32, f64, from_f64);
