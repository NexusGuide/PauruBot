SELECT s.id::bigint FROM wheel_spins w
 JOIN services s ON s.shop_id=w.shop_id AND s.customer_id=w.customer_id
 JOIN panels p ON p.id=s.panel_id AND p.shop_id=s.shop_id
 WHERE w.shop_id=$1 AND w.customer_id=$2 AND w.id=$3 AND s.id>$4
 AND coalesce(w.delivery->>'order_id','') IN ('','0','false')
 AND (coalesce(w.delivery->>'deadline','') IN ('','0') OR
 CASE WHEN (w.delivery->>'deadline') ~ '^[0-9]+$' THEN (w.delivery->>'deadline')::numeric>floor(extract(epoch from now())) ELSE false END)
 AND s.status='active' AND NOT s.is_trial AND coalesce(s.disabled_reason,'')=''
 AND coalesce(s.pause_state->>'until','') IN ('','0','false') AND p.is_active AND NOT p.national_mode
 AND p.kind NOT IN ('mikrotik','ibsng') AND (s.expire_at IS NULL OR s.expire_at>now())
 AND ((w.kind='days' AND s.expire_at IS NOT NULL) OR (w.kind='volume' AND s.data_limit<>0))
