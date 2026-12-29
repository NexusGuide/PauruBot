, sold AS (
    SELECT (o.completed_at AT TIME ZONE $4)::date AS day, o.kind, o.amount,
           coalesce(nullif(p.title,''),ap.title) AS plan,
           o.kind IN ('account_purchase','account_renew','account_gb','account_users','account_days') AS account
    FROM orders o CROSS JOIN period
    JOIN customers c ON c.id=o.customer_id AND c.shop_id=o.shop_id AND NOT c.is_test
    LEFT JOIN plans p ON p.shop_id=o.shop_id AND p.id=o.plan_id
    LEFT JOIN account_plans ap ON ap.shop_id=o.shop_id AND ap.id::text=o.params->>'account_plan_id'
    WHERE o.shop_id=$1 AND ($5::bigint IS NULL OR o.customer_id IN (SELECT customer_id FROM scope)) AND o.status='completed' AND o.completed_at>=lo AND o.completed_at<hi
), daily AS (
    SELECT day,count(*) AS orders,sum(amount) AS amount FROM sold GROUP BY day
), buckets AS (
    SELECT plan,kind,count(*) AS orders,sum(amount) AS amount FROM sold GROUP BY plan,kind
), providers AS (
    SELECT p.provider,count(*) AS payments,sum(p.amount) AS amount
    FROM payments p CROSS JOIN period
    JOIN customers c ON c.id=p.customer_id AND c.shop_id=p.shop_id AND NOT c.is_test
    WHERE $5::bigint IS NULL AND p.shop_id=$1 AND p.status='paid' AND p.paid_at>=lo AND p.paid_at<hi GROUP BY p.provider
), previous AS (
    SELECT count(*) AS orders,coalesce(sum(o.amount),0) AS amount
    FROM orders o CROSS JOIN period
    JOIN customers c ON c.id=o.customer_id AND c.shop_id=o.shop_id AND NOT c.is_test
    WHERE o.shop_id=$1 AND ($5::bigint IS NULL OR o.customer_id IN (SELECT customer_id FROM scope)) AND o.status='completed' AND o.completed_at>=lo-(hi-lo) AND o.completed_at<lo
)
SELECT jsonb_build_object(
    'days',coalesce((SELECT jsonb_agg(d ORDER BY day) FROM daily d),'[]'),
    'plans',coalesce((SELECT jsonb_agg(b ORDER BY amount DESC,kind,plan) FROM buckets b),'[]'),
    'providers',coalesce((SELECT jsonb_agg(p ORDER BY provider) FROM providers p),'[]'),
    'previous',(SELECT to_jsonb(p) FROM previous p),
    'totals',jsonb_build_object('orders',count(*),'amount',coalesce(sum(amount),0)),
    'breakdown',jsonb_build_object(
        'accounts',jsonb_build_object('orders',count(*) FILTER(WHERE account),'amount',coalesce(sum(amount) FILTER(WHERE account),0)),
        'services',jsonb_build_object('orders',count(*) FILTER(WHERE NOT account),'amount',coalesce(sum(amount) FILTER(WHERE NOT account),0))
    )
) FROM sold
