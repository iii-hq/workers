//! The one sentence a call says by itself: something waits for a tap.

use crate::language_choice::primary;

/// It in the language of `tag`, `None` where nobody wrote it yet: the state
/// says it too, and a sentence in another language would not help.
pub fn sentence(tag: &str) -> Option<&'static str> {
    Some(match primary(tag).as_str() {
        "en" => "This one needs a tap on the screen.",
        "pt" if tag.eq_ignore_ascii_case("pt-PT") => "Esta precisa de um toque no ecrã.",
        "pt" => "Esta precisa de um toque na tela.",
        "es" => "Esta necesita un toque en la pantalla.",
        "fr" => "Celle-ci demande un appui sur l'écran.",
        "de" => "Dafür musst du auf den Bildschirm tippen.",
        "it" => "Questa richiede un tocco sullo schermo.",
        "nl" => "Hiervoor moet je op het scherm tikken.",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_said_in_the_calls_language_or_not_at_all() {
        assert_eq!(sentence("en-US"), sentence("en"));
        assert_eq!(sentence("en"), Some("This one needs a tap on the screen."));
        assert_eq!(sentence("pt-BR"), Some("Esta precisa de um toque na tela."));
        assert_ne!(sentence("pt-PT"), sentence("pt"));
        assert_eq!(sentence("ja"), None);
    }
}
