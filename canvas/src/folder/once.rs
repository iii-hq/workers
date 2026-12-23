//! A request that says which one it is, made again because its answer was
//! lost: it gets that answer, and nothing is done twice. It is written with
//! what the request changed, so that it holds after a restart too.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Canvas;
use crate::error::{Res, bad};

/// For how long, in milliseconds.
const KEPT: i64 = 24 * 60 * 60 * 1_000;
/// And how many: they are in `canvas.json`, which is written at every change.
const MOST: usize = 200;
const LONGEST: usize = 64;

/// What was answered to a request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Answered {
    pub request: String,
    /// The function that was asked.
    pub of: String,
    pub at: i64,
    pub answer: Value,
}

/// The id a caller gave to a request.
pub fn request(id: Option<String>) -> Res<Option<String>> {
    match &id {
        Some(id) if id.is_empty() || id.chars().count() > LONGEST => Err(bad(format!(
            "`request_id` has from 1 to {LONGEST} letters: make a new one for each thing you ask, and say it again only \
             to try again"
        ))),
        _ => Ok(id),
    }
}

impl Canvas<'_> {
    /// What this request was answered, if it was made before.
    pub fn answered<T: DeserializeOwned>(&self, of: &str, request: Option<&str>) -> Option<T> {
        let request = request?;
        let fresh = |known: &&Answered| self.now - known.at < KEPT;
        let mut known = self.file.answered.iter().filter(fresh);
        let known = known.find(|known| known.request == request && known.of == of)?;
        serde_json::from_value(known.answer.clone()).ok()
    }

    /// Remembers what a request was answered.
    pub fn remember<T: Serialize>(&mut self, of: &str, request: Option<&str>, answer: &T) {
        let (Some(request), Ok(answer)) = (request, serde_json::to_value(answer)) else {
            return;
        };
        let now = self.now;
        let known = &mut self.file.answered;
        known.retain(|known| {
            now - known.at < KEPT && (known.request.as_str(), known.of.as_str()) != (request, of)
        });
        let many = (known.len() + 1).saturating_sub(MOST);
        known.drain(..many);
        known.push(Answered {
            request: request.to_string(),
            of: of.to_string(),
            at: now,
            answer,
        });
        self.touched();
    }

    /// Does what a request asks, unless it was done: then it is only answered.
    pub fn once<T: Serialize + DeserializeOwned>(
        &mut self,
        of: &str,
        request: Option<&str>,
        work: impl FnOnce(&mut Self) -> Res<T>,
    ) -> Res<T> {
        if let Some(answer) = self.answered(of, request) {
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

    #[test]
    fn a_request_made_again_is_done_once() {
        let box_ = canvas();
        let ask = |box_: &Box_, of: &str, request: Option<&str>| -> String {
            let work = |canvas: &mut Canvas| {
                canvas.file.tags.push("x".to_string());
                canvas.changed(super::super::What::Canvas);
                Ok(format!("tag {}", canvas.file.tags.len()))
            };
            box_.with(|canvas| canvas.once(of, request, work)).unwrap()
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
        let refused: Res<u32> =
            box_.with(|canvas| canvas.once("add", Some("r"), |_| Err(bad("no"))));
        assert!(refused.is_err());
        let done = box_.with(|canvas| canvas.once("add", Some("r"), |_| Ok(7)));
        assert_eq!(done, Ok(7));
    }

    #[test]
    fn the_last_ones_are_kept_and_an_id_has_an_end() {
        let box_ = canvas();
        box_.with(|canvas| {
            for n in 0..MOST + 5 {
                canvas.remember("add", Some(&n.to_string()), &n);
            }
            assert_eq!(canvas.file.answered.len(), MOST);
            assert_eq!(canvas.answered::<usize>("add", Some("4")), None);
            assert_eq!(canvas.answered("add", Some("5")), Some(5));
            Ok(())
        })
        .unwrap();
        assert!(request(Some("é".repeat(LONGEST))).is_ok());
        assert!(request(Some("é".repeat(LONGEST + 1))).is_err());
        assert!(request(Some(String::new())).is_err());
        assert_eq!(request(None), Ok(None));
    }
}
