//! Choose a single panel action from a durable pause snapshot and fresh panel data.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Wait,
    Cancel,
    Prepare,
    Disable,
    Held,
    Enable,
    Restore,
    Verify,
}
pub struct Snapshot {
    pub original: i64,
    pub until: i64,
    pub prepared: bool,
    pub held: bool,
    pub vacation: bool,
    pub remaining: i64,
}
impl Snapshot {
    pub fn next(&self, now: i64, status: &str, expiry: i64) -> Action {
        use Action::*;
        if !self.held {
            if expiry != self.original || !matches!(status, "active" | "disabled") {
                return Cancel;
            }
            if !self.prepared {
                return if status == "active" && now < self.until {
                    Prepare
                } else {
                    Cancel
                };
            }
            if status == "disabled" {
                return Held;
            }
            if now >= self.until {
                return Cancel;
            }
            return if expiry > now { Disable } else { Wait };
        }
        if !self.vacation || now < self.until {
            return Wait;
        }
        let Some(target) = self.until.checked_add(self.remaining) else {
            return Wait;
        };
        if status == "disabled"
            && expiry.abs_diff(target) <= 1
            && (expiry == target || expiry != self.original)
        {
            return Enable;
        }
        if expiry == self.original && matches!(status, "disabled" | "expired") {
            return Restore;
        }
        Verify
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_write_is_distinct_from_short_pause() {
        let s = Snapshot {
            original: 100,
            until: 51,
            prepared: true,
            held: true,
            vacation: true,
            remaining: 50,
        };
        assert_eq!(s.next(50, "disabled", 100), Action::Wait);
        assert_eq!(s.next(51, "disabled", 100), Action::Restore);
        assert_eq!(s.next(51, "disabled", 101), Action::Enable);
        assert_eq!(s.next(51, "active", 101), Action::Verify);
    }
}
