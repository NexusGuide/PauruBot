SELECT json_build_object(
 'kind',o.kind,'expired',o.status<>'pending' OR coalesce(o.expires_at<=now(),false),
 'national',o.params->'national','amount',o.amount,'service',s.id,'status',s.status,'plan',p.id,
 'allowed',NOT s.is_trial AND p.renewable AND p.delivery<>'stock' AND (p.panel_id IS NULL OR p.panel_id=s.panel_id)
     AND (b.national_mode OR b.kind<>'ibsng') AND (b.options->'allow_renewals')::jsonb IS DISTINCT FROM 'false'::jsonb,
 'busy',EXISTS(SELECT FROM orders x WHERE x.service_id=s.id AND x.id<>o.id AND x.status IN ('paid','provisioning')
    AND x.kind IN ('renew','upgrade','extra_volume','extra_days','move')),
 'mode',p.renew_mode,'panel_reset',b.options->'renew_resets_usage',
 'cfg',(SELECT jsonb_object_agg(key,value) FROM shop_settings WHERE shop_id=o.shop_id AND key IN ('renew_mode','renew_resets_usage')),
 'quota',s.data_limit,'used',s.used_bytes,'gb',p.data_gb,'expiry',s.expire_at,
 'carry',CASE WHEN o.params->>'queued_start_at' ~ '[0-9](Z|[+-][0-9]{2}:?[0-9]{2})$'
    AND pg_input_is_valid(o.params->>'queued_start_at','timestamp with time zone')
    THEN s.expire_at IS NULL OR (o.params->>'queued_start_at')::timestamptz<s.expire_at ELSE false END,
 'fresh',CASE WHEN p.days>0 THEN date_trunc('second',now())+make_interval(days=>p.days) END,
 'extended',CASE WHEN p.days>0 THEN greatest(s.expire_at,date_trunc('second',now()))+make_interval(days=>p.days) END)
FROM orders o LEFT JOIN services s ON s.id=o.service_id AND s.shop_id=o.shop_id AND s.customer_id=o.customer_id
LEFT JOIN plans p ON p.id=o.plan_id LEFT JOIN panels b ON b.id=s.panel_id
WHERE o.shop_id=$1 AND o.customer_id=$2 AND o.id=$3
