//! Patient-record helpers shared by the server and the client: sound-alike name keys, UHID check digits,
//! Indian states and PIN codes, vital-sign ranges and money formatting.
//! (Features modelled on OpenMRS name phonetics, ID generation and address hierarchy; MOHAN's own rules.)

/// A sound-alike key for a name, tuned for Indian names written in English letters:
/// "Sunita" / "Suneeta" / "Sunitha", "Mohammed" / "Mohamad" / "Muhammad", "Lakshmi" / "Laxmi" share a key.
pub fn phonetic(name: &str) -> String {
    let s: String = name.to_lowercase().chars().filter(|c| c.is_ascii_alphabetic()).collect();
    if s.is_empty() {
        return String::new();
    }
    // Spelling variants that sound alike.
    let mut s = s
        .replace("ksh", "x")
        .replace("ks", "x")
        .replace("ph", "f")
        .replace("bh", "b")
        .replace("dh", "d")
        .replace("th", "t")
        .replace("gh", "g")
        .replace("kh", "k")
        .replace("ch", "c")
        .replace("sh", "s")
        .replace("ck", "k")
        .replace("q", "k")
        .replace('z', "j")
        .replace('w', "v")
        .replace('y', "i");
    s = s.replace('h', "");
    let first = s.chars().next().unwrap_or('a');
    let first_vowel = "aeiou".contains(first);
    let mut out = String::new();
    if first_vowel {
        out.push('a'); // initial vowels vary ("Ishwar" / "Eshwar")
    }
    let mut prev = '\0';
    for c in s.chars() {
        let c = match c {
            'c' | 'k' | 'g' => 'k',
            'v' | 'b' => 'b',
            'd' | 't' => 't',
            other => other,
        };
        if "aeiou".contains(c) {
            prev = '\0';
            continue;
        }
        if c != prev {
            out.push(c);
        }
        prev = c;
    }
    if out.is_empty() { "a".into() } else { out }
}

/// Keys for each word of a name or search text (words shorter than 2 letters are ignored).
pub fn phonetic_words(text: &str) -> Vec<String> {
    let mut keys: Vec<String> = text
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| w.chars().count() >= 2)
        .map(phonetic)
        .filter(|k| k.len() >= 2)
        .collect();
    keys.dedup();
    keys
}

/// Luhn check digit over the digits of `s` (letters and separators ignored).
pub fn luhn_digit(s: &str) -> u32 {
    let digits: Vec<u32> = s.chars().filter_map(|c| c.to_digit(10)).collect();
    let mut sum = 0;
    for (i, d) in digits.iter().rev().enumerate() {
        let mut x = *d;
        if i % 2 == 0 {
            x *= 2;
            if x > 9 {
                x -= 9;
            }
        }
        sum += x;
    }
    (10 - sum % 10) % 10
}

/// A UHID with its check digit: "FAC-01-26-000123" → "FAC-01-26-000123-7".
pub fn uhid_with_check(base: &str) -> String {
    format!("{base}-{}", luhn_digit(base))
}

/// For text that looks like a full UHID with a check digit: Some(true) if it is consistent, Some(false) if
/// it has a typing mistake, None if it is not a full UHID.
pub fn uhid_check(text: &str) -> Option<bool> {
    let t = text.trim().to_uppercase();
    let re = regex::Regex::new(r"^([A-Z]{3}-\d{2}-\d{2}-\d{6})-(\d)$").ok()?;
    let c = re.captures(&t)?;
    let want = luhn_digit(&c[1]);
    Some(c[2].parse::<u32>().ok() == Some(want))
}

/// States and union territories of India.
pub const INDIAN_STATES: &[&str] = &[
    "Andaman and Nicobar Islands", "Andhra Pradesh", "Arunachal Pradesh", "Assam", "Bihar", "Chandigarh", "Chhattisgarh",
    "Dadra and Nagar Haveli and Daman and Diu", "Delhi", "Goa", "Gujarat", "Haryana", "Himachal Pradesh", "Jammu and Kashmir",
    "Jharkhand", "Karnataka", "Kerala", "Ladakh", "Lakshadweep", "Madhya Pradesh", "Maharashtra", "Manipur", "Meghalaya", "Mizoram",
    "Nagaland", "Odisha", "Puducherry", "Punjab", "Rajasthan", "Sikkim", "Tamil Nadu", "Telangana", "Tripura", "Uttar Pradesh",
    "Uttarakhand", "West Bengal",
];

/// The state a 6-digit PIN code most likely belongs to (by its first digits). Postal circles do not follow
/// state borders exactly, so this is a suggestion for an empty State field, never an override.
pub fn state_for_pin(pin: &str) -> Option<&'static str> {
    let p = pin.trim();
    if p.len() != 6 || !p.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let n3: u32 = p[..3].parse().ok()?;
    let n2 = n3 / 10;
    Some(match n3 {
        403 => "Goa",
        605 | 609 if p.starts_with("6050") || p.starts_with("6096") => "Puducherry",
        246 | 248 | 249 | 263 => "Uttarakhand",
        814..=816 | 825..=835 => "Jharkhand",
        682 if p.starts_with("6825") => "Lakshadweep",
        744 => "Andaman and Nicobar Islands",
        737 => "Sikkim",
        790..=792 => "Arunachal Pradesh",
        793 | 794 => "Meghalaya",
        795 => "Manipur",
        796 => "Mizoram",
        797 | 798 => "Nagaland",
        799 => "Tripura",
        160 => "Chandigarh",
        194 => "Ladakh",
        396 if p.starts_with("3962") => "Dadra and Nagar Haveli and Daman and Diu",
        _ => match n2 {
            11 => "Delhi",
            12 | 13 => "Haryana",
            14 | 15 => "Punjab",
            17 => "Himachal Pradesh",
            18 | 19 => "Jammu and Kashmir",
            20..=28 => "Uttar Pradesh",
            30..=34 => "Rajasthan",
            36..=39 => "Gujarat",
            40..=44 => "Maharashtra",
            45..=48 => "Madhya Pradesh",
            49 => "Chhattisgarh",
            50 => "Telangana",
            51..=53 => "Andhra Pradesh",
            56..=59 => "Karnataka",
            60..=66 => "Tamil Nadu",
            67..=69 => "Kerala",
            70..=74 => "West Bengal",
            75..=77 => "Odisha",
            78 => "Assam",
            80..=85 => "Bihar",
            _ => return None,
        },
    })
}

/// Adult reference ranges for vital signs: (key, label, unit, low, high, critical low, critical high).
pub const VITAL_RANGES: &[(&str, &str, &str, f64, f64, f64, f64)] = &[
    ("bpSystolic", "BP systolic", "mmHg", 90.0, 140.0, 80.0, 180.0),
    ("bpDiastolic", "BP diastolic", "mmHg", 60.0, 90.0, 40.0, 120.0),
    ("pulse", "Pulse", "/min", 60.0, 100.0, 40.0, 140.0),
    ("respRate", "Resp. rate", "/min", 12.0, 20.0, 8.0, 30.0),
    ("tempC", "Temp", "°C", 36.1, 37.5, 35.0, 39.5),
    ("spo2", "SpO₂", "%", 95.0, 100.0, 90.0, 101.0),
];

/// "normal" | "abnormal" | "critical" for a vital sign value (unknown keys are "normal").
pub fn vital_flag(key: &str, v: f64) -> &'static str {
    match VITAL_RANGES.iter().find(|r| r.0 == key) {
        Some(&(_, _, _, lo, hi, clo, chi)) => {
            if v < clo || v > chi {
                "critical"
            } else if v < lo || v > hi {
                "abnormal"
            } else {
                "normal"
            }
        }
        None => "normal",
    }
}

/// Body-mass index from kg and cm, one decimal.
pub fn bmi(weight_kg: f64, height_cm: f64) -> Option<f64> {
    if weight_kg <= 0.0 || height_cm < 30.0 {
        return None;
    }
    let m = height_cm / 100.0;
    Some((weight_kg / (m * m) * 10.0).round() / 10.0)
}

/// A lab value against its reference range: "low" | "high" | "critical_low" | "critical_high" | "normal".
pub fn lab_flag(v: f64, low: Option<f64>, high: Option<f64>, crit_low: Option<f64>, crit_high: Option<f64>) -> &'static str {
    if crit_low.is_some_and(|c| v < c) {
        "critical_low"
    } else if crit_high.is_some_and(|c| v > c) {
        "critical_high"
    } else if low.is_some_and(|l| v < l) {
        "low"
    } else if high.is_some_and(|h| v > h) {
        "high"
    } else {
        "normal"
    }
}

/// Paise → "Rupees one thousand two hundred thirty-four and fifty paise only" (crore, lakh, thousand), for receipts.
pub fn rupees_in_words(paise: i64) -> String {
    const ONES: [&str; 20] = [
        "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen",
        "seventeen", "eighteen", "nineteen",
    ];
    const TENS: [&str; 10] = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
    fn below_100(n: u64) -> String {
        if n < 20 {
            ONES[n as usize].to_string()
        } else if n % 10 == 0 {
            TENS[(n / 10) as usize].to_string()
        } else {
            format!("{}-{}", TENS[(n / 10) as usize], ONES[(n % 10) as usize])
        }
    }
    fn below_1000(n: u64) -> String {
        match (n / 100, n % 100) {
            (0, r) => below_100(r),
            (h, 0) => format!("{} hundred", ONES[h as usize]),
            (h, r) => format!("{} hundred {}", ONES[h as usize], below_100(r)),
        }
    }
    fn whole(n: u64) -> String {
        if n == 0 {
            return "zero".into();
        }
        let mut parts = vec![];
        let crore = n / 10_000_000;
        if crore > 0 {
            parts.push(format!("{} crore", whole(crore)));
        }
        for (div, name) in [(100_000u64, "lakh"), (1_000, "thousand")] {
            let x = (n / div) % 100;
            if x > 0 {
                parts.push(format!("{} {name}", below_100(x)));
            }
        }
        if n % 1000 > 0 {
            parts.push(below_1000(n % 1000));
        }
        parts.join(" ")
    }
    let p = paise.unsigned_abs();
    let (r, ps) = (p / 100, p % 100);
    let mut out = format!("{}Rupees {}", if paise < 0 { "Minus " } else { "" }, whole(r));
    if ps > 0 {
        out.push_str(&format!(" and {} paise", below_100(ps)));
    }
    out + " only"
}

/// Paise → "₹1,234.50" (Indian digit grouping).
pub fn rupees(paise: i64) -> String {
    let neg = paise < 0;
    let p = paise.unsigned_abs();
    let (r, ps) = (p / 100, p % 100);
    let s = r.to_string();
    let grouped = if s.len() <= 3 {
        s
    } else {
        let (head, tail) = s.split_at(s.len() - 3);
        let mut parts = vec![];
        let mut h = head.to_string();
        while h.len() > 2 {
            parts.insert(0, h[h.len() - 2..].to_string());
            h.truncate(h.len() - 2);
        }
        if !h.is_empty() {
            parts.insert(0, h);
        }
        format!("{},{tail}", parts.join(","))
    };
    format!("{}₹{grouped}{}", if neg { "-" } else { "" }, if ps == 0 { String::new() } else { format!(".{ps:02}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_in_words_use_lakh_and_crore() {
        assert_eq!(rupees_in_words(0), "Rupees zero only");
        assert_eq!(rupees_in_words(30_000), "Rupees three hundred only");
        assert_eq!(rupees_in_words(123_450), "Rupees one thousand two hundred thirty-four and fifty paise only");
        assert_eq!(rupees_in_words(1_05_000_00), "Rupees one lakh five thousand only");
        assert_eq!(rupees_in_words(2_34_56_789_00), "Rupees two crore thirty-four lakh fifty-six thousand seven hundred eighty-nine only");
        assert_eq!(rupees_in_words(19_05), "Rupees nineteen and five paise only");
    }

    #[test]
    fn sound_alike_names_share_keys() {
        for group in [
            &["Sunita", "Suneeta", "Sunitha"][..],
            &["Mohammed", "Mohamad", "Muhammad", "Mohammad"],
            &["Lakshmi", "Laxmi", "Lakshmee"],
            &["Shankar", "Sankar"],
            &["Vijay", "Wijay", "Vijai"],
            &["Prakash", "Parkash"],
        ] {
            let k = phonetic(group[0]);
            for n in group {
                assert_eq!(phonetic(n), k, "{n} vs {}", group[0]);
            }
        }
        assert_ne!(phonetic("Sunita"), phonetic("Savita"));
        assert_ne!(phonetic("Ramesh"), phonetic("Rakesh"));
    }

    #[test]
    fn uhid_check_digit_catches_typing_mistakes() {
        let u = uhid_with_check("FAC-01-26-000123");
        assert_eq!(uhid_check(&u), Some(true));
        assert_eq!(uhid_check(&u.to_lowercase()), Some(true));
        assert_eq!(uhid_check("FAC-01-26-000132-".to_string().as_str()), None);
        let typo = u.replace("000123", "000132");
        assert_eq!(uhid_check(&typo), Some(false));
        assert_eq!(uhid_check("Sunita"), None);
    }

    #[test]
    fn pins_suggest_states() {
        assert_eq!(state_for_pin("110001"), Some("Delhi"));
        assert_eq!(state_for_pin("400001"), Some("Maharashtra"));
        assert_eq!(state_for_pin("560034"), Some("Karnataka"));
        assert_eq!(state_for_pin("682001"), Some("Kerala"));
        assert_eq!(state_for_pin("248001"), Some("Uttarakhand"));
        assert_eq!(state_for_pin("226001"), Some("Uttar Pradesh"));
        assert_eq!(state_for_pin("834001"), Some("Jharkhand"));
        assert_eq!(state_for_pin("12345"), None);
    }

    #[test]
    fn ranges_and_money() {
        assert_eq!(vital_flag("pulse", 72.0), "normal");
        assert_eq!(vital_flag("pulse", 120.0), "abnormal");
        assert_eq!(vital_flag("spo2", 85.0), "critical");
        assert_eq!(bmi(70.0, 175.0), Some(22.9));
        assert_eq!(lab_flag(6.8, Some(3.5), Some(5.1), Some(2.5), Some(6.5)), "critical_high");
        assert_eq!(lab_flag(3.0, Some(3.5), Some(5.1), Some(2.5), Some(6.5)), "low");
        assert_eq!(rupees(123456789), "₹12,34,567.89");
        assert_eq!(rupees(30000), "₹300");
        assert_eq!(rupees(-5050), "-₹50.50");
    }
}
