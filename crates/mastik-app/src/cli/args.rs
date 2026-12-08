//! A cursor over a subcommand's arguments, so the refusals the parsers share are
//! worded in one place.

/// A subcommand's arguments, read left to right, with the usage every refusal
/// ends with.
pub(super) struct Args<'a> {
    args: &'a [String],
    at: usize,
    usage: &'a str,
}

impl<'a> Args<'a> {
    pub(super) fn new(args: &'a [String], usage: &'a str) -> Self {
        Self { args, at: 0, usage }
    }

    /// The next argument, `None` past the last.
    pub(super) fn next(&mut self) -> Option<&'a str> {
        let arg = self.args.get(self.at)?;
        self.at += 1;
        Some(arg)
    }

    /// The value `flag` takes, the argument after it; refused when there is none
    /// or it is an option, so `-o --png` never writes a file called `--png`.
    pub(super) fn value(&mut self, flag: &str) -> Result<String, String> {
        let value = self
            .args
            .get(self.at)
            .filter(|v| !v.starts_with('-'))
            .ok_or_else(|| format!("{flag} wants a value\n{}", self.usage))?;
        self.at += 1;
        Ok(value.clone())
    }

    /// The value `flag` takes, as a whole number.
    pub(super) fn number<T: std::str::FromStr>(&mut self, flag: &str) -> Result<T, String> {
        self.value(flag)?
            .parse()
            .map_err(|_| format!("{flag} wants a whole number\n{}", self.usage))
    }

    /// The refusal of an option the command does not take.
    pub(super) fn unknown(&self, option: &str) -> String {
        format!("unknown option {option}\n{}", self.usage)
    }
}
