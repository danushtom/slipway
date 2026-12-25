//! Keeps secrets out of logs.

/// Pieces shorter than this would blot out half the log without protecting anything.
const SHORTEST: usize = 4;

pub struct Mask(Vec<String>);

impl Mask {
    pub fn new<'a>(secrets: impl Iterator<Item = &'a String>) -> Self {
        // Logs are masked line by line, so a secret of several lines counts line by line.
        let mut parts: Vec<String> = secrets
            .flat_map(|secret| secret.lines())
            .map(|line| line.trim().to_owned())
            .filter(|line| line.len() >= SHORTEST)
            .collect();
        // The longest first, or the rest of a longer one would stay visible.
        parts.sort_by_key(|part| std::cmp::Reverse(part.len()));
        Self(parts)
    }

    pub fn hide(&self, line: &str) -> String {
        self.0
            .iter()
            .fold(line.to_owned(), |line, part| line.replace(part, "***"))
    }
}

#[cfg(test)]
mod tests {
    use super::Mask;

    #[test]
    fn secrets_are_hidden() {
        let secrets = [
            "hunter2".to_owned(),
            "hunter2-long".into(),
            "ab".into(),
            "-----KEY\nMIIabc\n".into(),
        ];
        let mask = Mask::new(secrets.iter());
        assert_eq!(mask.hide("x=hunter2-long hunter2"), "x=*** ***");
        assert_eq!(mask.hide("MIIabc"), "***");
        assert_eq!(mask.hide("absolutely"), "absolutely");
    }
}
