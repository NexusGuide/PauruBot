//! Role grants in the public permission order. Cross-checked against docs/AUTHZ.md.
const PERMISSIONS: &[(&str, &[&str])] = &[
    (
        "dashboard.view",
        &[
            "owner", "admin", "finance", "support", "reseller", "merchant",
        ],
    ),
    ("settings.read", &["owner", "admin"]),
    ("settings.write", &["owner", "admin"]),
    ("panels.read", &["owner", "admin"]),
    ("panels.write", &["owner", "admin"]),
    ("panels.secrets", &["owner"]),
    (
        "catalog.read",
        &["owner", "admin", "finance", "support", "reseller"],
    ),
    ("catalog.write", &["owner", "admin"]),
    (
        "customers.read",
        &[
            "owner", "admin", "finance", "support", "reseller", "merchant",
        ],
    ),
    (
        "customers.write",
        &["owner", "admin", "support", "reseller", "merchant"],
    ),
    ("customers.ban", &["owner", "admin", "support", "merchant"]),
    ("wallet.adjust", &["owner", "admin", "finance", "merchant"]),
    (
        "services.read",
        &[
            "owner", "admin", "finance", "support", "reseller", "merchant",
        ],
    ),
    ("services.write", &["owner", "admin", "support", "reseller"]),
    ("services.create", &["owner", "admin", "reseller"]),
    (
        "orders.read",
        &[
            "owner", "admin", "finance", "support", "reseller", "merchant",
        ],
    ),
    (
        "payments.read",
        &["owner", "admin", "finance", "support", "merchant"],
    ),
    (
        "payments.review",
        &["owner", "admin", "finance", "merchant"],
    ),
    ("payments.refund", &["owner", "finance", "merchant"]),
    ("discounts.write", &["owner", "admin"]),
    ("broadcast.send", &["owner", "admin", "merchant"]),
    ("texts.write", &["owner", "admin", "merchant"]),
    (
        "tickets.read",
        &["owner", "admin", "support", "reseller", "merchant"],
    ),
    (
        "tickets.reply",
        &["owner", "admin", "support", "reseller", "merchant"],
    ),
    (
        "reports.read",
        &["owner", "admin", "finance", "reseller", "merchant"],
    ),
    ("audit.read", &["owner", "admin"]),
    ("staff.manage", &["owner"]),
    ("resellers.manage", &["owner", "admin"]),
    ("resellers.sub", &["owner", "admin", "reseller"]),
    ("resellers.bot", &["owner", "admin", "reseller"]),
    ("backups.manage", &["owner"]),
];
/// The standalone server uses built-in grants. The bridge supplies the current
/// application policy so changes to a role take effect even during a conversation.
fn granted(
    role: &str,
    permission: &str,
    roles: &[&str],
    row: Option<&[String]>,
    narrow: Option<&[String]>,
) -> bool {
    let assigned = row.map_or_else(
        || roles.contains(&role),
        |current| current.iter().any(|p| p == permission),
    );
    assigned
        && (role != "reseller" || narrow.is_none_or(|list| list.iter().any(|p| p == permission)))
}
pub fn allows(role: &str, permission: &str, narrow: Option<&[String]>) -> bool {
    PERMISSIONS
        .iter()
        .any(|(p, roles)| *p == permission && granted(role, p, roles, None, narrow))
}
pub fn grants(role: &str, narrow: Option<&[String]>) -> Vec<&'static str> {
    current_grants(role, None, narrow)
}
pub fn current_grants(
    role: &str,
    row: Option<&[String]>,
    narrow: Option<&[String]>,
) -> Vec<&'static str> {
    if !PERMISSIONS.iter().any(|(_, roles)| roles.contains(&role)) {
        return Vec::new();
    }
    PERMISSIONS
        .iter()
        .filter_map(|(p, roles)| granted(role, p, roles, row, narrow).then_some(*p))
        .collect()
}
#[test]
fn runtime_role_changes() {
    let read = vec!["panels.read".to_string(), "invalid".to_string()];
    assert_eq!(
        current_grants("support", Some(&read), None),
        ["panels.read"]
    );
    assert!(current_grants("owner", Some(&[]), None).is_empty());
    assert!(current_grants("unknown", Some(&read), None).is_empty());
    assert!(current_grants("reseller", Some(&read), Some(&[])).is_empty());
}
pub fn valid_staff(
    active: bool,
    shop: i64,
    version: i64,
    expected_shop: i64,
    expected_version: i64,
) -> bool {
    active && shop == expected_shop && version == expected_version
}
#[test]
fn boundaries() {
    assert!(!allows("owner", "unknown", None));
    assert!(!allows("admin", "panels.secrets", None));
    assert!(!allows("bogus", "dashboard.view", None));
    assert!(grants("reseller", Some(&[])).is_empty());
    assert!(!allows(
        "reseller",
        "wallet.adjust",
        Some(&["wallet.adjust".into()])
    ));
    assert!(!valid_staff(true, 1, 2, 2, 2));
    assert!(!valid_staff(true, 1, 2, 1, 3));
    assert!(!valid_staff(false, 1, 2, 1, 2));
}
