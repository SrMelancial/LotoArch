//! Numbers with SI prefixes: "500m", "2,5 V", "20kHz", "100us" ↔ f64.

use serde_json::Value;

/// Reads a number with optional prefix and unit. `None` if it cannot be understood (or is not finite).
pub fn parse(s: &str) -> Option<f64> {
    let s = s.trim().replace(',', ".").replace('µ', "u").replace('μ', "u");
    let cut = s
        .char_indices()
        .find(|(i, c)| {
            let exp = (*c == 'e' || *c == 'E') && s[i + 1..].starts_with(|n: char| n.is_ascii_digit() || n == '-' || n == '+');
            let after_exp = *i > 0 && (*c == '-' || *c == '+') && s[..*i].ends_with(['e', 'E']);
            !(c.is_ascii_digit() || *c == '.' || (*i == 0 && (*c == '-' || *c == '+')) || exp || after_exp)
        })
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    let digits = &s[..cut];
    let rest = s[cut..].trim();
    const UNITS: [&str; 12] = ["", "V", "v", "s", "Hz", "hz", "A", "W", "div", "x", "X", "S/s"];
    let mult = |c: char| match c {
        'p' => Some(-12),
        'n' => Some(-9),
        'u' => Some(-6),
        'm' => Some(-3),
        'k' | 'K' => Some(3),
        'M' => Some(6),
        'G' => Some(9),
        _ => None,
    };
    let exp: i32 = if UNITS.contains(&rest) {
        0
    } else {
        let c = rest.chars().next()?;
        let unit = rest[c.len_utf8()..].trim();
        if !UNITS.contains(&unit) {
            return None;
        }
        mult(c)?
    };
    // Prefix as an exponent of the text itself: "100u" gives exactly 1e-4.
    let n: f64 = if exp == 0 {
        digits.parse().ok()?
    } else if digits.contains(['e', 'E']) {
        digits.parse::<f64>().ok()? * 10f64.powi(exp)
    } else {
        format!("{digits}e{exp}").parse().ok()?
    };
    Some(n).filter(|v| v.is_finite())
}

/// JSON number or text with a prefix.
pub fn value(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64().filter(|x| x.is_finite()),
        Value::String(s) => parse(s),
        _ => None,
    }
}

/// Short text with SI prefix and `digits` significant digits: `format(0.00123, "s", 4)` = "1.23 ms".
pub fn format(v: f64, unit: &str, digits: usize) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    if v == 0.0 {
        return format!("0 {unit}").trim_end().into();
    }
    const P: [(f64, &str); 8] = [(1e9, "G"), (1e6, "M"), (1e3, "k"), (1.0, ""), (1e-3, "m"), (1e-6, "µ"), (1e-9, "n"), (1e-12, "p")];
    // round before choosing the prefix: 999.96 → 1.000 k
    let mag = v.abs().log10().floor();
    let q = 10f64.powf(mag - digits as f64 + 1.0);
    let r = (v / q).round() * q;
    let (m, p) = P.into_iter().find(|(m, _)| r.abs() >= m * 0.999_999_999).unwrap_or(P[7]);
    let x = r / m;
    let int = x.abs().max(1.0).log10().floor() as usize + 1;
    let dec = digits.saturating_sub(int);
    let mut t = format!("{x:.dec$}");
    if t.contains('.') {
        t = t.trim_end_matches('0').trim_end_matches('.').into();
    }
    format!("{t} {p}{unit}").trim_end().into()
}

/// Next value of the 1-2-5 series (`dir` > 0 goes up, < 0 goes down).
pub fn step_125(v: f64, dir: i32) -> f64 {
    let e = v.log10().floor() as i32;
    let mut all = Vec::new();
    for k in e - 1..=e + 1 {
        for m in [1.0, 2.0, 5.0] {
            all.push(format!("{m}e{k}").parse::<f64>().unwrap_or(1.0));
        }
    }
    if dir > 0 {
        all.into_iter().find(|x| *x > v * 1.001).unwrap_or(v)
    } else {
        all.into_iter().rev().find(|x| *x < v * 0.999).unwrap_or(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_prefixes() {
        for (s, v) in [("500m", 0.5), ("2,5 V", 2.5), ("20kHz", 2e4), ("100us", 1e-4), ("100µs", 1e-4), ("-3", -3.0), ("1e-3", 1e-3), ("4M", 4e6), ("1 ms", 1e-3), ("10x", 10.0)] {
            assert!((parse(s).unwrap_or(f64::NAN) - v).abs() < v.abs() * 1e-9, "{s}");
        }
        for s in ["", "abc", "1 q", "NaN", "inf", "1 mfoo"] {
            assert_eq!(parse(s), None, "{s}");
        }
    }
    #[test]
    fn writes_prefixes() {
        assert_eq!(format(0.00123, "s", 4), "1.23 ms");
        assert_eq!(format(999.96, "Hz", 4), "1 kHz");
        assert_eq!(format(-0.5, "V", 3), "-500 mV");
        assert_eq!(format(0.0, "V", 3), "0 V");
        assert_eq!(format(19999.7, "Hz", 6), "19.9997 kHz");
    }
    #[test]
    fn steps() {
        assert_eq!(step_125(1e-3, 1), 2e-3);
        assert_eq!(step_125(1e-3, -1), 5e-4);
        assert_eq!(step_125(5e-5, 1), 1e-4);
        assert_eq!(step_125(3e-5, 1), 5e-5);
    }
}
