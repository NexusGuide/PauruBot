WITH trials AS (
    SELECT customer_id,min(created_at) AS trial_at FROM services
    WHERE shop_id=$1 AND is_trial IS TRUE GROUP BY customer_id
), conversions AS MATERIALIZED (
    SELECT t.*,EXISTS (
        SELECT FROM orders o WHERE o.shop_id=$1 AND o.customer_id=t.customer_id
        AND o.status='completed' AND o.amount>0
        AND o.kind IN ('purchase','renew','upgrade','account_purchase','account_renew')
    ) AS bought
    FROM trials t JOIN customers c ON c.shop_id=$1 AND c.id=t.customer_id
), page AS (
    SELECT * FROM conversions WHERE $2::boolean IS NULL OR bought=$2
    ORDER BY trial_at DESC, customer_id DESC LIMIT $3
)
SELECT count(*),count(*) FILTER(WHERE bought),
    (SELECT coalesce(json_agg(json_build_object(
        'customer',json_build_object('id',c.id,'name',{customer},'username',c.username,'banned',c.is_banned),
        'trial_at',p.trial_at,'bought',p.bought) ORDER BY p.trial_at DESC,c.id DESC),'[]'::json)
     FROM page p JOIN customers c ON c.shop_id=$1 AND c.id=p.customer_id)
FROM conversions
