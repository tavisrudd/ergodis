//! Cold dispatch from a byte-sized prime order to a typed field kernel.

/// Select a monomorphized prime-field operation for every prime fitting in `u8`.
/// The order expression is evaluated once. Unsupported orders execute `else`.
/// Dispatch belongs outside numerical loops; arithmetic remains statically typed.
///
/// ```
/// use ergodis::{with_prime_field, FiniteField};
/// let order = with_prime_field!(17u8, |F| Some(<F as FiniteField>::ORDER), else None);
/// assert_eq!(order, Some(17));
/// ```
#[macro_export]
macro_rules! with_prime_field {
    ($order:expr, |$field:ident| $body:expr, else $unsupported:expr) => {
        match $order {
            2 => {
                type $field = $crate::Prime<2>;
                $body
            }
            3 => {
                type $field = $crate::Prime<3>;
                $body
            }
            5 => {
                type $field = $crate::Prime<5>;
                $body
            }
            7 => {
                type $field = $crate::Prime<7>;
                $body
            }
            11 => {
                type $field = $crate::Prime<11>;
                $body
            }
            13 => {
                type $field = $crate::Prime<13>;
                $body
            }
            17 => {
                type $field = $crate::Prime<17>;
                $body
            }
            19 => {
                type $field = $crate::Prime<19>;
                $body
            }
            23 => {
                type $field = $crate::Prime<23>;
                $body
            }
            29 => {
                type $field = $crate::Prime<29>;
                $body
            }
            31 => {
                type $field = $crate::Prime<31>;
                $body
            }
            37 => {
                type $field = $crate::Prime<37>;
                $body
            }
            41 => {
                type $field = $crate::Prime<41>;
                $body
            }
            43 => {
                type $field = $crate::Prime<43>;
                $body
            }
            47 => {
                type $field = $crate::Prime<47>;
                $body
            }
            53 => {
                type $field = $crate::Prime<53>;
                $body
            }
            59 => {
                type $field = $crate::Prime<59>;
                $body
            }
            61 => {
                type $field = $crate::Prime<61>;
                $body
            }
            67 => {
                type $field = $crate::Prime<67>;
                $body
            }
            71 => {
                type $field = $crate::Prime<71>;
                $body
            }
            73 => {
                type $field = $crate::Prime<73>;
                $body
            }
            79 => {
                type $field = $crate::Prime<79>;
                $body
            }
            83 => {
                type $field = $crate::Prime<83>;
                $body
            }
            89 => {
                type $field = $crate::Prime<89>;
                $body
            }
            97 => {
                type $field = $crate::Prime<97>;
                $body
            }
            101 => {
                type $field = $crate::Prime<101>;
                $body
            }
            103 => {
                type $field = $crate::Prime<103>;
                $body
            }
            107 => {
                type $field = $crate::Prime<107>;
                $body
            }
            109 => {
                type $field = $crate::Prime<109>;
                $body
            }
            113 => {
                type $field = $crate::Prime<113>;
                $body
            }
            127 => {
                type $field = $crate::Prime<127>;
                $body
            }
            131 => {
                type $field = $crate::Prime<131>;
                $body
            }
            137 => {
                type $field = $crate::Prime<137>;
                $body
            }
            139 => {
                type $field = $crate::Prime<139>;
                $body
            }
            149 => {
                type $field = $crate::Prime<149>;
                $body
            }
            151 => {
                type $field = $crate::Prime<151>;
                $body
            }
            157 => {
                type $field = $crate::Prime<157>;
                $body
            }
            163 => {
                type $field = $crate::Prime<163>;
                $body
            }
            167 => {
                type $field = $crate::Prime<167>;
                $body
            }
            173 => {
                type $field = $crate::Prime<173>;
                $body
            }
            179 => {
                type $field = $crate::Prime<179>;
                $body
            }
            181 => {
                type $field = $crate::Prime<181>;
                $body
            }
            191 => {
                type $field = $crate::Prime<191>;
                $body
            }
            193 => {
                type $field = $crate::Prime<193>;
                $body
            }
            197 => {
                type $field = $crate::Prime<197>;
                $body
            }
            199 => {
                type $field = $crate::Prime<199>;
                $body
            }
            211 => {
                type $field = $crate::Prime<211>;
                $body
            }
            223 => {
                type $field = $crate::Prime<223>;
                $body
            }
            227 => {
                type $field = $crate::Prime<227>;
                $body
            }
            229 => {
                type $field = $crate::Prime<229>;
                $body
            }
            233 => {
                type $field = $crate::Prime<233>;
                $body
            }
            239 => {
                type $field = $crate::Prime<239>;
                $body
            }
            241 => {
                type $field = $crate::Prime<241>;
                $body
            }
            251 => {
                type $field = $crate::Prime<251>;
                $body
            }
            _ => $unsupported,
        }
    };
}
