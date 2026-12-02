//! The language reference (`commands.md` Appendix A, its only copy): shown at the end of the
//! help overlay (`terminal.md` 3.8) and part of the LLM system prompt (`services.md` 3.4).
//! The text is the appendix verbatim; the final line ends with a newline.

/// `commands.md` Appendix A, exactly.
pub const LANGUAGE_REFERENCE: &str = include_str!("language_reference.txt");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appendix_a_shape() {
        assert!(LANGUAGE_REFERENCE.starts_with("maqam-live command language reference\n\nCore rule: use only this command language; do not invent English aliases.\n\nPatterns:\n"));
        assert!(LANGUAGE_REFERENCE.ends_with("set the audio device to that rate if the model sounds wrong\n"));
        assert_eq!(LANGUAGE_REFERENCE.lines().count(), 74);
        assert!(LANGUAGE_REFERENCE.contains("  - `gain` (aliases: drive): input gain before the NAM model; range 0..100; typical 0.5..2;"));
    }

    #[test]
    fn appendix_a_matches_the_document() {
        let doc = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../spec/behavior/commands.md")).unwrap();
        let start = doc.find("## Appendix A. Language reference").unwrap();
        let rest = &doc[start..];
        let open = rest.find("```\n").unwrap() + 4;
        let close = rest[open..].find("\n```").unwrap();
        assert_eq!(&rest[open..open + close + 1], LANGUAGE_REFERENCE);
    }
}
