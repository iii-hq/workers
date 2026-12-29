//! The name the program connects under, as `wire/FORMAT.md` has it in "Where
//! it goes".

const PROGRAM: &str = "copy-sign-ins:";
const DIGITS: usize = 8;

/// Whether a connection has the name of the program: the whole pattern, not
/// just its beginning. It is no proof of who it is.
#[must_use]
pub fn is_program_name(name: &str) -> bool {
    name.strip_prefix(PROGRAM).is_some_and(|end| {
        end.len() == DIGITS && end.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// A new one for each start. `None` without random numbers.
#[cfg(feature = "program")]
pub(crate) fn new_program_name() -> Option<String> {
    let mut end = [0u8; DIGITS / 2];
    getrandom::fill(&mut end).ok()?;
    Some(format!("{PROGRAM}{:08x}", u32::from_be_bytes(end)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_whole_pattern_is_the_name_of_the_program() {
        assert!(is_program_name("copy-sign-ins:0a1b2c3d"));
        for other in [
            "copy-sign-ins",
            "copy-sign-ins:",
            "copy-sign-ins:0a1b2c3",
            "copy-sign-ins:0a1b2c3d4",
            "copy-sign-ins:0A1B2C3D",
            "copy-sign-ins:0a1b2c3g",
            "copy-sign-ins:0a1b2c3d ",
            "x:copy-sign-ins:0a1b2c3d",
            "browser:0a1b2c3d",
            "",
        ] {
            assert!(!is_program_name(other), "{other:?}");
        }
    }

    #[test]
    fn the_format_has_the_same_pattern() {
        let format = include_str!("../wire/FORMAT.md");
        let pattern = format!("`^{PROGRAM}[0-9a-f]{{{DIGITS}}}$`");
        assert!(format.contains(&pattern), "{pattern}");
        let example = format.split('`').find(|s| s.starts_with(PROGRAM)).unwrap();
        assert!(is_program_name(example), "{example}");
    }

    #[cfg(feature = "program")]
    #[test]
    fn each_start_has_a_name_of_its_own() {
        let names = [new_program_name().unwrap(), new_program_name().unwrap()];
        assert!(names.iter().all(|name| is_program_name(name)));
        assert_ne!(names[0], names[1]);
    }
}
