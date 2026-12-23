//! The conversation that draws a canvas. A canvas belongs to nobody: this is
//! only who hears the notes now.

use super::model::Agent;
use super::{Canvas, What};
use crate::error::{Res, codes, refuse};

/// Conversations it was taken from that are remembered.
const FORMER: usize = 20;

impl Canvas<'_> {
    /// Ties a conversation to the notes. The one before it draws no more here.
    pub fn tie(&mut self, agent: Agent) {
        let before = self.file.agent.replace(agent.clone());
        if let Some(before) = before
            && before.session_id != agent.session_id
        {
            self.file.former.retain(|id| *id != before.session_id);
            self.file.former.push(before.session_id);
            let many = self.file.former.len().saturating_sub(FORMER);
            self.file.former.drain(..many);
        }
        self.file.former.retain(|id| *id != agent.session_id);
        self.changed(What::Agent);
    }

    /// Whether this conversation may change the screens. One the canvas was
    /// taken from may not: it would draw over the one that has it now.
    pub fn may_draw(&self, session_id: Option<&str>) -> Res<()> {
        let Some(id) = session_id.filter(|id| self.file.former.iter().any(|past| past == id))
        else {
            return Ok(());
        };
        let now = self
            .file
            .agent
            .as_ref()
            .filter(|agent| agent.session_id != id);
        let who = now.and_then(|agent| agent.title.as_deref());
        Err(refuse(
            codes::NOT_YOURS,
            match who {
                Some(title) => format!("this canvas was given to another agent: \"{title}\""),
                None => "this canvas was given to another agent".to_string(),
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    #[test]
    fn one_the_canvas_was_taken_from_draws_no_more() {
        let box_ = canvas();
        let agent = |id: &str| Agent {
            session_id: id.into(),
            title: Some(format!("Chat {id}")),
            ..Agent::default()
        };
        let may = |id: Option<&str>| box_.with(|canvas| canvas.may_draw(id));
        assert!(may(Some("a")).is_ok(), "nobody has it");
        for id in ["a", "b"] {
            box_.with(|canvas| {
                canvas.tie(agent(id));
                Ok(())
            })
            .unwrap();
        }
        let refused = may(Some("a")).unwrap_err();
        assert_eq!(refused.code, codes::NOT_YOURS);
        assert!(refused.message.contains("Chat b"), "{refused}");
        for id in [Some("b"), Some("c"), None] {
            assert!(may(id).is_ok(), "{id:?}");
        }
        // Given back.
        box_.with(|canvas| {
            canvas.tie(agent("a"));
            Ok(())
        })
        .unwrap();
        assert!(may(Some("a")).is_ok());
        assert!(may(Some("b")).is_err());
    }
}
