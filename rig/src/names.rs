//! Finding things by parts of their names.

/// Fits a name to a pattern in which `?` stands for one character and `*` for any number of them, and returns what
/// those stood for. Without a pattern this is the whole name.
pub fn captured(name: &str, pattern: Option<&str>) -> Option<String> {
    let Some(pattern) = pattern else {
        return Some(name.to_owned());
    };
    let mut found = Vec::new();
    fits(name.as_bytes(), pattern.as_bytes(), &mut found)
        .then(|| String::from_utf8_lossy(&found).into_owned())
}

fn fits(mut name: &[u8], mut pattern: &[u8], found: &mut Vec<u8>) -> bool {
    loop {
        match pattern {
            [] => return name.is_empty(),
            [b'?', rest @ ..] => {
                if let [first, others @ ..] = name {
                    found.push(*first);
                    name = others;
                }
                pattern = rest;
            }
            [b'*', rest @ ..] => {
                pattern = rest;
                let special = |c: &u8| matches!(c, b'*' | b'?' | b';');
                let literal = &rest[..rest.iter().position(special).unwrap_or(rest.len())];
                if literal.is_empty() {
                    found.extend(name);
                    return true;
                }
                while let [first, others @ ..] = name {
                    let before = found.len();
                    if name.starts_with(literal) && fits(name, pattern, found) {
                        return true;
                    }
                    found.truncate(before);
                    found.push(*first);
                    name = others;
                }
            }
            [wanted, rest @ ..] => match name {
                [first, others @ ..] if first.eq_ignore_ascii_case(wanted) => {
                    (name, pattern) = (others, rest);
                }
                _ => return false,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::captured;

    #[test]
    fn captures_what_differs() {
        let captured = |name, pattern| captured(name, Some(pattern));
        assert_eq!(captured("Bip01 Head", "bip01 *").as_deref(), Some("Head"));
        assert_eq!(captured("left_arm_2", "*_arm_?").as_deref(), Some("left2"));
        assert_eq!(captured("a.b.c", "*.c").as_deref(), Some("a.b"));
        assert_eq!(captured("arm", "leg"), None);
        assert_eq!(captured("arm", "*leg"), None);
    }
}
