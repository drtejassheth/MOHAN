//! Rules for passwords and for the short code a hospital picks when it is set up.

pub const PASSWORD_MIN: usize = 8;
pub const PASSWORD_MAX: usize = 128;

/// Passwords that are guessed first. The development password is public (it is in the source code).
const EASY: &[&str] = &[
    "password", "password1", "password123", "passw0rd", "12345678", "123456789", "1234567890", "87654321", "qwerty123", "qwertyuiop", "admin123", "admin1234",
    "administrator", "hospital", "hospital1", "hospital123", "welcome1", "welcome123", "iloveyou", "abc12345", "abcd1234", "a1b2c3d4", "mohan123", "mohan1234",
    "letmein123", "doctor123", "nurse123", "india123", "mohan-dev-only-2026",
];

/// What is wrong with a new password; empty when it may be used.
pub fn password_problems(password: &str, username: &str) -> Vec<String> {
    let mut out = vec![];
    let n = password.chars().count();
    if n < PASSWORD_MIN {
        out.push(format!("Use at least {PASSWORD_MIN} characters"));
    }
    if n > PASSWORD_MAX {
        out.push(format!("Use at most {PASSWORD_MAX} characters"));
    }
    if !password.chars().any(|c| c.is_alphabetic()) {
        out.push("Include at least one letter".into());
    }
    if !password.chars().any(|c| c.is_ascii_digit()) {
        out.push("Include at least one number".into());
    }
    let low = password.to_lowercase();
    let user = username.trim().to_lowercase();
    if user.chars().count() >= 3 && low.contains(&user) {
        out.push("Do not use the username in the password".into());
    }
    let mut chars = password.chars();
    let same = chars.next().is_some_and(|first| chars.all(|c| c == first));
    if EASY.contains(&low.as_str()) || (n > 0 && same) {
        out.push("This password is too easy to guess".into());
    }
    out
}

/// A hospital's short code: 2 to 8 capital letters and digits, starting with a letter. It begins every patient number.
pub fn short_code_ok(code: &str) -> bool {
    let b = code.as_bytes();
    (2..=8).contains(&b.len()) && b[0].is_ascii_uppercase() && b.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// A short code offered from the hospital's name: the first letters of its words ("Shree Krishna Hospital" → "SKH").
pub fn suggest_short_code(name: &str) -> String {
    let words: Vec<String> = name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| w.chars().next().is_some_and(|c| c.is_ascii_alphabetic())).map(|w| w.to_ascii_uppercase()).collect();
    let mut code: String = words.iter().filter_map(|w| w.chars().next()).take(6).collect();
    if code.len() < 2 {
        code = words.first().map(|w| w.chars().take(4).collect()).unwrap_or_default();
    }
    if code.len() < 2 { "HOSP".into() } else { code }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_must_be_long_mixed_and_not_guessable() {
        assert!(password_problems("Mango-Tree-47", "asha").is_empty());
        assert!(password_problems("short1", "asha").iter().any(|p| p.contains("at least 8")));
        assert!(password_problems("onlyletters", "asha").iter().any(|p| p.contains("number")));
        assert!(password_problems("1234567890", "asha").iter().any(|p| p.contains("letter")));
        assert!(password_problems("Password123", "asha").iter().any(|p| p.contains("easy")));
        assert!(password_problems("mohan-dev-only-2026", "asha").iter().any(|p| p.contains("easy")));
        assert!(password_problems("asha.patel2026", "asha.patel").iter().any(|p| p.contains("username")));
        assert!(password_problems("", "asha").len() >= 3);
    }

    #[test]
    fn short_codes() {
        assert!(short_code_ok("SKH") && short_code_ok("A1") && short_code_ok("CITYCARE"));
        assert!(!short_code_ok("s") && !short_code_ok("skh") && !short_code_ok("1AB") && !short_code_ok("TOOLONGCODE") && !short_code_ok("AB-1"));
        assert_eq!(suggest_short_code("Shree Krishna Hospital"), "SKH");
        assert_eq!(suggest_short_code("Lifeline"), "LIFE");
        assert_eq!(suggest_short_code("24x7 care"), "CARE");
        assert_eq!(suggest_short_code(""), "HOSP");
        assert!(short_code_ok(&suggest_short_code("Dr. A. B. Mehta Memorial Multispeciality Hospital and Research Centre")));
    }
}
