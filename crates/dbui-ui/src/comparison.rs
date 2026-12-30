//! Comparison state belongs to the live tab, never to the saved session.
use crate::root::{ResultSource, ResultView};
use crate::tabs::WorkspaceTab;
use dbui_app::comparison::{Baseline, Difference, Mark};
use dbui_app::domain::{Page, SortKey, TableRef, Value};

#[derive(PartialEq)]
enum Scope {
    Table(TableRef, Page, String, Option<SortKey>),
    Statement(usize),
}

struct Reference {
    baseline: Baseline,
    scope: Scope,
    partial: bool,
    arrival: u64,
}

#[derive(Default)]
pub(crate) struct Comparison {
    pub choosing: bool,
    pub keys: Vec<usize>,
    pub message: Option<&'static str>,
    pub difference: Option<Difference>,
    pub details: bool,
    pub partial: bool,
    reference: Option<Box<Reference>>,
}

impl Comparison {
    pub fn active(&self) -> bool {
        self.choosing || self.reference.is_some()
    }

    pub fn baseline(&self) -> Option<&Baseline> {
        self.reference.as_deref().map(|r| &r.baseline)
    }

    pub fn mark(&self, row: usize, column: usize, value: &Value) -> Option<Mark> {
        self.baseline()?
            .mark(self.difference.as_ref()?, row, column, value)
    }

    pub fn toggle_key(&mut self, index: usize) {
        if self.keys.contains(&index) {
            self.keys.retain(|&i| i != index);
        } else {
            self.keys.push(index);
        }
        self.message = None;
    }
}

fn partial(view: &ResultView) -> bool {
    view.set.truncated
        || match &view.source {
            ResultSource::Table {
                page, total_rows, ..
            } => page.offset > 0 || total_rows.is_some_and(|n| n > view.set.rows.len() as i64),
            _ => false,
        }
}

impl WorkspaceTab {
    pub fn comparison(&self) -> &Comparison {
        match self {
            Self::Table { comparison, .. } | Self::Sql { comparison, .. } => comparison,
        }
    }

    pub fn comparison_mut(&mut self) -> &mut Comparison {
        match self {
            Self::Table { comparison, .. } | Self::Sql { comparison, .. } => comparison,
        }
    }

    pub fn toggle_comparison(&mut self) {
        if self.comparison().active() {
            *self.comparison_mut() = Comparison::default();
            return;
        }
        let Some(view) = self.result() else { return };
        let mut keys: Vec<_> = view
            .set
            .columns
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                view.structure
                    .iter()
                    .any(|m| m.is_primary_key && m.name == c.name)
                    .then_some(i)
            })
            .collect();
        if keys.is_empty() {
            if let Some(id) = view
                .set
                .columns
                .iter()
                .position(|c| c.name.eq_ignore_ascii_case("id"))
            {
                keys.push(id);
            } else if view.set.columns.len() == 1 {
                keys.push(0);
            }
        }
        *self.comparison_mut() = Comparison {
            choosing: true,
            keys,
            ..Default::default()
        };
    }

    fn scope(&self, view: &ResultView) -> Scope {
        match (&view.source, self) {
            (
                ResultSource::Table {
                    table,
                    page,
                    where_clause,
                    ..
                },
                Self::Table { sort, .. },
            ) => Scope::Table(table.clone(), *page, where_clause.clone(), sort.clone()),
            (_, Self::Sql { active_result, .. }) => Scope::Statement(*active_result),
            _ => unreachable!("a table tab always has a table result"),
        }
    }

    pub fn capture_comparison(&mut self) {
        let Some(view) = self.result() else { return };
        let state = self.comparison();
        if !state.choosing {
            return;
        }
        let baseline = match Baseline::capture(&view.set, &state.keys) {
            Ok(baseline) => baseline,
            Err(error) => {
                self.comparison_mut().message = Some(error);
                return;
            }
        };
        let reference = Reference {
            baseline,
            scope: self.scope(view),
            partial: partial(view),
            arrival: view.arrival,
        };
        let state = self.comparison_mut();
        state.partial = reference.partial;
        state.reference = Some(Box::new(reference));
        state.choosing = false;
        state.message = None;
    }

    /// Called on arrival or sort, never on a render or scroll event.
    pub fn recompare(&mut self) {
        if self.comparison().choosing {
            // Column indices might no longer identify the same fields.
            *self.comparison_mut() = Comparison::default();
            return;
        }
        let Some(reference) = self.comparison().reference.as_deref() else {
            return;
        };
        let (result, clipped) = match self.result() {
            None => (
                Err("No rows returned. Run the original query again."),
                false,
            ),
            Some(view) if self.scope(view) != reference.scope => (
                Err(match reference.scope {
                    Scope::Table(..) => "Return to the original page, filter and sort to compare.",
                    Scope::Statement(_) => "Select the original result tab to compare.",
                }),
                false,
            ),
            Some(view) if view.arrival == reference.arrival => (Ok(None), partial(view)),
            Some(view) => (
                reference.baseline.compare(&view.set).map(Some),
                partial(view),
            ),
        };
        let clipped = reference.partial || clipped;
        let state = self.comparison_mut();
        state.partial = clipped;
        state.message = result.as_ref().err().copied();
        state.difference = result.ok().flatten();
        if state
            .difference
            .as_ref()
            .is_none_or(|d| d.changes.is_empty())
        {
            state.details = false;
        }
    }
}
