-- A single pass over recent orders feeds the calendar, rolling buckets and totals.
-- Join catalog metadata only after aggregating by plan, never across shop boundaries.
WITH bounds AS (
    SELECT now()-($2::int*$3::int)*interval '1 second' AS start_at,
           now()-(2*$2::int*$3::int)*interval '1 second' AS previous_at
), stats AS (
    SELECT completed_at::date AS day,
           floor(extract(epoch FROM completed_at-start_at)/$3::int)::int AS slot,
           plan_id, count(*) AS orders, sum(amount) AS revenue,
           sum(amount) FILTER (WHERE completed_at>=now()-interval '1 day') AS today,
           sum(amount) FILTER (WHERE completed_at>=now()-interval '7 days') AS week,
           sum(amount) FILTER (WHERE completed_at>=now()-interval '30 days') AS month,
           count(*) FILTER (WHERE completed_at>=now()-interval '30 days') AS month_count,
           sum(amount) FILTER (WHERE completed_at>=previous_at AND completed_at<start_at) AS previous,
           sum(amount) FILTER (WHERE completed_at>=start_at) AS selected,
           grouping(plan_id) AS no_plan
    FROM orders CROSS JOIN bounds
    WHERE shop_id=$1 AND status='completed' AND completed_at<now()
      AND completed_at>=least(previous_at,now()-interval '30 days')
    GROUP BY GROUPING SETS ((1),(2),(3),())
), categories_by_amount AS (
    SELECT coalesce(c.title,'—') AS name,sum(s.selected) AS revenue
    FROM stats s LEFT JOIN plans p ON p.shop_id=$1 AND p.id=s.plan_id
    LEFT JOIN categories c ON c.shop_id=$1 AND c.id=p.category_id
    WHERE s.no_plan=0 AND s.selected IS NOT NULL GROUP BY coalesce(c.title,'—')
)
SELECT json_build_object(
    'customers',customers.total,'customers_today',customers.today,
    'active_services',(SELECT count(*) FROM services WHERE shop_id=$1 AND status='active'),
    'revenue_today',coalesce(t.today,0),'revenue_week',coalesce(t.week,0),
    'revenue_month',coalesce(t.month,0),'orders_month',t.month_count,
    'previous_revenue',coalesce(t.previous,0),
    'series',(SELECT json_agg(json_build_object(
        'day',current_date-i,'revenue',coalesce(s.revenue,0),'orders',coalesce(s.orders,0)) ORDER BY i DESC)
        FROM generate_series(0,29) i LEFT JOIN stats s ON s.day=current_date-i),
    'range_series',(SELECT json_agg(json_build_object(
        'bucket',to_char(start_at+((i+1)*$3::int)*interval '1 second',
            CASE WHEN $3=3600 THEN 'YYYY-MM-DD"T"HH24:MI' ELSE 'YYYY-MM-DD' END),
        'revenue',coalesce(s.revenue,0),'orders',coalesce(s.orders,0)) ORDER BY i)
        FROM bounds CROSS JOIN generate_series(0,$2-1) i LEFT JOIN stats s ON s.slot=i),
    'categories',coalesce((SELECT json_agg(c ORDER BY revenue DESC,name) FROM categories_by_amount c),'[]'::json),
    'panels',coalesce((SELECT json_agg(json_build_object(
        'id',id,'name',name,'kind',kind,'active',is_active,'healthy',is_healthy,
        'checked_at',health_checked_at) ORDER BY id) FROM panels WHERE shop_id=$1),'[]'::json)
)
FROM stats t CROSS JOIN (
    SELECT count(*) AS total,count(*) FILTER (WHERE created_at>=now()-interval '1 day') AS today
    FROM customers WHERE shop_id=$1 AND telegram_id>0
) customers WHERE t.day IS NULL AND t.slot IS NULL AND t.no_plan=1
