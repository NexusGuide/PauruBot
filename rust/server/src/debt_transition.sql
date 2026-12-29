-- Profile already locked by the wallet transaction. Never lift manual holds.
WITH changed AS (
 UPDATE reseller_profiles SET suspended_at=CASE WHEN $2 THEN now() END,
 suspend_reason=CASE WHEN $2 THEN 'debt' END
 WHERE id=$1 AND (($2 AND suspended_at IS NULL)
 OR (NOT $2 AND suspended_at IS NOT NULL AND suspend_reason='debt'))
 RETURNING id,shop_id,customer_id,billing_debt,credit_limit
), audit AS (
 INSERT INTO audit_log(shop_id,actor_type,action,entity,entity_id,after,created_at,correlation_id)
 SELECT shop_id,'system',CASE WHEN $2 THEN 'reseller.suspend_auto' ELSE 'reseller.resume_auto' END,
 'reseller_profile',id,json_build_object('debt',billing_debt,'credit_limit',credit_limit),now(),$3::text
 FROM changed
), work AS (
 SELECT c.shop_id,'bulk' AS queue,'service' AS kind,
 jsonb_build_object('service_id',s.id,'action',CASE WHEN $2 THEN 'disable' ELSE 'enable' END,
 'reason','reseller') AS payload,
 concat('reseller:',s.id,CASE WHEN $2 THEN ':off:' ELSE ':on:' END,$4::bigint) AS dedupe
 FROM changed c JOIN services s ON s.shop_id=c.shop_id AND s.customer_id=c.customer_id
 WHERE ($2 AND s.status IN ('active','on_hold','limited'))
 OR (NOT $2 AND s.status='disabled' AND s.disabled_reason='reseller')
 UNION ALL
 SELECT shop_id,'notify','reseller_notice',jsonb_build_object('profile_id',id) ||
 CASE WHEN $2 THEN '{"notice":"suspended","reason":"debt"}'::jsonb
 ELSE '{"notice":"resumed"}'::jsonb END,
 concat('reseller:',id,CASE WHEN $2 THEN ':suspended:' ELSE ':resumed:' END,$4::bigint)
 FROM changed
)
INSERT INTO jobs(shop_id,queue,kind,payload,status,attempts,max_attempts,dedupe_key,run_at,created_at,updated_at)
SELECT shop_id,queue,kind,payload || jsonb_strip_nulls(jsonb_build_object('_cid',$3::text)),
 'queued',0,8,dedupe,now(),now(),now() FROM work
