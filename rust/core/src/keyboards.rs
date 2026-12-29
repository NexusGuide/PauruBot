//! Telegram button layout and callback wire format. User text is always literal.
//! The caller supplies translated dynamic labels and retains authorization checks.
pub type Button = (bool, String, String, String);
pub type Rows = Vec<Vec<Button>>;
pub type Items = Vec<(i64, String)>;
pub type Choices = Vec<(i64, String, bool)>;

pub fn pack(prefix: &str, fields: Vec<String>) -> Option<String> {
    if fields.iter().any(|f| f.contains(':')) {
        return None;
    }
    let value = format!("{prefix}:{}", fields.join(":"));
    (value.len() <= 64).then_some(value)
}
pub fn unpack(prefix: &str, value: &str, count: usize) -> Option<Vec<String>> {
    let mut parts = value.split(':');
    if parts.next() != Some(prefix) {
        return None;
    }
    let fields: Vec<_> = parts.map(str::to_owned).collect();
    (fields.len() == count).then_some(fields)
}
fn literal(label: impl Into<String>, data: impl Into<String>) -> Button {
    (false, label.into(), "callback".into(), data.into())
}
fn key(label: impl Into<String>, data: impl Into<String>) -> Button {
    (true, label.into(), "callback".into(), data.into())
}
fn special(label: impl Into<String>, kind: &str, data: impl Into<String>) -> Button {
    (false, label.into(), kind.into(), data.into())
}
fn split(buttons: Vec<Button>, width: usize) -> Rows {
    let mut iter = buttons.into_iter();
    let mut rows = Vec::new();
    while iter.len() > 0 {
        rows.push(iter.by_ref().take(width.clamp(1, 8)).collect())
    }
    rows
}
fn finish(mut rows: Rows, back: impl Into<String>) -> Rows {
    rows.push(vec![key("btn_back", back)]);
    rows
}
fn catalog(mut rows: Rows, custom: bool, back: String) -> Rows {
    if custom {
        rows.push(vec![key("btn_custom_plan", "b:custom:0:0:0:0::0")])
    }
    finish(rows, back)
}
pub fn cancel() -> (String, bool) {
    ("btn_cancel".into(), false)
}
pub fn share_phone() -> (String, bool) {
    ("btn_share_phone".into(), true)
}
pub fn join(channels: Vec<(String, String)>) -> Rows {
    let mut rows: Rows = channels
        .into_iter()
        .map(|(title, url)| vec![special(title, "url", url)])
        .collect();
    rows.push(vec![key("btn_joined", "n:joined:0")]);
    rows
}
pub fn terms(reseller: bool) -> Rows {
    vec![vec![key(
        "btn_accept_terms",
        if reseller { "n:rterms:0" } else { "n:terms:0" },
    )]]
}
pub fn languages(codes: Vec<String>) -> Rows {
    split(
        codes
            .into_iter()
            .map(|c| key(format!("lang_{c}"), format!("l:{c}")))
            .collect(),
        2,
    )
}
pub fn single(text: String, data: String) -> Rows {
    vec![vec![special(text, "raw", data)]]
}
pub fn url_button(text: String, url: String) -> Rows {
    vec![vec![special(text, "url", url)]]
}
pub fn back(label: String, data: String) -> Rows {
    let mut b = special(label, "raw", data);
    b.0 = true;
    vec![vec![b]]
}
pub fn trial_panels(items: Items) -> Rows {
    let mut rows = split(
        items
            .into_iter()
            .map(|(id, label)| {
                literal(
                    label.chars().take(60).collect::<String>(),
                    format!("n:trial:{id}"),
                )
            })
            .collect(),
        2,
    );
    rows.push(vec![key("btn_cancel", "n:home:0")]);
    rows
}
pub fn locations(items: Items) -> Rows {
    finish(
        split(
            items
                .into_iter()
                .map(|(id, label)| literal(label, format!("b:loc:{id}:0:0:0::0")))
                .collect(),
            2,
        ),
        "b:exit:0:0:0:0::0",
    )
}
pub fn categories(
    items: Items,
    loc: i64,
    other: bool,
    direct: i64,
    custom: bool,
    back: String,
) -> Rows {
    let mut buttons: Vec<_> = items
        .into_iter()
        .map(|(id, label)| literal(label, format!("b:cat:{loc}:{id}:0:0::0")))
        .collect();
    if other {
        buttons.push(key("btn_other_plans", format!("b:cat:{loc}:0:0:0::0")))
    }
    if direct != 0 {
        buttons.push(key(
            "btn_other_plans",
            format!("b:cat:{loc}:{direct}:0:0:direct:0"),
        ))
    }
    catalog(
        split(buttons, 2),
        custom,
        if back.is_empty() {
            "b:exit:0:0:0:0::0".into()
        } else {
            back
        },
    )
}
pub fn plan_title(title: String, emoji: String, badge: String) -> String {
    let mut label = if emoji.is_empty() {
        title
    } else {
        format!("{emoji} {title}")
    };
    if !badge.is_empty() {
        label.push(' ');
        label.push_str(&badge)
    }
    label
}
pub fn plans(items: Items, svc: i64, kind: String, custom: bool, back: String) -> Rows {
    let rows = items
        .into_iter()
        .map(|(id, label)| vec![literal(label, format!("b:plan:0:0:{id}:{svc}:{kind}:0"))])
        .collect();
    catalog(rows, custom, back)
}
pub fn durations(
    items: Items,
    loc: i64,
    cat: i64,
    every: bool,
    custom: bool,
    back: String,
) -> Rows {
    let kind = if every { "all" } else { "" };
    let buttons = items
        .into_iter()
        .map(|(days, label)| literal(label, format!("b:dur:{loc}:{cat}:0:0:{kind}:{days}")))
        .collect();
    catalog(split(buttons, 2), custom, back)
}
fn payment(method: String, order: i64, amount: i64) -> Vec<Button> {
    vec![key(
        format!("btn_pay_{method}"),
        format!("p:{method}:{order}:{amount}"),
    )]
}
pub fn checkout(order: i64, wallet: bool, methods: Vec<String>, discount: bool, bulk: i64) -> Rows {
    let mut rows = Vec::new();
    if wallet {
        rows.push(payment("wallet".into(), order, 0))
    }
    rows.extend(methods.into_iter().map(|m| payment(m, order, 0)));
    if discount {
        rows.push(vec![key("btn_discount", "b:discount:0:0:0:0::0")])
    }
    if bulk != 0 {
        rows.push(vec![key("btn_bulk_buy", format!("b:bulk:0:0:{bulk}:0::0"))])
    }
    rows.push(vec![key("btn_cancel", "b:cancel:0:0:0:0::0")]);
    rows
}
pub fn topup_methods(amount: i64, methods: Vec<String>) -> Rows {
    finish(
        methods.into_iter().map(|m| payment(m, 0, amount)).collect(),
        "w:home:0:0",
    )
}
pub fn wallet(transfer: bool) -> Rows {
    let mut buttons = vec![
        key("btn_topup", "w:topup:0:0"),
        key("btn_history", "w:history:0:0"),
        key("btn_redeem_gift", "w:gift:0:0"),
    ];
    if transfer {
        buttons.push(key("btn_transfer", "w:transfer:0:0"))
    }
    buttons.push(key("btn_my_codes", "w:codes:0:0"));
    let mut rows = split(buttons, 2);
    rows.push(vec![key("btn_my_orders", "w:orders:0:0")]);
    rows
}
pub fn amounts(items: Items) -> Rows {
    let mut buttons: Vec<_> = items
        .into_iter()
        .map(|(amount, label)| literal(label, format!("w:amount:{amount}:0")))
        .collect();
    buttons.push(key("btn_custom_amount", "w:custom:0:0"));
    finish(split(buttons, 2), "w:home:0:0")
}
pub fn history(before: i64) -> Rows {
    let mut rows = vec![];
    if before != 0 {
        rows.push(vec![key("btn_more", format!("w:history:0:{before}"))])
    }
    finish(rows, "w:home:0:0")
}
pub fn guides(titles: Vec<String>) -> Rows {
    split(
        titles
            .into_iter()
            .take(12)
            .enumerate()
            .map(|(i, l)| {
                literal(
                    l.chars().take(40).collect::<String>(),
                    format!("s:guide:{i}:0:0"),
                )
            })
            .collect(),
        2,
    )
}
pub fn services(
    items: Items,
    columns: usize,
    page: i64,
    flags: (bool, bool, bool, bool, bool, bool),
    muted: Option<bool>,
) -> Rows {
    let (next, stock, links, claim, guides, first) = flags;
    let mut rows = vec![];
    let import = || vec![key("btn_import_service", "s:claim:0:0:0")];
    if claim && first {
        rows.push(import())
    }
    if links {
        rows.push(vec![key("btn_all_links", "s:all:0:0:0")])
    }
    rows.extend(split(
        items
            .into_iter()
            .map(|(id, label)| literal(label, format!("s:view:{id}:0:0")))
            .collect(),
        columns,
    ));
    rows.push(vec![key("layout_title", "s:layout:0:0:0")]);
    let mut nav = vec![];
    if page > 0 {
        nav.push(key("btn_prev", format!("s:list:0:{}:0", page - 1)))
    }
    if next {
        nav.push(key(
            "btn_next",
            format!("s:list:0:{}:0", i128::from(page) + 1),
        ))
    }
    if !nav.is_empty() {
        rows.push(nav)
    }
    if stock {
        rows.push(vec![key("btn_stock", "s:stock:0:0:0")])
    }
    if claim && !first {
        rows.push(import())
    }
    if guides {
        rows.push(vec![key("btn_guides", "s:guides:0:0:0")])
    }
    rows.push(vec![key("btn_lookup", "s:lookup:0:0:0")]);
    if let Some(m) = muted {
        rows.push(vec![key(
            if m { "btn_alerts_on" } else { "btn_alerts_off" },
            "s:mute:0:0:0",
        )])
    }
    rows
}
pub fn back_to_services() -> Rows {
    finish(vec![], "s:list:0:0:0")
}
pub fn service(
    id: i64,
    flags: (bool, bool, bool, bool, bool, bool, bool, bool, bool),
    muted: bool,
    link: String,
    auto: Option<bool>,
) -> Rows {
    let (trial, card, renew, volume, days, upgrade, moving, revoke, cancel) = flags;
    let svc = |label: &str, action: &str| key(label, format!("s:{action}:{id}:0:0"));
    let mut buttons = vec![
        svc("btn_refresh", "view"),
        svc("btn_links", "links"),
        svc("btn_qr", "qr"),
    ];
    if card {
        buttons.push(svc("btn_infocard", "card"))
    }
    if !trial && renew {
        buttons.push(svc("btn_renew", "renew"))
    }
    if !trial && volume {
        buttons.push(svc("btn_extra_volume", "extra_gb"))
    }
    if !trial && days {
        buttons.push(svc("btn_extra_days", "extra_days"))
    }
    if let Some(on) = auto {
        buttons.push(svc(
            if on {
                "btn_auto_renew_on"
            } else {
                "btn_auto_renew_off"
            },
            "auto",
        ))
    }
    if upgrade {
        buttons.push(svc("btn_upgrade", "upgrade"))
    }
    if moving && !trial {
        buttons.push(svc("btn_move", "move"))
    }
    if revoke {
        buttons.push(svc("btn_revoke", "revoke"))
    }
    buttons.push(key(
        if muted {
            "volume_unmute"
        } else {
            "volume_mute"
        },
        format!("s:volume_alert:{id}:0:{}", u8::from(!muted)),
    ));
    buttons.extend([
        svc("btn_rename", "rename"),
        svc("btn_report_problem", "report"),
        key("outage_details", format!("fx:dispute:{id}")),
    ]);
    if cancel && !trial {
        buttons.push(svc("btn_cancel_service", "cancel"))
    }
    let mut rows = split(buttons, 2);
    if !link.is_empty() {
        rows.push(vec![(
            true,
            "btn_copy_link".into(),
            "copy".into(),
            link.chars().take(256).collect(),
        )])
    }
    finish(rows, "s:list:0:0:0")
}
pub fn auto_renew(id: i64, plans: Choices, gb: Choices, days: Choices, disable: bool) -> Rows {
    let mut rows = vec![];
    for (action, items) in [("auto_plan", plans), ("auto_gb", gb), ("auto_days", days)] {
        let mut buttons = vec![];
        for (value, label, checked) in items {
            let label = if checked {
                format!("✅ {label}")
            } else {
                label
            };
            let n = if checked && action != "auto_plan" {
                0
            } else {
                value
            };
            buttons.push(literal(label, format!("s:{action}:{id}:0:{n}")));
        }
        rows.extend(split(buttons, if action == "auto_plan" { 1 } else { 8 }));
    }
    if disable {
        rows.push(vec![key(
            "btn_auto_renew_disable",
            format!("s:auto_off:{id}:0:0"),
        )])
    }
    finish(rows, format!("s:view:{id}:0:0"))
}
pub fn extra(id: i64, kind: String, packages: Items, options: Items) -> Rows {
    let mut buttons = vec![];
    for (action, items) in [("pack", packages), ("buy", options)] {
        buttons.extend(
            items
                .into_iter()
                .map(|(n, l)| literal(l, format!("s:{action}_{kind}:{id}:0:{n}"))),
        );
    }
    finish(split(buttons, 2), format!("s:view:{id}:0:0"))
}
pub fn move_targets(id: i64, items: Items) -> Rows {
    finish(
        split(
            items
                .into_iter()
                .map(|(n, l)| literal(l, format!("s:move_to:{id}:0:{n}")))
                .collect(),
            2,
        ),
        format!("s:view:{id}:0:0"),
    )
}
pub fn confirm(yes: String, no: String) -> Rows {
    vec![vec![key("btn_yes", yes), key("btn_no", no)]]
}
fn open_ticket(url: String, direct: bool) -> Button {
    if !url.is_empty() {
        (true, "btn_tickets_miniapp".into(), "web".into(), url)
    } else if direct {
        key("btn_ticket_continue", "t:new_direct:0:0")
    } else {
        key("btn_new_ticket", "t:new:0:0")
    }
}
pub fn tickets(items: Items, faq: bool, intake: bool, url: String) -> Rows {
    let mut rows = vec![];
    if url.is_empty() {
        rows.extend(
            items
                .into_iter()
                .map(|(id, l)| vec![literal(l, format!("t:view:{id}:0"))]),
        )
    }
    if faq {
        rows.push(vec![key("btn_support_faq", "t:faq:0:0")])
    }
    if intake || !url.is_empty() {
        rows.push(vec![open_ticket(url, false)])
    }
    rows
}
pub fn faq(questions: Vec<String>, url: String) -> Rows {
    let mut rows: Rows = questions
        .into_iter()
        .enumerate()
        .map(|(i, l)| {
            vec![literal(
                l.chars().take(60).collect::<String>(),
                format!("t:faq_item:{i}:0"),
            )]
        })
        .collect();
    rows.push(vec![open_ticket(url, true)]);
    finish(rows, "t:list:0:0")
}
pub fn departments(items: Items) -> Rows {
    finish(
        split(
            items
                .into_iter()
                .map(|(id, l)| literal(l, format!("t:dept:{id}:0")))
                .collect(),
            2,
        ),
        "t:list:0:0",
    )
}
pub fn ticket(id: i64, closed: bool, reopen: bool) -> Rows {
    let mut buttons = vec![];
    if !closed || reopen {
        buttons.push(key("btn_ticket_reply", format!("t:reply:{id}:0")))
    }
    if !closed {
        buttons.push(key("btn_ticket_close", format!("t:close:{id}:0")))
    }
    buttons.push(key("btn_back", "t:list:0:0"));
    split(buttons, 2)
}
pub fn copy(items: Vec<(String, String)>) -> Rows {
    items
        .into_iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(l, v)| {
            vec![special(
                l.chars().take(64).collect::<String>(),
                "copy",
                v.chars().take(256).collect::<String>(),
            )]
        })
        .collect()
}
pub fn controls(fields: Vec<(String, String, i64)>) -> Rows {
    let mut buttons = vec![];
    for (field, label, v) in fields {
        let value = i128::from(v);
        let button = |l: String, n: i128| literal(l, format!("s:layout_{field}:0:0:{n}"));
        if matches!(field.as_str(), "columns" | "rows") {
            buttons.push(button("−".into(), if v > 1 { value - 1 } else { value }));
            buttons.push(button(format!("{label} {v}"), value));
            buttons.push(button("+".into(), value + 1));
        } else {
            buttons.push(button(
                format!("{} {label}", if v != 0 { "✅" } else { "▫️" }),
                1 - value,
            ))
        }
    }
    buttons.push(key("btn_back", "s:list:0:0:0"));
    let mut iter = buttons.into_iter();
    let mut rows = vec![];
    for width in [2, 2, 3, 3].into_iter().chain(std::iter::repeat(1)) {
        if iter.len() == 0 {
            break;
        }
        rows.push(iter.by_ref().take(width).collect());
    }
    rows
}
pub fn page_shape(rows: i64, columns: i64) -> (i64, i64) {
    let rows = rows.clamp(1, 20);
    (rows, columns.clamp(1, 8).min(90 / rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wire_limit_is_in_bytes() {
        assert_eq!(pack("l", vec!["ی".repeat(31)]).unwrap().len(), 64);
        assert!(pack("l", vec!["ی".repeat(32)]).is_none());
        assert!(pack("s", vec!["view:7".into()]).is_none());
        assert!(unpack("s", "t:view:7:0", 3).is_none());
        assert!(unpack("s", "s:view:7:0", 4).is_none());
        assert_eq!(unpack("b", "b:loc:7:0:0:0::0", 7).unwrap()[5], "");
    }
    #[test]
    fn trial_hides_paid_changes() {
        let flags = (true, true, true, true, true, true, true, true, true);
        let rows = service(8, flags, false, String::new(), None);
        for button in rows.iter().flatten() {
            assert!(!matches!(
                button.3.split(':').nth(1),
                Some("renew" | "extra_days" | "extra_gb" | "move" | "cancel")
            ));
        }
    }
    #[test]
    fn grid_reserves_navigation_space() {
        for n in 1..=25 {
            let (rows, width) = page_shape(n, 8);
            assert!(rows * width <= 90);
            assert!((1..=8).contains(&width));
        }
    }
}
