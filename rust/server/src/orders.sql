WITH profile AS (
    SELECT id,customer_id FROM reseller_profiles WHERE shop_id=$1 AND id=$8::bigint
      AND is_active AND (expires_at IS NULL OR expires_at>now())
), scope AS (
    SELECT customer_id FROM profile
    UNION ALL SELECT r.customer_id FROM reseller_profiles r JOIN profile p ON p.id=r.parent_id WHERE r.shop_id=$1
), filtered AS NOT MATERIALIZED (
    SELECT * FROM orders WHERE shop_id=$1
      AND ($2::bigint IS NULL OR id=$2) AND ($3::bigint IS NULL OR customer_id=$3)
      AND ($4::text IS NULL OR status=$4)
      AND ($5::text IS NULL OR ($5='accounts')=(kind IN ('account_purchase','account_renew','account_gb','account_days','account_users')))
      AND ($8 IS NULL OR customer_id IN (SELECT customer_id FROM scope))
), page AS (
    SELECT o.*,
        CASE WHEN btrim(params->>'account_id') ~ '^[1-9][0-9]{0,17}$' THEN (params->>'account_id')::bigint END AS aid,
        CASE WHEN btrim(params->>'account_plan_id') ~ '^[1-9][0-9]{0,17}$' THEN (params->>'account_plan_id')::bigint END AS apid
    FROM filtered o ORDER BY {sort} LIMIT $6 OFFSET $7
)
SELECT (SELECT count(*) FROM filtered),coalesce(json_agg(o ORDER BY {sort}),'[]'::json)
FROM (
    SELECT b.id,b.customer_id,b.kind,b.status,b.plan_id,b.service_id,b.base_price,b.reseller_discount,
        b.code_discount,b.amount,b.source,b.error,b.created_at,b.paid_at,b.completed_at,
        {customer} AS customer,coalesce(p.title,ap.title,fp.title) AS plan,
        b.aid AS account_id,coalesce(a.username,nullif(b.params->>'username','')) AS account_username,
        coalesce(nullif(s.label,''),s.panel_username) AS service_username,
        coalesce(pa.name,ps.name,pp.name) AS panel,
        json_build_object('renew',b.params->'renew','gb',b.params->'gb','extra_gb',b.params->'extra_gb',
            'days',b.params->'days','extra_days',b.params->'extra_days','users',b.params->'users') AS spec
    FROM page b JOIN customers c ON c.shop_id=b.shop_id AND c.id=b.customer_id
    LEFT JOIN plans p ON p.shop_id=b.shop_id AND p.id=b.plan_id
    LEFT JOIN account_plans ap ON ap.shop_id=b.shop_id AND ap.id=b.apid
    LEFT JOIN panel_accounts a ON a.shop_id=b.shop_id AND a.customer_id=b.customer_id AND a.id=b.aid
    LEFT JOIN account_plans fp ON fp.shop_id=b.shop_id AND fp.id=a.plan_id
    LEFT JOIN services s ON s.shop_id=b.shop_id AND s.customer_id=b.customer_id AND s.id=b.service_id
    LEFT JOIN panels pa ON pa.shop_id=b.shop_id AND pa.id=a.panel_id
    LEFT JOIN panels ps ON ps.shop_id=b.shop_id AND ps.id=s.panel_id
    LEFT JOIN panels pp ON pp.shop_id=b.shop_id AND pp.id=ap.panel_id
) o
