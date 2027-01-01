//! `kanban::project::options` and `kanban::milestone::options`: what a widget
//! of the iii app can be about, for the form that sets it up. Taken from the
//! answer of `kanban::overview::get`, so that a choice says what the widget
//! will.

use std::sync::Arc;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::functions::Ctx;
use crate::milestones::{MilestoneState, StageCounts};
use crate::overview::{
    MilestoneRow, Overview, OverviewInput, ProjectKind, ProjectRow, overview_get,
};

pub const PROJECTS_FN: &str = "kanban::project::options";
pub const MILESTONES_FN: &str = "kanban::milestone::options";
/// The choice that names none, always the first.
pub const ANY: &str = "any";
/// What a form of the iii app shows at most (`limits.maxWidgetParamOptions`).
const MOST: usize = 64;

/// Takes nothing.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct OptionsInput {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Options {
    /// At most 64, `any` first.
    pub options: Vec<Choice>,
}

/// A choice of a widget's form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Choice {
    /// An id, or `any`.
    pub value: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Options {
    fn new(any: &str, choices: impl Iterator<Item = Choice>) -> Self {
        let any = Choice {
            value: ANY.into(),
            label: any.into(),
            detail: None,
        };
        Self {
            options: std::iter::once(any).chain(choices).take(MOST).collect(),
        }
    }
}

fn done(counts: &StageCounts) -> String {
    match counts.total {
        0 => "No tickets yet".into(),
        total => format!("{} of {total} done", counts.done),
    }
}

/// The work: a run of an agent kit is no choice.
fn works(overview: &Overview) -> impl Iterator<Item = &ProjectRow> {
    overview
        .projects
        .iter()
        .filter(|project| project.kind == ProjectKind::Work)
}

pub fn projects(overview: &Overview) -> Options {
    let choices = works(overview).map(|project| Choice {
        value: project.id.clone(),
        label: project.name.clone(),
        detail: Some(done(&project.counts)),
    });
    Options::new("Every project", choices)
}

/// The open ones, by project and place. When they are too many the ones due
/// last are left out, and before those the ones with no due date.
pub fn milestones(overview: &Overview) -> Options {
    let mut open: Vec<(&ProjectRow, &MilestoneRow)> = works(overview)
        .flat_map(|project| project.milestones.iter().map(move |one| (project, one)))
        .filter(|(_, milestone)| milestone.state != MilestoneState::Completed)
        .collect();
    if open.len() >= MOST {
        let mut dues: Vec<(i64, usize)> = open
            .iter()
            .enumerate()
            .map(|(place, (_, milestone))| (milestone.dates.due.unwrap_or(i64::MAX), place))
            .collect();
        dues.sort_unstable();
        let mut kept: Vec<usize> = dues[..MOST - 1].iter().map(|(_, place)| *place).collect();
        kept.sort_unstable();
        open = kept.into_iter().map(|place| open[place]).collect();
    }
    let choices = open.into_iter().map(|(project, milestone)| Choice {
        value: milestone.id.clone(),
        label: milestone.name.clone(),
        detail: Some(match milestone.counts.total {
            0 => format!("{}, no tickets yet", project.name),
            _ => format!("{}, {}", project.name, done(&milestone.counts)),
        }),
    });
    Options::new("The next one due", choices)
}

pub async fn project_options(ctx: Arc<Ctx>, _: OptionsInput) -> Result<Options, Error> {
    let overview = overview_get(ctx, OverviewInput::default()).await?;
    Ok(projects(&overview))
}

pub async fn milestone_options(ctx: Arc<Ctx>, _: OptionsInput) -> Result<Options, Error> {
    let overview = overview_get(ctx, OverviewInput::default()).await?;
    Ok(milestones(&overview))
}
