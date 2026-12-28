{scope}, filtered AS NOT MATERIALIZED (
    SELECT * FROM services s WHERE s.shop_id=$1
      AND ($2 IS NULL OR s.customer_id IN (SELECT customer_id FROM scope))
      AND CASE WHEN $3::text IS NULL THEN s.status<>'deleted' ELSE s.status=$3 END
      AND ($4::bigint IS NULL OR s.panel_id=$4)
      AND ($5::bigint IS NULL OR s.customer_id=$5)
      AND ($6::bigint IS NULL OR s.plan_id=$6)
      AND CASE $7::text
          WHEN 'permanent' THEN cleanup_exempt
          WHEN 'temporary' THEN NOT cleanup_exempt AND keep_until>now()
          WHEN 'held' THEN cleanup_exempt OR keep_until>now()
          WHEN 'normal' THEN NOT cleanup_exempt AND (keep_until IS NULL OR keep_until<=now())
          ELSE true END
      AND ($8::text IS NULL OR panel_username ILIKE $8 ESCAPE '!' OR label ILIKE $8 ESCAPE '!')
      AND ($9::text IS NULL OR sub_token=$9
           OR subscription_url LIKE '%/'||replace($9,'_','!_') ESCAPE '!'
           OR subscription_url LIKE '%/'||replace($9,'_','!_')||'/' ESCAPE '!'
           OR subscription_url LIKE '%/'||replace($9,'_','!_')||'?%' ESCAPE '!')
), page AS (
    SELECT {fields}
    FROM filtered s ORDER BY {sort} LIMIT $10 OFFSET $11
), base AS (
    SELECT coalesce((SELECT 'https://'||host FROM shop_domains
        WHERE shop_id=$1 AND for_links AND status='ok' LIMIT 1),nullif($12::text,'')) url
)
SELECT (SELECT count(*) FROM filtered),coalesce(json_agg(
    (to_jsonb(s)-'sub_token') || jsonb_build_object('panel',p.name,'customer',{customer},
    'branded_url',base.url||'/s/'||nullif(s.sub_token,'')) ORDER BY {sort}),'[]'::json)
FROM page s CROSS JOIN base
LEFT JOIN customers c ON c.shop_id=$1 AND c.id=s.customer_id
LEFT JOIN panels p ON p.shop_id=$1 AND p.id=s.panel_id
