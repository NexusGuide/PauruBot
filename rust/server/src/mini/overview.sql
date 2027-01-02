WITH cfg AS (
 SELECT coalesce(jsonb_object_agg(key,value),'{}') d FROM shop_settings WHERE shop_id=$1
 AND key IN ('own_sales_paused','own_sales_hold','own_bot_expires_at','card_accounts','trial_enabled',
 'trial_gb','trial_days','trial_daily_quota','renew_mode','renew_resets_usage','extras_enabled',
 'extra_gb_price','extra_day_price','extra_gb_min','extra_day_min','extra_gb_max','extra_day_max')
)
SELECT jsonb_build_object(
 'title',s.title,'bot_username',s.bot_username,'main_bot',parent.bot_username,
 'account',CASE WHEN a.id IS NOT NULL THEN jsonb_build_object('username',a.username,'status',a.status,
 'data_limit',a.data_limit,'used_bytes',a.used_bytes,'users_count',a.users_count,'max_users',a.max_users,'expire_at',a.expire_at) END,
 'paused',coalesce(d->>'own_sales_paused',''),'hold',coalesce(d->'own_sales_hold','false'::jsonb),
 'expires_at',nullif(d->>'own_bot_expires_at',''),'partner',null,
 'figures',jsonb_build_object(
 'sales_today',(SELECT count(*) FROM orders WHERE shop_id=$1 AND status='completed' AND completed_at>=now()-interval '24 hours'),
 'customers',(SELECT count(*) FROM customers WHERE shop_id=$1),
 'active_services',(SELECT count(*) FROM services WHERE shop_id=$1 AND status='active'),
 'pending_receipts',(SELECT count(*) FROM payments WHERE shop_id=$1 AND (
 (status='verifying' AND (provider='card' OR coalesce(meta->>'late_tx','')<>''))
 OR (status='disputed' AND (failure_reason='rial_order_mismatch' OR
 (coalesce(meta->>'disputed_tx','')<>'' AND meta->>'disputed_amount' ~ '^0*[1-9][0-9]*$')))))),
 'plans',(SELECT jsonb_build_object('active',count(*) FILTER(WHERE is_active),'total',count(*)) FROM plans WHERE shop_id=$1)
),d,coalesce((SELECT options::jsonb FROM panels WHERE shop_id=$1 ORDER BY id LIMIT 1),'{}')
FROM shops s CROSS JOIN cfg LEFT JOIN shops parent ON parent.id=s.parent_id
LEFT JOIN panel_accounts a ON a.id=s.own_account_id AND a.shop_id=s.parent_id
WHERE s.id=$1
