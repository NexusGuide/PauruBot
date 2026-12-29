, spent AS (
    SELECT c.id AS customer_id, coalesce('@'||nullif(c.username,''),nullif(c.first_name,''),c.telegram_id::text) AS customer,
           c.telegram_id, count(*) AS orders,sum(o.amount) AS spent,max(o.completed_at) AS last_order
    FROM customers c JOIN orders o ON o.customer_id=c.id AND o.shop_id=c.shop_id CROSS JOIN period
    WHERE o.shop_id=$1 AND ($5::bigint IS NULL OR o.customer_id IN (SELECT customer_id FROM scope)) AND NOT c.is_test AND o.status='completed' AND o.completed_at>=lo AND o.completed_at<hi
    GROUP BY c.id ORDER BY spent DESC,orders DESC,c.id LIMIT $6
), top AS (
    SELECT s.*,coalesce((SELECT sum(p.amount) FROM payments p CROSS JOIN period
        WHERE p.customer_id=s.customer_id AND p.shop_id=$1 AND p.status='paid' AND p.purpose='topup'
        AND p.paid_at>=lo AND p.paid_at<hi),0) AS topped_up,
        EXISTS(SELECT FROM reseller_profiles r WHERE r.shop_id=$1 AND r.customer_id=s.customer_id
            AND r.is_active AND (r.expires_at IS NULL OR r.expires_at>now())) AS is_reseller
    FROM spent s
)
SELECT jsonb_build_object('items',coalesce(jsonb_agg(t ORDER BY spent DESC,orders DESC,customer_id),'[]')) FROM top t
