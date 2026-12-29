use crate::Error;

// Git ref names are case-sensitive. Normalize only the namespace, and keep the
// short name so it can also be used in GitHub's JSON and query parameters.
fn short_ref<'a>(value: &'a str, prefix: &str) -> Result<&'a str, Error> {
    let name = value.strip_prefix(prefix).unwrap_or(value);
    if value.starts_with("refs/") && !value.starts_with(prefix)
        || name == "@"
        || name.ends_with('.')
        || name.contains("..")
        || name.contains("@{")
        || name
            .bytes()
            .any(|b| b <= b' ' || b == 127 || b"~^:?*[\\".contains(&b))
        || name
            .split('/')
            .any(|p| p.is_empty() || p.starts_with('.') || p.ends_with(".lock"))
    {
        return Err(Error::Invalid("Invalid Git ref name"));
    }
    Ok(name)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Branch(String);
impl Branch {
    pub fn new(value: &str) -> Result<Self, Error> {
        Ok(Self(short_ref(value, "refs/heads/")?.to_owned()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag(String);
impl Tag {
    pub fn new(value: &str) -> Result<Self, Error> {
        Ok(Self(short_ref(value, "refs/tags/")?.to_owned()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
