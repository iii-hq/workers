//! A measurement an agent made, as numbers: a screen draws the line, and what each choice would do to it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{CloudError, Res};
use crate::moment::clean;

const SERIES_MAX: usize = 8;
const POINTS_MAX: usize = 240;

/// `iii-cloud::handoff::progress`'s `measure`. Its words are the agent's: show them as text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Measure {
    pub title: String,
    /// What the numbers are of (`ms`, `orders a second`).
    pub unit: String,
    /// The value it should stay under, or reach.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    /// At most 8, of at most 240 points each.
    pub series: Vec<MeasureSeries>,
    /// A label for each point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<Vec<String>>,
    /// The same measurement under each choice. While you ask the person with `harness::ask`, give each choice the
    /// label of its option: picking one is the answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choices: Option<Vec<MeasureChoice>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeasureSeries {
    pub name: String,
    pub points: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeasureChoice {
    pub id: String,
    pub label: String,
    pub series: Vec<f64>,
}

// Every number is finite: `checked` refuses the rest.
impl Eq for Measure {}

impl Measure {
    /// Small enough to draw, and its words on one line without a secret.
    pub fn checked(mut self, secrets: &[String]) -> Res<Self> {
        let no = |why: &str| Err(CloudError::invalid(format!("measure: {why}")));
        let word = |t: &mut String, max: usize| {
            *t = clean(t, secrets, max);
            t.is_empty()
        };
        if word(&mut self.title, 100) {
            return no("title is empty");
        }
        word(&mut self.unit, 30);
        if self.series.is_empty() || self.series.len() > SERIES_MAX {
            return no("give 1 to 8 series");
        }
        for s in &mut self.series {
            if word(&mut s.name, 60) {
                return no("a series has no name");
            }
        }
        let choices = self.choices.get_or_insert_default();
        if choices.len() > SERIES_MAX {
            return no("give at most 8 choices");
        }
        for c in choices.iter_mut() {
            if word(&mut c.id, 60) || word(&mut c.label, 200) {
                return no("a choice has no id or no label");
            }
        }
        // A pick is one answer.
        let twice = |of: fn(&MeasureChoice) -> &str| {
            choices
                .iter()
                .enumerate()
                .any(|(i, c)| choices[..i].iter().any(|b| of(b) == of(c)))
        };
        if twice(|c| &c.id) || twice(|c| &c.label) {
            return no("two choices have the same id or label");
        }
        let lines: Vec<&Vec<f64>> = self
            .series
            .iter()
            .map(|s| &s.points)
            .chain(choices.iter().map(|c| &c.series))
            .collect();
        if lines.iter().any(|l| l.is_empty() || l.len() > POINTS_MAX) {
            return no("a series has 1 to 240 points");
        }
        if lines
            .iter()
            .flat_map(|l| l.iter())
            .chain(self.limit.iter())
            .any(|n| !n.is_finite())
        {
            return no("a point is not a number");
        }
        let longest = lines.iter().map(|l| l.len()).max().unwrap_or(0);
        if let Some(x) = &mut self.x {
            if x.len() != longest {
                return no("x has one label for each point");
            }
            for t in x.iter_mut() {
                word(t, 40);
            }
        }
        if choices.is_empty() {
            self.choices = None;
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn of(v: Value) -> Res<Measure> {
        serde_json::from_value::<Measure>(v)
            .map_err(|e| CloudError::invalid(e.to_string()))?
            .checked(&["hunter2-zz".into()])
    }

    #[test]
    fn numbers_a_screen_can_draw() {
        let m = of(
            json!({"title": "Wait for a\nconnection", "unit": "ms", "limit": 200, "x": ["1", "10"],
            "series": [{"name": "pool hunter2-zz", "points": [900, 12.5]}],
            "choices": [{"id": "a", "label": "Pool of 10", "series": [40, 41]}]}),
        )
        .unwrap();
        assert_eq!(m.title, "Wait for a connection");
        assert!(!m.series[0].name.contains("hunter2"));
        assert_eq!(m.choices.unwrap()[0].label, "Pool of 10");
    }

    #[test]
    fn what_a_screen_cannot_draw_is_refused() {
        let line = |n: usize| json!({"name": "a", "points": vec![1; n]});
        let with = |k: &str, v: Value| {
            let mut m = json!({"title": "t", "unit": "", "series": [line(2)]});
            m[k] = v;
            m
        };
        for bad in [
            with("series", json!([])),
            with("series", json!(vec![line(1); 9])),
            with("series", json!([line(241)])),
            with("series", json!([line(0)])),
            with("series", json!([{"name": " ", "points": [1]}])),
            with("title", json!("")),
            with("x", json!(["1"])),
            with(
                "choices",
                json!([{"id": "a", "label": "Same", "series": [1]}, {"id": "b", "label": "Same", "series": [1]}]),
            ),
            with(
                "choices",
                json!([{"id": "a", "label": "A", "series": vec![1; 241]}]),
            ),
            with("color", json!("red")),
        ] {
            assert_eq!(
                of(bad.clone()).unwrap_err().code,
                "INVALID_REQUEST",
                "{bad}"
            );
        }
        of(with("series", json!(vec![line(240); 8]))).unwrap();
    }
}
