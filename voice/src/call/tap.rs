//! The one sentence a call says by itself: something waits for the person, an
//! approval or a question, on a phone or at a computer.

use crate::language_choice::primary;

/// It in the language of `tag`, `None` where nobody wrote it yet: the state
/// says it too, and a sentence in another language would not help.
pub fn sentence(tag: &str) -> Option<&'static str> {
    Some(match primary(tag).as_str() {
        "en" => "This one needs your answer on the screen.",
        "pt" if tag.eq_ignore_ascii_case("pt-PT") => "Esta precisa da sua resposta no ecrã.",
        "pt" => "Esta precisa da sua resposta na tela.",
        "es" => "Esta necesita tu respuesta en la pantalla.",
        "fr" => "Celle-ci demande votre réponse à l'écran.",
        "de" => "Das hier braucht deine Antwort auf dem Bildschirm.",
        "it" => "Questa richiede la tua risposta sullo schermo.",
        "nl" => "Hiervoor is je antwoord op het scherm nodig.",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_said_in_the_calls_language_or_not_at_all() {
        assert_eq!(sentence("en-US"), sentence("en"));
        assert_eq!(
            sentence("en"),
            Some("This one needs your answer on the screen.")
        );
        assert_eq!(
            sentence("pt-BR"),
            Some("Esta precisa da sua resposta na tela.")
        );
        assert_ne!(sentence("pt-PT"), sentence("pt"));
        assert_eq!(sentence("ja"), None);
    }
}
