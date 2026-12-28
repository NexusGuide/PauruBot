{scope}, selected AS (
    SELECT {fields} FROM services s WHERE s.shop_id=$1 AND s.id=$3
      AND ($2 IS NULL OR s.customer_id IN (SELECT customer_id FROM scope))
), base AS (
    SELECT coalesce((SELECT 'https://'||host FROM shop_domains
        WHERE shop_id=$1 AND for_links AND status='ok' LIMIT 1),nullif($4::text,'')) url
)
SELECT (to_jsonb(s)-'sub_token') || jsonb_build_object('panel',p.name,'customer',{customer},
    'branded_url',base.url||'/s/'||nullif(s.sub_token,'')),
    CASE WHEN nullif(h.bot_username,'') IS NOT NULL AND NOT s.is_trial AND s.status<>'deleted'
        AND (p.national_mode OR p.kind IS DISTINCT FROM 'ibsng')
        AND (p.options::jsonb->'allow_renewals') IS DISTINCT FROM 'false'::jsonb
        THEN 'https://t.me/'||ltrim(h.bot_username,'@')||'?start=renew_'||s.id END
FROM selected s CROSS JOIN base JOIN shops h ON h.id=$1
LEFT JOIN customers c ON c.shop_id=$1 AND c.id=s.customer_id
LEFT JOIN panels p ON p.shop_id=$1 AND p.id=s.panel_id
