//! The voices of the computer's own speech command: `say -v ?` on macOS,
//! `espeak-ng --voices` elsewhere.

use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use crate::tts::{HostCommand, HostKind};

const LIST_TIMEOUT: Duration = Duration::from_secs(5);

/// One voice, as `tts.voice` names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostVoice {
    pub id: String,
    pub name: String,
    pub language: String,
    pub gender: Option<&'static str>,
}

/// Every voice of `command`; none when it does not tell.
pub async fn list(command: &HostCommand) -> Vec<HostVoice> {
    let args: &[&str] = match command.kind {
        HostKind::Say => &["-v", "?"],
        HostKind::Espeak => &["--voices"],
    };
    let output = Command::new(command.program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(LIST_TIMEOUT, output).await {
        Ok(Ok(output)) => parse(command.kind, &String::from_utf8_lossy(&output.stdout)),
        _ => {
            tracing::warn!(
                program = command.program,
                "the computer's voices could not be listed"
            );
            Vec::new()
        }
    }
}

fn parse(kind: HostKind, output: &str) -> Vec<HostVoice> {
    let mut voices: Vec<HostVoice> = output
        .lines()
        .filter_map(|line| match kind {
            HostKind::Say => say(line),
            HostKind::Espeak => espeak(line),
        })
        .collect();
    let mut seen = std::collections::HashSet::new();
    voices.retain(|voice| seen.insert(voice.id.clone()));
    voices
}

/// `Eddy (German (Germany)) de_DE    # Hallo! Ich heiße Eddy.`
fn say(line: &str) -> Option<HostVoice> {
    let (voice, _) = line.split_once('#')?;
    let (name, locale) = voice.trim_end().rsplit_once(char::is_whitespace)?;
    let name = name.trim();
    (!name.is_empty() && !locale.is_empty()).then(|| HostVoice {
        id: name.to_string(),
        name: name.to_string(),
        language: locale.replace('_', "-"),
        gender: None,
    })
}

/// ` 5  en-gb  --/M  English_(Great_Britain) gmw/en  (en 2)`, under a line of
/// titles. The language picks the voice, as in `espeak-ng -v en-gb`.
fn espeak(line: &str) -> Option<HostVoice> {
    let mut columns = line.split_whitespace();
    columns.next()?.parse::<u32>().ok()?;
    let language = columns.next()?;
    let gender = match columns.next()?.rsplit('/').next()? {
        "M" => Some("male"),
        "F" => Some("female"),
        _ => None,
    };
    Some(HostVoice {
        id: language.to_string(),
        name: columns.next()?.replace('_', " "),
        language: language.to_string(),
        gender,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_voices_of_a_mac_have_names_with_spaces() {
        let voices = parse(
            HostKind::Say,
            "Albert              en_US    # Hello! My name is Albert.\n\
             Eddy (German (Germany)) de_DE    # Hallo! Ich heiße Eddy.\n\
             Luciana             pt_BR    # Olá! Meu nome é Luciana.\n\
             \n",
        );
        let brief: Vec<_> = voices
            .iter()
            .map(|voice| (voice.id.as_str(), voice.language.as_str()))
            .collect();
        assert_eq!(
            brief,
            [
                ("Albert", "en-US"),
                ("Eddy (German (Germany))", "de-DE"),
                ("Luciana", "pt-BR")
            ]
        );
    }

    #[test]
    fn a_voice_of_espeak_is_picked_by_its_language() {
        let voices = parse(
            HostKind::Espeak,
            "Pty Language       Age/Gender VoiceName          File                 Other Languages\n \
             5  af              --/M      Afrikaans          gmw/af               \n \
             2  en-gb           --/M      English_(Great_Britain) gmw/en               (en 2)\n \
             5  pt-br           --/F      Portuguese_(Brazil) roa/pt-BR            (pt 5)\n \
             7  pt-br           --/M      Portuguese_(Brazil) roa/other            \n",
        );
        assert_eq!(voices.len(), 3, "one of each language");
        assert_eq!(
            voices[2],
            HostVoice {
                id: "pt-br".into(),
                name: "Portuguese (Brazil)".into(),
                language: "pt-br".into(),
                gender: Some("female"),
            }
        );
    }
}
