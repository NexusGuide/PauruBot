WITH candidates AS (
 SELECT id,customer_id,kind,status,plan_id,service_id,base_price,reseller_discount,code_discount,
        amount,source,error,created_at,paid_at,completed_at,params
 FROM orders WHERE shop_id=$1 AND (status='failed' OR
    (status IN ('paid','provisioning') AND updated_at<now()-interval '15 minutes'))
 ORDER BY id DESC LIMIT 400
)
SELECT coalesce(jsonb_agg(to_jsonb(t)-'params' ORDER BY id DESC),'[]'::jsonb)
FROM (
 SELECT * FROM candidates
 WHERE NOT CASE WHEN status='paid' AND params->>'queued'='true'
    AND pg_input_is_valid(params->>'queued_until','timestamptz')
    THEN (params->>'queued_until')::timestamptz > now() ELSE false END
 ORDER BY id DESC LIMIT 200
) t
