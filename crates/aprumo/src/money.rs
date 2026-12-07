//! Money and quantities (design §3.1).
//!
//! `Money` is an integer amount in the currency's minor unit (cents for BRL)
//! plus an ISO 4217 currency. `Qty` is an integer. Stored values are `i128`;
//! the deltas actions apply (`Money+`, `Qty+`) are strictly positive and fit
//! in `i64`. The base only adds and subtracts: no multiplication, division,
//! rounding or floating point. Adding different currencies is an error, and
//! so is overflow (unreachable in practice, see [`MAX_DELTAS_PER_VALUE`]).

use core::fmt;

/// Deltas any one stored value can receive over its life, far beyond any
/// written rate limit (10,000 writes per second for 3,000 years is about
/// 10^15). With deltas up to `i64::MAX`, values stay within
/// `MAX_DELTAS_PER_VALUE * i64::MAX`, which leaves room in `i128`.
pub const MAX_DELTAS_PER_VALUE: i128 = 1_000_000_000_000_000;

/// The largest absolute value deltas can drive a stored value to.
pub const REACHABLE: i128 = MAX_DELTAS_PER_VALUE * i64::MAX as i128;

// Reaching REACHABLE and applying one more delta must not overflow i128.
const _: () = assert!(REACHABLE <= i128::MAX - i64::MAX as i128);

/// ISO 4217 currencies with a defined minor unit (list one, 2026): code and
/// number of decimal places. Funds codes are included; precious metals,
/// testing and "no currency" codes are not.
const CURRENCIES: [(&str, u8); 164] = [
    ("AED", 2),
    ("AFN", 2),
    ("ALL", 2),
    ("AMD", 2),
    ("AOA", 2),
    ("ARS", 2),
    ("AUD", 2),
    ("AWG", 2),
    ("AZN", 2),
    ("BAM", 2),
    ("BBD", 2),
    ("BDT", 2),
    ("BHD", 3),
    ("BIF", 0),
    ("BMD", 2),
    ("BND", 2),
    ("BOB", 2),
    ("BOV", 2),
    ("BRL", 2),
    ("BSD", 2),
    ("BTN", 2),
    ("BWP", 2),
    ("BYN", 2),
    ("BZD", 2),
    ("CAD", 2),
    ("CDF", 2),
    ("CHE", 2),
    ("CHF", 2),
    ("CHW", 2),
    ("CLF", 4),
    ("CLP", 0),
    ("CNY", 2),
    ("COP", 2),
    ("COU", 2),
    ("CRC", 2),
    ("CUP", 2),
    ("CVE", 2),
    ("CZK", 2),
    ("DJF", 0),
    ("DKK", 2),
    ("DOP", 2),
    ("DZD", 2),
    ("EGP", 2),
    ("ERN", 2),
    ("ETB", 2),
    ("EUR", 2),
    ("FJD", 2),
    ("FKP", 2),
    ("GBP", 2),
    ("GEL", 2),
    ("GHS", 2),
    ("GIP", 2),
    ("GMD", 2),
    ("GNF", 0),
    ("GTQ", 2),
    ("GYD", 2),
    ("HKD", 2),
    ("HNL", 2),
    ("HTG", 2),
    ("HUF", 2),
    ("IDR", 2),
    ("ILS", 2),
    ("INR", 2),
    ("IQD", 3),
    ("IRR", 2),
    ("ISK", 0),
    ("JMD", 2),
    ("JOD", 3),
    ("JPY", 0),
    ("KES", 2),
    ("KGS", 2),
    ("KHR", 2),
    ("KMF", 0),
    ("KPW", 2),
    ("KRW", 0),
    ("KWD", 3),
    ("KYD", 2),
    ("KZT", 2),
    ("LAK", 2),
    ("LBP", 2),
    ("LKR", 2),
    ("LRD", 2),
    ("LSL", 2),
    ("LYD", 3),
    ("MAD", 2),
    ("MDL", 2),
    ("MGA", 2),
    ("MKD", 2),
    ("MMK", 2),
    ("MNT", 2),
    ("MOP", 2),
    ("MRU", 2),
    ("MUR", 2),
    ("MVR", 2),
    ("MWK", 2),
    ("MXN", 2),
    ("MXV", 2),
    ("MYR", 2),
    ("MZN", 2),
    ("NAD", 2),
    ("NGN", 2),
    ("NIO", 2),
    ("NOK", 2),
    ("NPR", 2),
    ("NZD", 2),
    ("OMR", 3),
    ("PAB", 2),
    ("PEN", 2),
    ("PGK", 2),
    ("PHP", 2),
    ("PKR", 2),
    ("PLN", 2),
    ("PYG", 0),
    ("QAR", 2),
    ("RON", 2),
    ("RSD", 2),
    ("RUB", 2),
    ("RWF", 0),
    ("SAR", 2),
    ("SBD", 2),
    ("SCR", 2),
    ("SDG", 2),
    ("SEK", 2),
    ("SGD", 2),
    ("SHP", 2),
    ("SLE", 2),
    ("SOS", 2),
    ("SRD", 2),
    ("SSP", 2),
    ("STN", 2),
    ("SVC", 2),
    ("SYP", 2),
    ("SZL", 2),
    ("THB", 2),
    ("TJS", 2),
    ("TMT", 2),
    ("TND", 3),
    ("TOP", 2),
    ("TRY", 2),
    ("TTD", 2),
    ("TWD", 2),
    ("TZS", 2),
    ("UAH", 2),
    ("UGX", 0),
    ("USD", 2),
    ("USN", 2),
    ("UYI", 0),
    ("UYU", 2),
    ("UYW", 4),
    ("UZS", 2),
    ("VED", 2),
    ("VES", 2),
    ("VND", 0),
    ("VUV", 0),
    ("WST", 2),
    ("XAF", 0),
    ("XCD", 2),
    ("XCG", 2),
    ("XOF", 0),
    ("XPF", 0),
    ("YER", 2),
    ("ZAR", 2),
    ("ZMW", 2),
    ("ZWG", 2),
];

/// An ISO 4217 currency.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Currency {
    code: &'static str,
    minor_units: u8,
}

impl Currency {
    /// Looks a currency up by its three-letter code. Usable in `const`
    /// context, so `Money(XXX)` is checked at compile time.
    pub const fn from_code(code: &str) -> Option<Self> {
        let mut i = 0;
        while i < CURRENCIES.len() {
            let (known, minor_units) = CURRENCIES[i];
            if str_eq(known, code) {
                return Some(Self {
                    code: known,
                    minor_units,
                });
            }
            i += 1;
        }
        None
    }

    /// Three-letter code.
    pub const fn code(self) -> &'static str {
        self.code
    }

    /// Decimal places of the minor unit.
    pub const fn minor_units(self) -> u8 {
        self.minor_units
    }
}

impl fmt::Debug for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code)
    }
}

/// Arithmetic that cannot be done.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MoneyError {
    /// The two sides have different currencies.
    #[error("different currencies")]
    CurrencyMismatch,
    /// The result does not fit (reported as the generic conflict of §12).
    #[error("overflow")]
    Overflow,
    /// A delta that is not strictly positive.
    #[error("deltas are strictly positive")]
    NotPositive,
}

/// An amount of money in a currency's minor unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Money {
    /// Amount in the minor unit.
    pub minor: i128,
    /// Currency.
    pub currency: Currency,
}

/// A strictly positive amount of money, up to `i64::MAX` minor units: what
/// one action call adds or subtracts (`Money+`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MoneyDelta {
    minor: i64,
    currency: Currency,
}

impl MoneyDelta {
    /// A delta, refused unless strictly positive.
    pub const fn new(minor: i64, currency: Currency) -> Result<Self, MoneyError> {
        if minor <= 0 {
            return Err(MoneyError::NotPositive);
        }
        Ok(Self { minor, currency })
    }

    /// Amount in the minor unit.
    pub const fn minor(self) -> i64 {
        self.minor
    }

    /// Currency.
    pub const fn currency(self) -> Currency {
        self.currency
    }
}

impl Money {
    /// Zero in a currency.
    pub const fn zero(currency: Currency) -> Self {
        Self { minor: 0, currency }
    }

    /// Adds a delta of the same currency.
    pub fn checked_add(self, delta: MoneyDelta) -> Result<Self, MoneyError> {
        self.apply(delta, i128::checked_add)
    }

    /// Subtracts a delta of the same currency.
    pub fn checked_sub(self, delta: MoneyDelta) -> Result<Self, MoneyError> {
        self.apply(delta, i128::checked_sub)
    }

    fn apply(
        self,
        delta: MoneyDelta,
        op: fn(i128, i128) -> Option<i128>,
    ) -> Result<Self, MoneyError> {
        if self.currency != delta.currency {
            return Err(MoneyError::CurrencyMismatch);
        }
        let minor = op(self.minor, i128::from(delta.minor)).ok_or(MoneyError::Overflow)?;
        Ok(Self {
            minor,
            currency: self.currency,
        })
    }

    /// Storage form: the amount as a decimal string (never a JSON number,
    /// which would lose precision past 2^53) and the currency code.
    pub fn to_storage(self) -> (String, &'static str) {
        (self.minor.to_string(), self.currency.code)
    }

    /// Reads the storage form back.
    pub fn from_storage(minor: &str, code: &str) -> Option<Self> {
        Some(Self {
            minor: minor.parse().ok()?,
            currency: Currency::from_code(code)?,
        })
    }
}

impl fmt::Display for Money {
    /// `-1234.56 BRL`: the minor unit placed by the ISO decimals.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let decimals = u32::from(self.currency.minor_units);
        let scale = 10u128.pow(decimals);
        let sign = if self.minor < 0 { "-" } else { "" };
        let abs = self.minor.unsigned_abs();
        if decimals == 0 {
            return write!(f, "{sign}{abs} {}", self.currency.code);
        }
        write!(
            f,
            "{sign}{}.{:0width$} {}",
            abs / scale,
            abs % scale,
            self.currency.code,
            width = decimals as usize
        )
    }
}

/// A quantity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Qty(pub i128);

/// A strictly positive quantity, up to `i64::MAX` (`Qty+`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct QtyDelta(i64);

impl QtyDelta {
    /// A delta, refused unless strictly positive.
    pub const fn new(value: i64) -> Result<Self, MoneyError> {
        if value <= 0 {
            return Err(MoneyError::NotPositive);
        }
        Ok(Self(value))
    }

    /// The value.
    pub const fn get(self) -> i64 {
        self.0
    }
}

impl Qty {
    /// Adds a delta.
    pub fn checked_add(self, delta: QtyDelta) -> Result<Self, MoneyError> {
        self.0
            .checked_add(i128::from(delta.0))
            .map(Self)
            .ok_or(MoneyError::Overflow)
    }

    /// Subtracts a delta.
    pub fn checked_sub(self, delta: QtyDelta) -> Result<Self, MoneyError> {
        self.0
            .checked_sub(i128::from(delta.0))
            .map(Self)
            .ok_or(MoneyError::Overflow)
    }
}

/// Byte-wise string equality, usable in `const` context.
pub(crate) const fn str_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brl() -> Result<Currency, &'static str> {
        Currency::from_code("BRL").ok_or("BRL")
    }

    #[test]
    fn currencies_are_known_by_code_with_iso_decimals() -> Result<(), &'static str> {
        assert_eq!(brl()?.minor_units(), 2);
        assert_eq!(Currency::from_code("JPY").ok_or("JPY")?.minor_units(), 0);
        assert_eq!(Currency::from_code("KWD").ok_or("KWD")?.minor_units(), 3);
        assert_eq!(Currency::from_code("CLF").ok_or("CLF")?.minor_units(), 4);
        assert!(Currency::from_code("XXX").is_none());
        assert!(Currency::from_code("brl").is_none());
        assert!(
            CURRENCIES.windows(2).all(|w| w[0].0 < w[1].0),
            "codes are sorted and unique"
        );
        Ok(())
    }

    #[test]
    fn different_currencies_do_not_mix() -> Result<(), MoneyError> {
        let usd = Currency::from_code("USD").ok_or(MoneyError::CurrencyMismatch)?;
        let brl = Currency::from_code("BRL").ok_or(MoneyError::CurrencyMismatch)?;
        let delta = MoneyDelta::new(100, usd)?;
        assert_eq!(
            Money::zero(brl).checked_add(delta),
            Err(MoneyError::CurrencyMismatch)
        );
        Ok(())
    }

    #[test]
    fn deltas_are_strictly_positive() -> Result<(), MoneyError> {
        let brl = Currency::from_code("BRL").ok_or(MoneyError::CurrencyMismatch)?;
        assert_eq!(MoneyDelta::new(0, brl), Err(MoneyError::NotPositive));
        assert_eq!(MoneyDelta::new(-5, brl), Err(MoneyError::NotPositive));
        assert_eq!(QtyDelta::new(0), Err(MoneyError::NotPositive));
        Ok(())
    }

    #[test]
    fn storage_is_a_decimal_string_and_round_trips() -> Result<(), &'static str> {
        let money = Money {
            minor: i128::MAX,
            currency: brl()?,
        };
        let (minor, code) = money.to_storage();
        assert_eq!(minor, i128::MAX.to_string());
        assert_eq!(Money::from_storage(&minor, code), Some(money));
        assert_eq!(Money::from_storage("1.5", "BRL"), None);
        Ok(())
    }

    #[test]
    fn display_places_the_minor_unit() -> Result<(), &'static str> {
        let show = |minor, code| {
            Currency::from_code(code).map(|currency| Money { minor, currency }.to_string())
        };
        assert_eq!(show(-123_456, "BRL"), Some("-1234.56 BRL".into()));
        assert_eq!(show(5, "BRL"), Some("0.05 BRL".into()));
        assert_eq!(show(1_000, "JPY"), Some("1000 JPY".into()));
        assert_eq!(show(1_234, "KWD"), Some("1.234 KWD".into()));
        Ok(())
    }

    #[test]
    fn overflow_is_an_error_not_a_wrap() -> Result<(), MoneyError> {
        let brl = Currency::from_code("BRL").ok_or(MoneyError::CurrencyMismatch)?;
        let top = Money {
            minor: i128::MAX,
            currency: brl,
        };
        assert_eq!(
            top.checked_add(MoneyDelta::new(1, brl)?),
            Err(MoneyError::Overflow)
        );
        assert_eq!(
            Qty(i128::MIN).checked_sub(QtyDelta::new(1)?),
            Err(MoneyError::Overflow)
        );
        Ok(())
    }
}
