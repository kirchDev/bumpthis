//! Pull-request markers available from a commit message alone.

pub fn pr_number(text: &str) -> Option<u64> {
    text.bytes().all(|b| b.is_ascii_digit()).then_some(())?;
    text.parse().ok().filter(|n| *n > 0)
}

pub fn squash_suffix(subject: &str) -> Option<(&str, u64)> {
    let (title, number) = subject.strip_suffix(')')?.rsplit_once(" (#")?;
    Some((title, pr_number(number)?))
}

pub fn pull_request_trailer(message: &str) -> Option<u64> {
    let (_, block) = message.trim_end().rsplit_once("\n\n")?;
    let mut number = None;
    for line in block.lines() {
        let (key, value) = line.split_once(':')?;
        if key.eq_ignore_ascii_case("Pull-Request") {
            let value = pr_number(value.trim().strip_prefix('#')?)?;
            if number.is_some_and(|n| n != value) {
                return None;
            }
            number = Some(value);
        }
    }
    number
}
