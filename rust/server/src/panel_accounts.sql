SELECT coalesce(json_agg(page ORDER BY id DESC),'[]') FROM (
    SELECT a.id,a.customer_id,a.panel_id,a.plan_id,a.username,a.data_limit,a.max_users,a.expire_at,
           a.status,a.used_bytes,a.users_count,a.panel_status,a.synced_at,a.note,a.created_at,
           {customer} AS customer,c.telegram_id,p.title AS plan,h.name AS panel,
           coalesce(a.auto_renew::jsonb NOT IN ('null','{}','[]','false','0','""'),false) AS auto_renew
    FROM panel_accounts a
    JOIN customers c ON c.shop_id=a.shop_id AND c.id=a.customer_id
    LEFT JOIN account_plans p ON p.shop_id=a.shop_id AND p.id=a.plan_id
    LEFT JOIN panels h ON h.shop_id=a.shop_id AND h.id=a.panel_id
    WHERE a.shop_id=$1 AND ($2::bigint IS NULL OR a.customer_id=$2)
      AND ($8::bigint IS NULL OR a.id=$8)
      AND ($3::text IS NULL OR a.status=$3)
      AND ($4::text IS NULL OR a.username ILIKE $4 ESCAPE '!'
           OR c.username ILIKE $4 ESCAPE '!' OR c.telegram_id=$5)
    ORDER BY a.id DESC LIMIT $6 OFFSET $7
) page
