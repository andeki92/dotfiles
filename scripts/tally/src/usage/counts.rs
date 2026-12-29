//! What the views count in the history. That takes a while, and moving the
//! cursor changes none of it, so it is kept until something it follows from
//! does.

use std::cell::RefCell;
use std::rc::Rc;

use crate::history::Day;
use crate::report::scan::Outcome;
use crate::report::trend::{self, Of, Period, Series};
use crate::report::{self, Issue, Waste};

/// The counts of one history. Another needs another `Counts`.
#[derive(Default)]
pub struct Counts(RefCell<Kept>);

#[derive(Default)]
struct Kept {
    /// What they are of.
    periods: Vec<Period>,
    project: Option<String>,
    series: Vec<(Of, Rc<Vec<Series>>)>,
    issues: Option<Rc<Vec<Issue>>>,
    /// Of the period they start with.
    wastes: Vec<(Outcome, String, Rc<Vec<Waste>>)>,
}

/// What is counted: the days, in which periods, and one project or all.
#[derive(Clone, Copy)]
pub struct In<'a> {
    pub days: &'a [Day],
    pub periods: &'a [Period],
    pub project: Option<&'a str>,
}

impl Counts {
    /// What is kept for `of`, after dropping what is of anything else.
    fn kept(&self, of: In) -> std::cell::RefMut<'_, Kept> {
        let mut kept = self.0.borrow_mut();
        if kept.periods != of.periods || kept.project.as_deref() != of.project {
            *kept = Kept {
                periods: of.periods.to_vec(),
                project: of.project.map(Into::into),
                ..Kept::default()
            };
        }
        kept
    }

    /// See [`trend::series`].
    pub fn series(&self, of: In, what: Of) -> Rc<Vec<Series>> {
        let mut kept = self.kept(of);
        if let Some((_, had)) = kept.series.iter().find(|s| s.0 == what) {
            return had.clone();
        }
        let new = Rc::new(trend::series(of.days, of.periods, what, of.project));
        kept.series.push((what, new.clone()));
        new
    }

    /// See [`report::issues`].
    pub fn issues(&self, of: In) -> Rc<Vec<Issue>> {
        let mut kept = self.kept(of);
        let new = || Rc::new(report::issues(of.days, of.project));
        kept.issues.get_or_insert_with(new).clone()
    }

    /// See [`report::wastes`], for the days of `period` alone.
    pub fn wastes(&self, of: In, outcome: Outcome, period: &Period) -> Rc<Vec<Waste>> {
        let mut kept = self.kept(of);
        let had = |w: &&(Outcome, String, _)| w.0 == outcome && w.1 == period.from;
        if let Some((.., had)) = kept.wastes.iter().find(had) {
            return had.clone();
        }
        let days = report::between(of.days, &period.from, &period.through);
        let new = Rc::new(report::wastes(days, outcome, of.project));
        kept.wastes
            .push((outcome, period.from.clone(), new.clone()));
        new
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use jiff::tz::TimeZone;

    use super::*;
    use crate::report::trend::{By, periods};
    use crate::usage::demo;

    #[test]
    fn counts_are_kept_until_the_periods_or_the_project_change() {
        // Wednesday 2026-12-16, 14:00 UTC.
        let days = demo::days(1_797_429_600, &TimeZone::UTC);
        let over = |by| periods(by, 6, &days, date(2026, 12, 16));
        let (weeks, months) = (over(By::Week), over(By::Month));
        let of = |periods, project| In {
            days: &days,
            periods,
            project,
        };
        let all = of(&weeks, None);
        let counts = Counts::default();
        let last = &weeks[weeks.len() - 2];
        let (who, issues) = (counts.series(all, Of::Who), counts.issues(all));
        let failed = counts.wastes(all, Outcome::Failed, last);
        // Counted once, and each kept beside the others.
        counts.series(all, Of::Project);
        assert!(Rc::ptr_eq(&who, &counts.series(all, Of::Who)));
        assert!(Rc::ptr_eq(&issues, &counts.issues(all)));
        let again = counts.wastes(all, Outcome::Failed, last);
        assert!(Rc::ptr_eq(&failed, &again));
        assert_ne!(*failed, *counts.wastes(all, Outcome::Failed, &weeks[0]));
        assert_ne!(*failed, *counts.wastes(all, Outcome::Refused, last));

        for other in [of(&months, None), of(&weeks, Some("shop"))] {
            let new = trend::series(&days, other.periods, Of::Who, other.project);
            assert_ne!(*who, new);
            assert_eq!(*counts.series(other, Of::Who), new);
            let new = report::issues(&days, other.project);
            assert_eq!(*counts.issues(other), new);
        }
        assert_eq!(*who, *counts.series(all, Of::Who));
    }
}
