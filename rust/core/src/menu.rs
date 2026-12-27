#[derive(Default)]
pub struct Options {
    pub own: bool,
    pub trial: bool,
    pub used: bool,
    pub hide_used: bool,
    pub referral: bool,
    pub apps: bool,
    pub wheel: bool,
    pub lottery: bool,
    pub accounts: bool,
    pub https: bool,
    pub miniapp: bool,
    pub languages: usize,
}
impl Options {
    pub fn available(&self) -> Vec<&'static str> {
        let mut buttons = vec!["buy", "services", "wallet", "tickets", "guide"];
        for (id, show) in [
            ("reseller", !self.own),
            ("trial", self.trial && !(self.used && self.hide_used)),
            ("accounts", self.accounts && !self.own),
            ("referral", self.referral),
            ("apps", self.apps),
            ("wheel", self.wheel),
            ("lottery", self.lottery),
            ("miniapp", self.https && self.miniapp),
            ("language", self.languages >= 2 && !self.own),
        ] {
            if show {
                buttons.push(id);
            }
        }
        buttons
    }
}
pub fn mode(request: &str, has_miniapp: bool) -> &'static str {
    match request {
        "miniapp" if has_miniapp => "miniapp",
        "inline" | "miniapp" => "inline",
        _ => "reply",
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dedicated() {
        let cfg = Options {
            own: true,
            trial: true,
            used: true,
            hide_used: true,
            accounts: true,
            languages: 2,
            miniapp: true,
            ..Default::default()
        };
        assert_eq!(
            cfg.available(),
            ["buy", "services", "wallet", "tickets", "guide"]
        );
        assert_eq!(mode("miniapp", false), "inline");
    }
}
