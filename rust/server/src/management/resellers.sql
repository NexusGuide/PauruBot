WITH groups AS (
 SELECT id,title,discount_percent,min_topup,max_active_services,is_active,hidden_panel_ids
 FROM reseller_groups WHERE shop_id=$1
), profiles AS (
 SELECT p.id,p.customer_id,p.group_id,p.permissions,p.is_active,p.expires_at,p.max_purchases_per_day,
 p.parent_id,p.discount_override,p.max_subresellers,p.billing_mode,p.gb_price,p.hourly_price,
 p.credit_limit,p.billing_debt,p.last_billed_at,p.low_balance_threshold,p.max_active_services,p.max_total_gb,
 p.suspended_at,p.suspend_reason,p.created_at,{label} AS customer,c.telegram_id,coalesce(a.balance,0) AS balance,
 greatest(0,least(100,coalesce(p.discount_override,g.discount_percent,0))) AS discount_percent,
 p.is_active AND (p.expires_at IS NULL OR p.expires_at>now()) AS is_current
 FROM reseller_profiles p JOIN customers c ON c.id=p.customer_id AND c.shop_id=$1
 LEFT JOIN groups g ON g.id=p.group_id AND g.is_active
 LEFT JOIN ledger_accounts a ON a.shop_id=$1 AND a.customer_id=p.customer_id
 WHERE p.shop_id=$1
), applications AS (
 SELECT a.id,a.customer_id,{label} AS customer,a.text,a.created_at
 FROM reseller_applications a JOIN customers c ON c.id=a.customer_id AND c.shop_id=$1
 WHERE a.shop_id=$1 AND a.status='pending'
)
SELECT json_build_object('groups',coalesce((SELECT json_agg(g ORDER BY id) FROM groups g),'[]'::json),
 'profiles',coalesce((SELECT json_agg(p ORDER BY id DESC) FROM profiles p),'[]'::json),
 'applications',coalesce((SELECT json_agg(a ORDER BY id) FROM applications a),'[]'::json))
