WITH page AS (
 SELECT d.id,d.code,d.kind,d.value,d.max_discount,d.min_amount,d.max_uses,d.used_count,
 d.per_customer_limit,d.plan_ids,d.account_plan_ids,d.first_purchase_only,d.sticky,
 d.starts_at,d.expires_at,d.is_active,d.note,d.created_at,c.telegram_id customer_telegram_id
 FROM discount_codes d LEFT JOIN customers c ON c.shop_id=d.shop_id AND c.id=d.customer_id
 WHERE d.shop_id=$1 ORDER BY d.id DESC LIMIT $2 OFFSET $3
), totals AS (
 SELECT count(*) n FROM discount_codes WHERE shop_id=$1
), stats AS (
 SELECT r.code_id, count(*) completed, sum(o.amount) sales, sum(r.amount) savings,
 count(DISTINCT o.customer_id) buyers
 FROM discount_redemptions r
 JOIN orders o ON o.shop_id=$1 AND o.id=r.order_id AND o.status='completed'
 JOIN discount_codes d ON d.id=r.code_id AND d.shop_id=$1
 WHERE r.shop_id=$1 AND $4::boolean
 GROUP BY GROUPING SETS ((r.code_id),())
)
SELECT jsonb_build_object('total',n,'items',(
 SELECT coalesce(jsonb_agg(to_jsonb(p)||CASE WHEN $4 THEN jsonb_build_object('performance',
 jsonb_build_object('completed',coalesce(s.completed,0),'sales',coalesce(s.sales,0)))
 ELSE '{}'::jsonb END ORDER BY p.id DESC),'[]'::jsonb)
 FROM page p LEFT JOIN stats s ON s.code_id=p.id
)) || CASE WHEN $4 THEN jsonb_build_object('summary',jsonb_build_object(
 'used',used,'unused',n-used,'completed',completed,'sales',coalesce(sales,0),
 'average',coalesce(floor(sales/nullif(completed,0)),0),'savings',coalesce(savings,0),'buyers',buyers))
 ELSE '{}'::jsonb END
FROM totals CROSS JOIN (SELECT count(code_id) used FROM stats) a CROSS JOIN stats WHERE code_id IS NULL
