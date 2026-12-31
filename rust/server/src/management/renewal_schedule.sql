WITH inputs AS (
    SELECT s.status, s.expire_at,
           coalesce(s.data_limit > 0 AND s.used_bytes >= s.data_limit,false) AS exhausted,
           o.params::jsonb AS options, statement_timestamp() AS t,
           CASE WHEN o.params->>'queued_start_at' ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}[T ][0-9]{2}:[0-9]{2}(:[0-9]{2}([.][0-9]+)?)?(Z|[+-][0-9]{2}:?[0-9]{2})$'
                     AND pg_input_is_valid(o.params->>'queued_start_at','timestamp with time zone')
                THEN (o.params->>'queued_start_at')::timestamptz END AS custom,
           EXISTS(SELECT FROM shop_settings WHERE shop_id=o.shop_id AND key='renew_queue_when_active' AND value::jsonb='true') AS enabled
    FROM orders o JOIN services s ON s.id=o.service_id AND s.shop_id=o.shop_id AND s.customer_id=o.customer_id
    WHERE o.id=$1 AND o.kind='renew'
), targets AS (
    SELECT *, CASE WHEN options @> '{"follow_expiry":true}' AND expire_at IS NOT NULL THEN expire_at ELSE custom END AS target,
           options @> '{"volume_only":true}' AS volume, t+interval '5 minutes' AS cutoff
    FROM inputs
), schedule AS (
    SELECT volume AND status <> 'limited' AND NOT exhausted AS pause,
           CASE
             WHEN volume OR NOT enabled OR options->>'stock_plan_id' IS NOT NULL THEN NULL
             WHEN options @> '{"combined_start":true}' AND custom IS NOT NULL THEN
                 CASE WHEN status NOT IN ('limited','expired') AND NOT exhausted THEN least(custom,expire_at) END
             WHEN target IS NOT NULL AND options @> '{"fixed_start":true}' THEN target
             WHEN target<=cutoff THEN NULL
             WHEN status='active' AND (exhausted OR expire_at<=cutoff) THEN NULL
             WHEN status='active' THEN least(target,expire_at)
             ELSE target
           END AS due,t
    FROM targets
)
SELECT pause,CASE WHEN due>t THEN due::text END FROM schedule
