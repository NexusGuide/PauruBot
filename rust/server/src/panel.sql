WITH current_service AS (
 SELECT id,coalesce($5::bigint,data_limit) AS quota,
 CASE WHEN $5 IS NULL THEN expire_at ELSE $6::text::timestamptz END AS expiry,
 $10::text IS NOT NULL AND $11::text::timestamptz IS NOT NULL AND
 (sub_fetched_at IS NULL OR ($11::text::timestamptz>sub_fetched_at AND
 (sub_client IS DISTINCT FROM $10 OR $11::text::timestamptz>=sub_fetched_at+interval '10 minutes'))) AS seen
 FROM services WHERE shop_id=$1 AND id=$2 AND status<>'deleted' FOR UPDATE
)
UPDATE services s SET
 used_bytes=$3::bigint,data_limit=c.quota,expire_at=c.expiry,
 online_at=coalesce($7::text::timestamptz,s.online_at),
 subscription_url=coalesce($8::text,s.subscription_url),
 panel_data=coalesce(s.panel_data::jsonb,'{}') || $9::jsonb,
 alerts_sent=CASE WHEN s.status='on_hold' AND s.used_bytes=0 AND s.online_at IS NULL
 THEN (coalesce(s.alerts_sent::jsonb,'{}') || '{"_waiting_connection":true}')::json ELSE s.alerts_sent END,
 sub_client=CASE WHEN c.seen THEN $10 ELSE s.sub_client END,
 sub_fetched_at=CASE WHEN c.seen THEN $11::text::timestamptz ELSE s.sub_fetched_at END,
 pause_state=CASE WHEN NOT $12::boolean AND coalesce(s.pause_state->>'until','') NOT IN ('','0','false')
 THEN NULL ELSE s.pause_state END,
 disabled_reason=CASE WHEN $12 THEN s.disabled_reason ELSE $13::text END,
 status=CASE WHEN $13 IS NOT NULL THEN 'disabled' WHEN $4::text<>'active' THEN $4
 WHEN c.quota>0 AND $3>=c.quota THEN 'limited'
 WHEN c.expiry<=statement_timestamp() THEN 'expired' ELSE 'active' END,
 synced_at=statement_timestamp(),updated_at=statement_timestamp()
FROM current_service c WHERE s.id=c.id AND s.shop_id=$1
