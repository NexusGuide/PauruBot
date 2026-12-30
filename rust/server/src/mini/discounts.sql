WITH private AS (
 SELECT id FROM discount_codes WHERE shop_id=$1 AND customer_id=$2 AND is_active
 AND (expires_at IS NULL OR expires_at>now()) AND (max_uses IS NULL OR used_count<max_uses)
 ORDER BY id DESC LIMIT 20
), candidates AS (
 SELECT id,false sticky FROM private
 UNION ALL
 SELECT code_id,true FROM sticky_discounts WHERE customer_id=$2 AND (expires_at IS NULL OR expires_at>now())
), checked AS (
 SELECT d.*,c.sticky attached,
 CASE WHEN NOT d.is_active THEN 'discount_invalid'
 WHEN d.starts_at>now() THEN 'discount_not_started'
 WHEN d.expires_at<=now() THEN 'discount_expired'
 WHEN d.used_count>=d.max_uses THEN 'discount_used_up' END precondition,
 (jsonb_array_length(d.plan_ids::jsonb)>0 OR jsonb_array_length(d.account_plan_ids::jsonb)>0) restricted,
 CASE WHEN d.per_customer_limit>0 AND
 (SELECT count(*) FROM discount_redemptions r WHERE r.code_id=d.id AND r.customer_id=$2)>=d.per_customer_limit
 THEN 'discount_already_used'
 WHEN d.first_purchase_only AND EXISTS(SELECT FROM orders o WHERE o.customer_id=$2 AND o.shop_id=$1
 AND o.status IN ('paid','provisioning','completed') AND (o.amount>0 OR o.code_discount>0))
 THEN 'discount_first_purchase_only' END usage_error
 FROM candidates c JOIN discount_codes d ON d.id=c.id
 WHERE d.shop_id=$1 AND (d.customer_id IS NULL OR d.customer_id=$2)
), visible AS (
 SELECT DISTINCT ON (id) * FROM checked
 WHERE attached OR precondition='discount_not_started' OR restricted OR (min_amount<=1000000000000 AND usage_error IS NULL)
 ORDER BY id,attached
)
SELECT json_build_object('code',code,'kind',kind,'value',value,'max_discount',nullif(max_discount,0),
 'min_amount',min_amount,'expires_at',expires_at,'first_purchase_only',first_purchase_only,'sticky',attached,
 'fits',null,'saving',null,'reason',CASE WHEN $3::bigint IS NOT NULL THEN coalesce(precondition,
 CASE WHEN restricted AND NOT (plan_ids::jsonb @> jsonb_build_array($4::bigint)) THEN 'discount_wrong_plan'
 WHEN min_amount>$3 THEN 'discount_min_amount' ELSE usage_error END) END)
FROM visible ORDER BY attached DESC,id DESC
