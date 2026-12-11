//! Расписание по кадрам микрофона (10 мс). Короткая реакция не должна
//! ждать ближайшей границы полусекунды. Повторные проверки расходуют
//! тот же бюджет, что и плановые, даже если микрофон постоянно шумит.
const COST: u16 = 55;
const CAPACITY: u16 = COST * 2;
const IDLE: u16 = 40;

pub(super) struct Cadence {
    credit: u16,
    since: u16,
    quiet: u16,
    age: u16,
    voiced: u16,
    retry: bool,
    first: bool,
    rise: bool,
}

impl Default for Cadence {
    fn default() -> Self {
        Self {
            credit: CAPACITY,
            since: IDLE,
            quiet: IDLE,
            age: 0,
            voiced: 0,
            retry: false,
            first: true,
            rise: false,
        }
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Step {
    Wait,
    Reset,
    Analyze { onset: bool },
}

impl Cadence {
    pub fn confirm(&mut self) {
        self.retry = true;
    }

    pub fn tick(&mut self, active: bool, rise: bool, caught_up: bool) -> Step {
        self.credit = (self.credit + 1).min(CAPACITY);
        self.since = self.since.saturating_add(1);
        if active {
            self.quiet = 0;
            self.voiced = self.voiced.saturating_add(1);
            self.rise |= rise && self.since >= 28;
        } else {
            self.quiet = self.quiet.saturating_add(1);
            if self.quiet == IDLE {
                self.voiced = 0;
                self.age = 0;
                self.retry = false;
                self.first = true;
                self.rise = false;
                return Step::Reset;
            }
            if self.quiet > IDLE {
                return Step::Wait;
            }
        }
        self.age = self.age.saturating_add(1);
        if !caught_up || self.credit < COST || self.voiced < 7 {
            return Step::Wait;
        }
        let due = if self.first {
            self.age >= 22
        } else if self.retry {
            self.since >= 16
        } else {
            self.quiet < 12 && (self.since >= 80 || (self.rise && self.since >= 40))
        };
        if !due {
            return Step::Wait;
        }
        let onset = self.first;
        self.credit -= COST;
        self.since = 0;
        self.first = false;
        self.retry = false;
        self.rise = false;
        Step::Analyze { onset }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_laugh_gets_two_checks_regardless_of_onset() {
        for offset in 0..50 {
            let mut c = Cadence::default();
            for _ in 0..offset {
                assert_eq!(c.tick(false, false, true), Step::Wait);
            }
            let mut times = Vec::new();
            for t in 1..=100 {
                if matches!(c.tick(t <= 20, false, true), Step::Analyze { .. }) {
                    times.push(t);
                    c.confirm();
                }
            }
            assert_eq!(times, [22, 38]);
        }
    }

    #[test]
    fn bounds_work_and_skips_backlog_and_clicks() {
        let mut c = Cadence::default();
        for t in 0..100 {
            assert!(!matches!(c.tick(t < 5, false, true), Step::Analyze { .. }));
        }
        for _ in 0..100 {
            assert_eq!(c.tick(true, true, false), Step::Wait);
        }
        let mut n = 0;
        for _ in 0..6000 {
            if matches!(c.tick(true, true, true), Step::Analyze { .. }) {
                n += 1;
                c.confirm();
            }
        }
        assert!((108..=111).contains(&n));
        let mut steady = Cadence::default();
        assert_eq!(
            (0..6000)
                .filter(|_| matches!(steady.tick(true, false, true), Step::Analyze { .. }))
                .count(),
            75
        );
    }
}
