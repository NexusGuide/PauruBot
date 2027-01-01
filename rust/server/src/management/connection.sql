-- Bound historical work per panel with the panel_checks(panel_id, checked_at) index.
WITH metrics AS (
    SELECT c.panel_id,
           round(100 * avg(c.ok::int) FILTER (WHERE c.checked_at >= now()-interval '24 hours'), 2) AS day,
           round(100 * avg(c.ok::int), 2) AS week,
           round((avg(c.latency_ms) FILTER (WHERE c.ok AND c.checked_at >= now()-interval '24 hours'))::float8) AS latency_avg
    FROM panel_checks c JOIN panels p ON p.id=c.panel_id
    WHERE p.shop_id=$1 AND c.checked_at >= now()-interval '168 hours'
    GROUP BY c.panel_id
), rows AS (
    SELECT p.id, p.name, p.kind, l.title AS location, p.is_active AS active,
           p.national_mode, p.is_healthy AS healthy, p.health_error AS error,
           p.health_checked_at AS checked_at, p.down_since,
           h.latency_ms, m.latency_avg,
           jsonb_build_object('day',m.day,'week',m.week) AS uptime,
           coalesce(h.history,'[]') AS history, coalesce(n.nodes,'[]') AS nodes
    FROM panels p
    LEFT JOIN locations l ON l.id=p.location_id AND l.shop_id=p.shop_id
    LEFT JOIN metrics m ON m.panel_id=p.id
    CROSS JOIN LATERAL (
        SELECT jsonb_agg(jsonb_build_object('at',checked_at,'ok',ok,'ms',latency_ms)
                         ORDER BY checked_at,id) AS history,
               (array_agg(latency_ms ORDER BY checked_at DESC,id DESC) FILTER (WHERE ok))[1] AS latency_ms
        FROM (SELECT id,checked_at,ok,latency_ms FROM panel_checks WHERE panel_id=p.id
              ORDER BY checked_at DESC,id DESC LIMIT 48) recent
    ) h
    CROSS JOIN LATERAL (
        SELECT jsonb_agg(jsonb_build_object(
            'name', left(coalesce(nullif(node->>'name',''),nullif(node->>'id',''),'?'),64),
            'status', left(coalesce(nullif(node->>'status',''),'unknown'),32),
            'ok', coalesce(lower(node->>'status') IN ('connected','online','healthy'),false),
            'message', left(nullif(node->>'message',''),200)
        ) ORDER BY seq) AS nodes
        FROM jsonb_array_elements(CASE WHEN jsonb_typeof(p.stats::jsonb->'nodes')='array'
              THEN p.stats::jsonb->'nodes' ELSE '[]' END) WITH ORDINALITY AS a(node,seq)
        WHERE jsonb_typeof(node)='object'
    ) n
    WHERE p.shop_id=$1
)
SELECT jsonb_build_object('panels',coalesce(jsonb_agg(to_jsonb(r) ORDER BY r.id),'[]'),'at',now())
FROM rows r
