//! The command line (`terminal.md` 1, `services.md` 5.1-5.2): `--bufsize=` extraction, mode
//! selection and the split of command-mode arguments into commands.

/// The default buffer size in frames.
pub const DEFAULT_BUFSIZE: u32 = 64;

/// What the arguments ask for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    /// `--render`: the arguments after the flag.
    Render(Vec<String>),
    /// `--bench`: the arguments after the flag.
    Bench(Vec<String>),
    /// Command mode with its commands.
    Command(Vec<String>),
    /// No arguments left: the TUI.
    Tui,
}

/// The arguments after `--bufsize=` extraction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Args {
    pub bufsize: u32,
    /// `Failed to parse: <reason>` lines for stderr.
    pub errors: Vec<String>,
    pub mode: Mode,
}

/// Take every `--bufsize=<frames>` argument out (`terminal.md` 1 step 1): the value is trimmed
/// and parsed as an unsigned 32-bit decimal (a leading `+` accepted); the last one that parses
/// wins; one that does not is reported and ignored.
pub fn take_bufsize(args: &[String]) -> (u32, Vec<String>, Vec<String>) {
    let mut size = DEFAULT_BUFSIZE;
    let mut errors = Vec::new();
    let mut rest = Vec::new();
    for a in args {
        match a.strip_prefix("--bufsize=") {
            Some(v) => match v.trim().parse::<u32>() {
                Ok(n) => size = n,
                Err(e) => errors.push(format!("Failed to parse: {}", e)),
            },
            None => rest.push(a.clone()),
        }
    }
    (size, rest, errors)
}

/// Split command-mode arguments into commands on arguments that are exactly `--`
/// (`services.md` 5.2): consecutive other arguments are joined with single spaces; empty groups
/// produce no command.
pub fn split_commands(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for a in args {
        if a == "--" {
            if !cur.is_empty() {
                out.push(cur.join(" "));
                cur.clear();
            }
        } else {
            cur.push(a);
        }
    }
    if !cur.is_empty() {
        out.push(cur.join(" "));
    }
    out
}

/// Process the arguments (without the program name) in the order of `terminal.md` 1.
pub fn parse(args: &[String]) -> Args {
    let (bufsize, rest, errors) = take_bufsize(args);
    let mode = match rest.first().map(String::as_str) {
        Some("--render") => Mode::Render(rest[1..].to_vec()),
        Some("--bench") => Mode::Bench(rest[1..].to_vec()),
        Some(_) => Mode::Command(split_commands(&rest)),
        None => Mode::Tui,
    };
    Args { bufsize, errors, mode }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn terminal_t22_command_split() {
        assert_eq!(split_commands(&v(&["d", "bayati", "4444", "--", "--", "m", "--"])), v(&["d bayati 4444", "m"]));
        assert_eq!(split_commands(&v(&["--foo", "x"])), v(&["--foo x"]));
    }

    #[test]
    fn services_t47_command_split() {
        assert_eq!(split_commands(&v(&["load", "bayati.mq", "--", "m2"])), v(&["load bayati.mq", "m2"]));
        assert_eq!(split_commands(&v(&["--", "--", "x", "--"])), v(&["x"]));
        assert_eq!(split_commands(&v(&["d rast 4; bpm 90"])), v(&["d rast 4; bpm 90"]));
    }

    #[test]
    fn terminal_t23_bufsize() {
        let a = parse(&v(&["--bufsize=abc"]));
        assert_eq!(a.bufsize, 64);
        assert_eq!(a.errors, v(&["Failed to parse: invalid digit found in string"]));
        assert_eq!(a.mode, Mode::Tui);
        assert_eq!(parse(&v(&["--bufsize= 128 "])).bufsize, 128);
        assert_eq!(parse(&v(&["--bufsize=+256"])).bufsize, 256);
        assert_eq!(parse(&v(&["--bufsize=-1"])).errors, v(&["Failed to parse: invalid digit found in string"]));
        assert_eq!(parse(&v(&["--bufsize="])).errors, v(&["Failed to parse: cannot parse integer from empty string"]));
        assert_eq!(
            parse(&v(&["--bufsize=4294967296"])).errors,
            v(&["Failed to parse: number too large to fit in target type"])
        );
        let a = parse(&v(&["--bufsize=32", "--bufsize=128", "x", "--bufsize=1"]));
        assert_eq!(a.bufsize, 1);
        assert_eq!(a.mode, Mode::Command(v(&["x"])));
        let a = parse(&v(&["--bufsize", "128"]));
        assert_eq!(a.mode, Mode::Command(v(&["--bufsize 128"])));
        assert_eq!(parse(&v(&["x", "--render"])).mode, Mode::Command(v(&["x --render"])));
        assert_eq!(parse(&v(&["--bufsize=8", "--render", "s.mq"])).mode, Mode::Render(v(&["s.mq"])));
        assert_eq!(parse(&v(&["--bench"])).mode, Mode::Bench(vec![]));
    }
}
