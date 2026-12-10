//! How a component's status follows its checks, without flapping.

use crate::Status;
use crate::probes::probe::{Outcome, Verdict};

/// What one check of a component says, from its targets' outcomes: a major outage when every
/// target is down, a partial outage when some are, degraded when any is slow or warns.
pub(crate) fn verdict(outcomes: &[Outcome]) -> Status {
    let down = outcomes
        .iter()
        .filter(|outcome| outcome.verdict == Verdict::Down)
        .count();

    if down > 0 && down == outcomes.len() {
        Status::MajorOutage
    } else if down > 0 {
        Status::PartialOutage
    } else if outcomes
        .iter()
        .any(|outcome| outcome.verdict == Verdict::Degraded)
    {
        Status::DegradedPerformance
    } else {
        Status::Operational
    }
}

/// The status after a check, from the status before it and the latest verdicts, oldest first.
///
/// The status gets worse once the last `failures` verdicts are all at least that bad, and better
/// once the last `successes` verdicts are all better than it, to the worst of them. A single
/// failed check, or one that alternates with passing checks, doesn't change it.
pub(crate) fn next(
    current: Status,
    recent: &[Status],
    failures: usize,
    successes: usize,
) -> Status {
    let last = |count: usize| &recent[recent.len().saturating_sub(count.max(1))..];

    if recent.len() >= failures.max(1)
        && let Some(&floor) = last(failures).iter().min()
        && floor > current
    {
        return floor;
    }
    if recent.len() >= successes.max(1)
        && let Some(&ceiling) = last(successes).iter().max()
        && ceiling < current
    {
        return ceiling;
    }
    current
}

/// The page's status for a component: maintenance wins, then the worst of its checks' status and
/// the impact of its open incidents.
pub(crate) fn effective(
    checked: Status,
    maintenance: bool,
    impacts: impl IntoIterator<Item = Status>,
) -> Status {
    if maintenance {
        return Status::UnderMaintenance;
    }
    impacts.into_iter().fold(checked, Status::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    use Status::{
        DegradedPerformance as Slow, MajorOutage as Down, Operational as Up,
        PartialOutage as Partial,
    };

    /// The statuses after each verdict, from `Operational`, with three failures before an outage
    /// and two successes before a recovery.
    fn run(verdicts: &[Status]) -> Vec<Status> {
        let mut status = Up;
        let mut recent = Vec::new();
        verdicts
            .iter()
            .map(|verdict| {
                recent.push(*verdict);
                status = next(status, &recent, 3, 2);
                status
            })
            .collect()
    }

    #[test]
    fn a_verdict_is_the_worst_the_targets_allow() {
        let up = Outcome::up();
        let slow = Outcome::degraded("slow");
        let down = Outcome::down("refused");

        assert_eq!(verdict(&[up.clone(), up.clone()]), Up);
        assert_eq!(verdict(&[up.clone(), slow.clone()]), Slow);
        assert_eq!(verdict(&[up.clone(), down.clone()]), Partial);
        assert_eq!(verdict(&[slow, down.clone()]), Partial);
        assert_eq!(verdict(&[down.clone(), down]), Down);
        assert_eq!(verdict(&[]), Up);
    }

    #[test]
    fn an_outage_needs_consecutive_failures() {
        assert_eq!(run(&[Down, Down, Down]), [Up, Up, Down]);
    }

    #[test]
    fn flapping_checks_leave_the_status_alone() {
        assert_eq!(run(&[Down, Up, Down, Up, Down, Down]), [Up; 6]);
    }

    #[test]
    fn recovery_needs_consecutive_successes() {
        assert_eq!(
            run(&[Down, Down, Down, Up, Down, Up, Up]),
            [Up, Up, Down, Down, Down, Down, Up]
        );
    }

    #[test]
    fn slow_checks_degrade_and_mixed_failures_are_partial() {
        assert_eq!(run(&[Slow, Slow, Slow]), [Up, Up, Slow]);
        assert_eq!(run(&[Down, Partial, Down]), [Up, Up, Partial]);
        assert_eq!(
            run(&[Down, Down, Down, Slow, Slow, Up, Up]),
            [Up, Up, Down, Down, Slow, Slow, Up]
        );
    }

    #[test]
    fn one_check_is_enough_when_the_thresholds_are_one() {
        let mut recent = vec![Down];
        assert_eq!(next(Up, &recent, 1, 1), Down);
        recent.push(Up);
        assert_eq!(next(Down, &recent, 1, 1), Up);
        assert_eq!(next(Down, &recent, 0, 0), Up);
    }

    #[test]
    fn maintenance_wins_and_incidents_can_make_it_worse() {
        assert_eq!(effective(Down, true, [Down]), Status::UnderMaintenance);
        assert_eq!(effective(Up, false, [Slow, Partial]), Partial);
        assert_eq!(effective(Down, false, [Slow]), Down);
        assert_eq!(effective(Up, false, []), Up);
    }
}
