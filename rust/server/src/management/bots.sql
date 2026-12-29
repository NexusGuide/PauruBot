WITH bots AS (
    SELECT s.id,s.reseller_profile_id,s.own_account_id,s.own_owner_customer_id,s.own_mode,s.status,
        s.bot_token_enc IS NOT NULL AS connected,s.title,s.bot_username,s.created_at
    FROM shops s WHERE s.parent_id=$1 AND
        (s.reseller_profile_id IS NOT NULL OR s.own_account_id IS NOT NULL OR s.own_mode='partner_panels')
), settings AS (
    SELECT shop_id,jsonb_object_agg(key,value) AS cfg FROM shop_settings
    WHERE shop_id IN (SELECT id FROM bots) AND key IN ('own_sales_paused','own_sales_hold','own_bot_expires_at','resale_blocked','child_bot_features')
    GROUP BY shop_id
), sales AS (
    SELECT shop_id,count(*) AS orders,sum(amount) AS revenue FROM orders
    WHERE shop_id IN (SELECT id FROM bots) AND status='completed' AND completed_at>=now()-interval '30 days' GROUP BY shop_id
), clients AS (
    SELECT shop_id,count(*) AS customers FROM customers WHERE shop_id IN (SELECT id FROM bots) GROUP BY shop_id
), active AS (
    SELECT shop_id,count(*) AS total FROM services WHERE shop_id IN (SELECT id FROM bots) AND status='active' GROUP BY shop_id
)
SELECT jsonb_build_object(
    'shop_id',s.id,'title',s.title,'bot_username',s.bot_username,'created_at',s.created_at,
    'kind',CASE WHEN pc.shop_id IS NOT NULL THEN 'partner' WHEN s.own_account_id IS NOT NULL THEN 'own' ELSE 'reseller' END,
    'state',CASE WHEN pc.hold_sales THEN 'held' WHEN cfg->>'resale_blocked'='true' THEN 'blocked'
        WHEN s.status<>'active' OR NOT s.connected THEN 'stopped' WHEN cfg->>'own_sales_hold'='true' THEN 'held'
        WHEN coalesce(cfg->>'own_sales_paused','')<>'' THEN 'paused' ELSE 'selling' END,
    'paused',coalesce(cfg->>'own_sales_paused',''),'expires_at',nullif(cfg->>'own_bot_expires_at',''),
    'profile_id',r.id,'account',CASE WHEN a.id IS NOT NULL THEN jsonb_build_object('id',a.id,'username',a.username,'status',a.status) END,
    'owner',CASE WHEN c.id IS NOT NULL THEN jsonb_build_object('id',c.id,'username',c.username,'name',{label}) END,
    'customers',coalesce(cl.customers,0),'active_services',coalesce(ac.total,0),'orders_month',coalesce(o.orders,0),
    'revenue_month',coalesce(o.revenue,0),'custom_features_count',(SELECT count(*) FROM unnest($2::text[]) k
        WHERE jsonb_typeof(cfg->'child_bot_features'->k)='boolean'))
FROM bots s
LEFT JOIN settings t ON t.shop_id=s.id
LEFT JOIN sales o ON o.shop_id=s.id
LEFT JOIN clients cl ON cl.shop_id=s.id
LEFT JOIN active ac ON ac.shop_id=s.id
LEFT JOIN reseller_profiles r ON r.id=s.reseller_profile_id AND r.shop_id=$1
LEFT JOIN panel_accounts a ON a.id=s.own_account_id AND a.shop_id=$1
LEFT JOIN customers c ON c.id=coalesce(r.customer_id,a.customer_id,s.own_owner_customer_id) AND c.shop_id=$1
LEFT JOIN partner_bot_configs pc ON s.own_mode='partner_panels' AND pc.shop_id=s.id AND pc.parent_shop_id=$1
ORDER BY s.id DESC
