pub fn money(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut result = String::with_capacity(27);
    if n < 0 {
        result.push('-');
    }
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            result.push(',');
        }
        result.push(c);
    }
    result
}
pub fn latin(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '۰'..='۹' | '٠'..='٩' => (b'0' + (c as u8 & 15)) as char,
            _ => c,
        })
        .collect()
}
pub fn size(mut n: f64) -> String {
    for unit in ["B", "KB", "MB", "GB", "TB"] {
        if n < 1024.0 || unit == "TB" {
            return if matches!(unit, "B" | "KB") {
                format!("{n:.0} {unit}")
            } else {
                format!("{n:.2} {unit}").replace(".00 ", " ")
            };
        }
        n /= 1024.0;
    }
    unreachable!()
}
pub fn jalali(y: i32, m: i32, d: i32) -> Option<(i32, i32, i32)> {
    if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let offsets = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let leap = y + i32::from(m > 2);
    let mut days = 355666 + 365 * y + (leap + 3) / 4 - (leap + 99) / 100
        + (leap + 399) / 400
        + d
        + offsets[(m - 1) as usize];
    let mut year = -1595 + 33 * (days / 12053);
    days %= 12053;
    year += 4 * (days / 1461);
    days %= 1461;
    if days > 365 {
        year += (days - 1) / 365;
        days = (days - 1) % 365;
    }
    Some(if days < 186 {
        (year, 1 + days / 31, 1 + days % 31)
    } else {
        (year, 7 + (days - 186) / 30, 1 + (days - 186) % 30)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_formats() {
        assert_eq!(money(i64::MIN), "-9,223,372,036,854,775,808");
        assert_eq!(latin("۱۲۳ ٤٥٦ ریال"), "123 456 ریال");
        assert_eq!(size(2560.0), "2 KB");
        assert_eq!(jalali(2024, 3, 20), Some((1403, 1, 1)));
        assert_eq!(jalali(0, 0, 0), None);
    }
}
