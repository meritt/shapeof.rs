use std::fmt::Write;

const MAX_BIGINT_BITS: usize = 16_384;
const MAX_F64_BITS: usize = 1024;
const LIMB_BASE: u64 = 1_000_000_000;

fn radix_prefix(body: &str) -> Option<(u32, &str)> {
    match body.as_bytes() {
        [b'0', b'x' | b'X', _, ..] => Some((16, &body[2..])),
        [b'0', b'o' | b'O', _, ..] => Some((8, &body[2..])),
        [b'0', b'b' | b'B', _, ..] => Some((2, &body[2..])),
        _ => None,
    }
}

pub(super) fn integer(raw: &str) -> bool {
    let unsigned = raw.trim_start_matches(['+', '-']).trim_end_matches('n');
    if let Some((radix, digits)) = radix_prefix(unsigned) {
        return digits.chars().any(|ch| ch.is_digit(radix));
    }
    if matches!(unsigned, "NaN" | "Infinity") {
        return false;
    }

    let (mantissa, exponent) = unsigned.split_once(['e', 'E']).unwrap_or((unsigned, "0"));
    let exponent_magnitude = exponent
        .trim_start_matches(['+', '-'])
        .bytes()
        .fold(0_i64, |n, digit| n.saturating_mul(10).saturating_add(i64::from(digit - b'0')));
    let exponent = if exponent.starts_with('-') { -exponent_magnitude } else { exponent_magnitude };

    let mut fractional = false;
    let mut places = 0_i64;
    let mut zeros = 0_i64;
    let mut nonzero = false;
    for digit in mantissa.bytes() {
        match digit {
            b'.' => fractional = true,
            b'_' => {}
            _ => {
                places += i64::from(fractional);
                if digit == b'0' {
                    zeros += 1;
                } else {
                    nonzero = true;
                    zeros = 0;
                }
            }
        }
    }
    !nonzero || exponent >= places - zeros
}

fn radix_decimal(digits: &str, radix: u32, max_bits: usize) -> Option<String> {
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Some("0".into());
    }
    let bits_per_digit = radix.ilog2() as usize;
    let first = char::from(digits.as_bytes()[0]).to_digit(radix)?;
    let bit_length = (digits.len() - 1) * bits_per_digit + first.ilog2() as usize + 1;
    if bit_length > max_bits {
        return None;
    }

    let mut limbs = vec![0_u32];
    let chunk_size = 28 / bits_per_digit;
    for chunk in digits.as_bytes().chunks(chunk_size) {
        let mut carry = u64::from(u32::from_str_radix(std::str::from_utf8(chunk).ok()?, radix).ok()?);
        let multiplier = u64::from(radix).pow(u32::try_from(chunk.len()).ok()?);
        for limb in &mut limbs {
            let value = u64::from(*limb) * multiplier + carry;
            *limb = (value % LIMB_BASE) as u32;
            carry = value / LIMB_BASE;
        }
        if carry != 0 {
            limbs.push(carry as u32);
        }
    }
    let mut limbs = limbs.into_iter().rev();
    let mut text = limbs.next()?.to_string();
    for limb in limbs {
        let _ = write!(text, "{limb:09}");
    }
    Some(text)
}

fn numeric(raw: &str) -> f64 {
    let body = raw.strip_prefix(['+', '-']).unwrap_or(raw).replace('_', "");
    let digits = body.strip_suffix('n').unwrap_or(&body);
    let value = match radix_prefix(digits) {
        Some((radix, digits)) => radix_decimal(digits, radix, MAX_F64_BITS)
            .map_or(f64::INFINITY, |decimal| decimal.parse().unwrap_or(f64::NAN)),
        None => digits.parse().unwrap_or(f64::NAN),
    };

    if raw.starts_with('-') { -value } else { value }
}

fn js_string(value: f64) -> String {
    ryu_js::Buffer::new().format(value).to_owned()
}

pub(super) fn key(raw: &str) -> Option<String> {
    if let Some(bigint) = raw.strip_suffix('n') {
        let unsigned = bigint.trim_start_matches(['+', '-']).replace('_', "");
        let decimal = match radix_prefix(&unsigned) {
            Some((radix, digits)) => Some(radix_decimal(digits, radix, MAX_BIGINT_BITS)?),
            None => unsigned.bytes().all(|byte| byte.is_ascii_digit()).then(|| {
                let significant = unsigned.trim_start_matches('0');
                if significant.is_empty() { "0".into() } else { significant.to_owned() }
            }),
        };
        if let Some(decimal) = decimal {
            return Some(if raw.starts_with('-') && decimal != "0" { format!("-{decimal}") } else { decimal });
        }
    }
    Some(js_string(numeric(raw)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_javascript() {
        assert_eq!(numeric("0x1F"), 31.0);
        assert_eq!(numeric("-0o17"), -15.0);
        assert_eq!(numeric("0b101"), 5.0);
        assert_eq!(numeric("1_000n"), 1000.0);
        assert_eq!(numeric("1."), 1.0);
        assert_eq!(numeric(".5e1"), 5.0);
        assert!(numeric("NaN").is_nan());
        assert!(numeric("0x_").is_nan());
        assert_eq!(numeric("-Infinity"), f64::NEG_INFINITY);
        assert_eq!(js_string(numeric("1e21")), "1e+21");
        assert_eq!(js_string(numeric("1.50")), "1.5");
        assert_eq!(js_string(numeric("-0")), "0");
        assert_eq!(js_string(numeric("0x10")), "16");
        assert_eq!(js_string(numeric("1e-7")), "1e-7");
        let expected = f64::from_bits((1183 << 52) | 1);
        assert_eq!(numeric("0x10000000000000800000000000000000000000001"), expected);
        assert_eq!(numeric(&format!("0x8{}", "0".repeat(255))), 2.0_f64.powi(1023));
        assert_eq!(numeric(&format!("0x{}", "f".repeat(256))), f64::INFINITY);
        assert_eq!(numeric(&format!("0x1{}", "0".repeat(256))), f64::INFINITY);
    }

    #[test]
    fn radix_key_budget_counts_significant_bits() {
        for (base, bits) in [('x', 4usize), ('o', 3), ('b', 1)] {
            let literal = |width: usize| {
                let leading = 1 << ((width - 1) % bits);
                format!("0{base}00{leading}{}n", "0".repeat((width - 1) / bits))
            };
            assert!(key(&literal(MAX_BIGINT_BITS)).is_some());
            assert!(key(&literal(MAX_BIGINT_BITS + 1)).is_none());
        }
        assert_eq!(key("-0b1_01n").as_deref(), Some("-5"));
        assert_eq!(key("0o777n").as_deref(), Some("511"));
        assert_eq!(key("0x20000000000003n").as_deref(), Some("9007199254740995"));
        assert_eq!(key("9007199254740993").as_deref(), Some("9007199254740992"));
    }
}
