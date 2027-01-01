-- Only explicitly public columns and options may leave the panel store.
WITH loads AS (
    SELECT panel_id, count(*) AS load
    FROM services WHERE shop_id=$1 AND status <> 'deleted'
    GROUP BY panel_id
), checks AS (
    SELECT c.panel_id,
           round(100 * avg(c.ok::int) FILTER (WHERE c.checked_at >= now()-interval '24 hours'), 2) AS day,
           round(100 * avg(c.ok::int), 2) AS week
    FROM panel_checks c JOIN panels p ON p.id=c.panel_id
    WHERE p.shop_id=$1 AND c.checked_at >= now()-interval '168 hours'
    GROUP BY c.panel_id
), public_panels AS (
    SELECT p.id, p.name, p.kind, p.base_url, p.username, p.location_id, p.capacity, p.username_method, p.username_prefix, p.is_active, p.is_healthy, p.health_checked_at, p.health_error, p.allow_private_address, p.created_at, p.updated_at,
       coalesce((SELECT jsonb_object_agg(key,value)
         FROM jsonb_each(p.options::jsonb) WHERE key IN (
          'allow_renewals', 'allow_trials', 'configuration', 'flow',
          'group', 'group_ids', 'guard_version', 'inbound_id',
          'inbounds', 'legacy_paths', 'limit_ip', 'profile',
          'proxies', 'renew_resets_usage', 'sell_extra_days', 'sell_extra_volume',
          'service_ids', 'squad_ids', 'sub_base_url', 'sync_concurrency',
          'template_id', 'template_user', 'timeout', 'trial_daily_quota',
          'trial_days', 'trial_gb', 'trial_group_ids', 'trial_hours',
          'trial_inbound_id', 'trial_inbounds', 'trial_mb', 'trial_service_ids',
          'trial_squad_ids'
       )), '{}') AS options,
       coalesce(p.options->>'api_token_enc','') <> '' AS has_api_token,
       coalesce(p.tls_cert_pem,'') <> '' AS tls_pinned,
       coalesce(p.webhook_secret_enc,'') <> '' AS webhook_enabled,
       coalesce(p.stats::jsonb,'{}') AS stats, p.stats_at, p.down_since,
       coalesce(l.load,0) AS load,
       jsonb_build_object('day',c.day,'week',c.week) AS uptime
    FROM panels p
    LEFT JOIN loads l ON l.panel_id=p.id
    LEFT JOIN checks c ON c.panel_id=p.id
    WHERE p.shop_id=$1
)
SELECT to_jsonb(t) FROM public_panels t ORDER BY t.id
