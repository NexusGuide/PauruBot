, cohort AS (
    SELECT c.id,c.created_at,c.phone FROM customers c CROSS JOIN period
    WHERE c.shop_id=$1 AND ($5::bigint IS NULL OR c.id IN (SELECT customer_id FROM scope)) AND c.telegram_id>0 AND NOT c.is_test AND c.created_at>=lo AND c.created_at<hi
), purchases AS (
    SELECT o.customer_id,count(*) AS n,min(o.completed_at) AS first_at
    FROM orders o JOIN cohort c ON c.id=o.customer_id
    WHERE o.shop_id=$1 AND ($5::bigint IS NULL OR o.customer_id IN (SELECT customer_id FROM scope)) AND o.status='completed' AND o.amount>0 AND o.kind<>'trial' GROUP BY o.customer_id
), trials AS (
    SELECT DISTINCT g.customer_id FROM trial_grants g JOIN cohort c ON c.id=g.customer_id
    WHERE g.shop_id=$1 AND g.status='issued'
)
SELECT jsonb_build_object('steps', jsonb_build_array(
    jsonb_build_object('key','joined','count',count(*)),
    jsonb_build_object('key','phone','count',count(c.phone)),
    jsonb_build_object('key','trial','count',count(t.customer_id)),
    jsonb_build_object('key','first_purchase','count',count(p.customer_id)),
    jsonb_build_object('key','repeat','count',count(*) FILTER(WHERE p.n>=2))
), 'days_to_first',percentile_cont(0.5) WITHIN GROUP (ORDER BY extract(epoch FROM p.first_at-c.created_at)/86400))
FROM cohort c LEFT JOIN purchases p ON p.customer_id=c.id LEFT JOIN trials t ON t.customer_id=c.id
