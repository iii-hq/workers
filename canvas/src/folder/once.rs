//! A request that says which one it is, made again because its answer was
//! lost: it gets that answer, and nothing is done twice. It is written with
//! what the request changed, so that it holds after a restart too.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Canvas;
use super::objects::sha256;
use crate::error::{Res, bad};

/// For how long, in milliseconds.
const KEPT: i64 = 24 * 60 * 60 * 1_000;
/// And how many. They are in `canvas.json`, which is written at every change:
/// what is remembered of each is short.
const MOST: usize = 2_000;
const LONGEST: usize = 64;

/// A request that says which one it is, and what it asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub id: String,
    /// A digest of what it asks. The same id with other words is no repetition.
    asked: String,
}

impl Request {
    /// `None` when the caller gave it no id.
    pub fn of(id: Option<String>, asks: &impl Serialize) -> Res<Option<Self>> {
        let Some(id) = id else { return Ok(None) };
        if id.is_empty() || id.chars().count() > LONGEST {
            return Err(bad(format!(
                "`request_id` has from 1 to {LONGEST} letters: make a new one for each thing you ask, and say it again \
                 only to try again"
            )));
        }
        let asked = serde_json::to_vec(asks).map_err(|error| bad(error.to_string()))?;
        let asked = sha256(&asked)[..16].to_string();
        Ok(Some(Self { id, asked }))
    }
}

/// What was answered to a request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Answered {
    pub request: String,
    /// The function that was asked.
    pub of: String,
    pub at: i64,
    /// What it asked, see [`Request`]. Missing in what older versions wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked: Option<String>,
    pub answer: Value,
}

impl Canvas<'_> {
    /// What this request was answered, if it was made before. Refused when its
    /// id was another one's: that answer would be no answer to this.
    pub fn answered<T: DeserializeOwned>(
        &self,
        of: &str,
        request: Option<&Request>,
    ) -> Res<Option<T>> {
        let Some(request) = request else {
            return Ok(None);
        };
        let fresh = |known: &&Answered| self.now - known.at < KEPT;
        let mut known = self.file.answered.iter().filter(fresh);
        let Some(known) = known.find(|known| known.request == request.id && known.of == of) else {
            return Ok(None);
        };
        if known
            .asked
            .as_ref()
            .is_some_and(|asked| *asked != request.asked)
        {
            return Err(bad(format!(
                "the `request_id` {:?} was used for something else, and nothing was done now: make a new one for each \
                 thing you ask, and say it again only to try the very same thing again",
                request.id
            )));
        }
        Ok(serde_json::from_value(known.answer.clone()).ok())
    }

    /// Remembers what a request was answered.
    pub fn remember<T: Serialize>(&mut self, of: &str, request: Option<&Request>, answer: &T) {
        let (Some(request), Ok(answer)) = (request, serde_json::to_value(answer)) else {
            return;
        };
        let now = self.now;
        let known = &mut self.file.answered;
        known.retain(|known| {
            now - known.at < KEPT && (&known.request, known.of.as_str()) != (&request.id, of)
        });
        let many = (known.len() + 1).saturating_sub(MOST);
        known.drain(..many);
        known.push(Answered {
            request: request.id.clone(),
            of: of.to_string(),
            at: now,
            asked: Some(request.asked.clone()),
            answer,
        });
        self.touched();
    }

    /// Does what a request asks, unless it was done: then it is only answered.
    pub fn once<T: Serialize + DeserializeOwned>(
        &mut self,
        of: &str,
        request: Option<&Request>,
        work: impl FnOnce(&mut Self) -> Res<T>,
    ) -> Res<T> {
        if let Some(answer) = self.answered(of, request)? {
            return Ok(answer);
        }
        let answer = work(self)?;
        self.remember(of, request, &answer);
        Ok(answer)
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    fn asks(id: &str, what: &str) -> Request {
        Request::of(Some(id.to_string()), &what).unwrap().unwrap()
    }

    #[test]
    fn a_request_made_again_is_done_once() {
        let box_ = canvas();
        let ask = |box_: &Box_, of: &str, request: Option<&str>| -> String {
            let request = request.map(|id| asks(id, "x"));
            let work = |canvas: &mut Canvas| {
                canvas.file.tags.push("x".to_string());
                canvas.changed(super::super::What::Canvas);
                Ok(format!("tag {}", canvas.file.tags.len()))
            };
            box_.with(|canvas| canvas.once(of, request.as_ref(), work))
                .unwrap()
        };
        assert_eq!(ask(&box_, "add", Some("r-1")), "tag 1");
        assert_eq!(ask(&box_, "add", Some("r-1")), "tag 1");
        assert_eq!(ask(&box_, "send", Some("r-1")), "tag 2", "another function");
        assert_eq!(ask(&box_, "add", Some("r-2")), "tag 3");
        assert_eq!(ask(&box_, "add", None), "tag 4");
        assert_eq!(ask(&box_, "add", None), "tag 5");
        let box_ = box_.again();
        assert_eq!(ask(&box_, "add", Some("r-1")), "tag 1", "after a restart");
        box_.store.pass(KEPT);
        assert_eq!(ask(&box_, "add", Some("r-1")), "tag 6", "a day later");
    }

    #[test]
    fn what_was_refused_is_tried_again() {
        let box_ = canvas();
        let (first, other) = (asks("r", "x"), asks("r", "y"));
        let refused: Res<u32> =
            box_.with(|canvas| canvas.once("add", Some(&first), |_| Err(bad("no"))));
        assert!(refused.is_err());
        // Nothing was done with it: the id is as good as new.
        let done = box_.with(|canvas| canvas.once("add", Some(&other), |_| Ok(7)));
        assert_eq!(done, Ok(7));
    }

    #[test]
    fn an_id_used_for_something_else_is_refused() {
        let box_ = canvas();
        let ask = |what: &str, answer: u32| {
            box_.with(|canvas| canvas.once("add", Some(&asks("r", what)), |_| Ok(answer)))
        };
        assert_eq!(ask("Larger", 1), Ok(1));
        let refused = ask("Smaller", 2).unwrap_err();
        assert_eq!(refused.code, crate::error::codes::BAD_REQUEST);
        assert!(
            refused
                .message
                .contains("\"r\" was used for something else")
        );
        assert_eq!(ask("Larger", 3), Ok(1), "the first one is as it was");
        // What an older version wrote doesn't say what was asked.
        box_.with(|canvas| {
            canvas.file.answered[0].asked = None;
            canvas.touched();
            Ok(())
        })
        .unwrap();
        assert_eq!(ask("Smaller", 4), Ok(1));
    }

    #[test]
    fn the_last_ones_are_kept_and_an_id_has_an_end() {
        let box_ = canvas();
        box_.with(|canvas| {
            for n in 0..MOST + 5 {
                canvas.remember("add", Some(&asks(&n.to_string(), "x")), &n);
            }
            assert_eq!(canvas.file.answered.len(), MOST);
            let answered = |id: &str| canvas.answered::<usize>("add", Some(&asks(id, "x")));
            assert_eq!(answered("4"), Ok(None));
            assert_eq!(answered("5"), Ok(Some(5)));
            Ok(())
        })
        .unwrap();
        let of = |id: Option<String>| Request::of(id, &"x");
        assert!(of(Some("é".repeat(LONGEST))).is_ok());
        assert!(of(Some("é".repeat(LONGEST + 1))).is_err());
        assert!(of(Some(String::new())).is_err());
        assert_eq!(of(None), Ok(None));
    }
}
