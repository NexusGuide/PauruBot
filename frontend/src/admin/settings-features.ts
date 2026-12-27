// Settings by feature: every option lives on exactly one page, the page of the feature it belongs
// to (all of renewing on "renewal", all of card to card on "card"…), whatever group the server
// files it under. An option no feature names is never lost: it shows on "other". Pure, so it is
// tested on its own.

export interface Feature {
  key: string;
  /** Options named one by one. */
  keys?: string[];
  /** Every option of these server groups that no feature names one by one. */
  groups?: string[];
  /** Every option starting with one of these that no feature names one by one. */
  prefixes?: string[];
}

export const FEATURES: Feature[] = [
  { key: "general", keys: ["admission_enabled", "staff_self_enabled", "staff_self_plans", "staff_self_quota", "bot_enabled", "discounts_enabled", "languages", "support_username", "typed_confirm_enabled", "typed_confirm_refund_min", "audit_retention_days", "light_mode", "cron_overrides", "worker_update_concurrency"], groups: ["general"] },
  { key: "signup", keys: ["require_phone", "phone_country_codes", "phone_when", "terms_required", "terms_version", "terms_when"], groups: ["signup"] },
  {
    key: "buy",
    keys: [
      "max_active_services",
      "max_daily_purchases",
      "buy_by_duration",
      "order_expire_minutes",
      "username_method",
      "username_prefix",
      "username_suffix",
      "custom_username_enabled",
    ],
    groups: ["guest"],
  },
  { key: "renewal", keys: ["auto_renew_lead_hours", "short_first_hours", "short_last_hours", "location_prefixes", "location_show_prefix", "renew_mode", "emergency_enabled", "emergency_gb", "emergency_hours", "emergency_cooldown", "emergency_minimum", "emergency_daily", "emergency_plans", "emergency_price", "emergency_auto", "pause_enabled", "pause_days", "pause_count", "pause_min_days", "pause_plans", "emergency_review", "emergency_ttl", "emergency_on_limit", "emergency_on_expiry", "renew_queue_when_active", "renew_resets_usage", "upgrade_enabled", "move_enabled", "move_price"] },
  { key: "extras", keys: ["extras_enabled", "extra_packages"], prefixes: ["extra_"], groups: ["extras", "custom"] },
  { key: "trial", groups: ["trial"] },
  {
    key: "delivery",
    keys: ["info_card_enabled", "info_card_theme", "info_card_qr", "qr_send_enabled", "qr_show_link", "qr_caption", "qr_background_url", "branded_sub_links", "app_links"],
    groups: ["delivery"],
  },
  {
    key: "notify",
    keys: ["warn_days", "warn_time_percent", "warn_remaining_percent", "warn_remaining_gb", "first_use_nudge_hours", "on_hold_remind_hours", "alerts_quiet_start", "alerts_quiet_end", "ip_notice_enabled"],
    groups: ["notify"],
  },
  { key: "cleanup", keys: ["delete_expired_after_days", "delete_warn_days", "self_delete_enabled", "self_delete_refund_percent", "self_delete_require_approval", "ban_disables_services", "test_cleanup_days"] },
  {
    key: "sync",
    keys: ["usage_sync_minutes", "capacity_warn_percent", "service_import_enabled", "service_import_first", "service_import_paths", "service_import_owners", "service_import_limit", "service_import_auto", "service_import_panel_ids", "remnawave_loyalty_tags", "usage_coefficient"],
    groups: ["sync"],
  },
  {
    key: "wallet",
    keys: [
      "min_topup",
      "max_topup",
      "wallet_topup_presets",
      "topup_bonus_rules",
      "wallet_transfer_enabled",
      "wallet_transfer_min",
      "wallet_transfer_daily_max",
      "payment_expire_minutes",
      "payment_method_rules",
    ],
    groups: ["wallet"],
  },
  { key: "card", keys: ["receipt_duplicate_block", "reviewed_receipt_cleanup", "reject_reasons"], prefixes: ["card_"] },
  { key: "gateways", keys: ["gateway_vpn_off_reminder"], groups: ["gateways"], prefixes: ["zarinpal_", "stars_", "nowpayments_", "plisio_"] },
  { key: "crypto", groups: ["crypto"] },
  { key: "referral", prefixes: ["referral_", "start_gift_"] },
  { key: "games", keys: ["lottery_enabled"], prefixes: ["wheel_"], groups: ["games"] },
  { key: "loyalty", keys: ["loyalty_enabled", "loyalty_tiers", "club_tiers"], groups: ["loyalty"] },
  { key: "discount", prefixes: ["catalog_discount_"] },
  { key: "resellers", groups: ["resellers"] },
  { key: "reports", groups: ["reports"] },
  { key: "business", groups: ["business"], keys: ["auto_replies"] },
  { key: "tickets", groups: ["tickets"] },
];

const NAMED = new Map<string, string>();
for (const feature of FEATURES) for (const key of feature.keys ?? []) NAMED.set(key, feature.key);

/** The feature an option belongs to: named first, then by prefix, then by its server group. */
export function featureOf(key: string, group: string): string {
  if (group === "growth" && key.endsWith("_coupon_percent")) return "discount";
  if (key === "club_unit") return "loyalty";
  const named = NAMED.get(key);
  if (named) return named;
  for (const feature of FEATURES) if ((feature.prefixes ?? []).some((prefix) => key.startsWith(prefix))) return feature.key;
  for (const feature of FEATURES) if ((feature.groups ?? []).includes(group)) return feature.key;
  return "other";
}

/** The server's groups regathered by feature, in the order of FEATURES; "other" last, if any. */
export function byFeature<T extends { key: string }>(groups: Record<string, T[]>): Record<string, T[]> {
  const out: Record<string, T[]> = {};
  for (const [group, items] of Object.entries(groups)) {
    for (const item of items) (out[featureOf(item.key, group)] ??= []).push(item);
  }
  const ordered: Record<string, T[]> = {};
  for (const feature of [...FEATURES.map((f) => f.key), "other"]) if (out[feature]) ordered[feature] = out[feature];
  return ordered;
}
