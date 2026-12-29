WITH window_start AS (SELECT now()-make_interval(days=>$2::int) AS since),
events AS (
    SELECT c.referrer_id AS id, count(*) AS invited,0 AS qualified,0 AS commission,0 AS claims
    FROM customers c CROSS JOIN window_start
    WHERE c.shop_id=$1 AND c.referrer_id IS NOT NULL AND ($2=0 OR c.created_at>=since)
    GROUP BY c.referrer_id
    UNION ALL
    SELECT c.referrer_id,0,count(DISTINCT c.id),0,0
    FROM customers c JOIN orders o ON o.customer_id=c.id AND o.shop_id=c.shop_id CROSS JOIN window_start
    WHERE c.shop_id=$1 AND c.referrer_id IS NOT NULL AND NOT c.is_banned
        AND o.status='completed' AND o.amount>0 AND ($2=0 OR o.created_at>=since)
    GROUP BY c.referrer_id
    UNION ALL
    SELECT a.customer_id,0,0,sum(e.amount),0 FROM ledger_accounts a
    JOIN ledger_entries e ON e.account_id=a.id JOIN ledger_journals j ON j.id=e.journal_id CROSS JOIN window_start
    WHERE a.shop_id=$1 AND a.kind='wallet' AND a.customer_id IS NOT NULL AND e.amount>0
        AND j.idempotency_key LIKE 'referral:%' AND ($2=0 OR j.created_at>=since)
    GROUP BY a.customer_id
    UNION ALL
    SELECT customer_id,0,0,0,count(*) FROM referral_claims CROSS JOIN window_start
    WHERE shop_id=$1 AND ($2=0 OR created_at>=since) GROUP BY customer_id
), totals AS (
    SELECT id,sum(invited) AS invited,sum(qualified) AS qualified,sum(commission) AS commission,sum(claims) AS config_claims
    FROM events GROUP BY id
), leaders AS (
    SELECT row_number() OVER (ORDER BY invited DESC,commission DESC,qualified DESC,id) AS rank,*
    FROM totals ORDER BY rank LIMIT $3
), items AS (
    SELECT l.rank,l.id AS customer_id,l.invited,l.qualified,l.commission,l.config_claims,c.username,c.telegram_id,
        coalesce('@'||nullif(c.username,''),nullif(c.first_name,''),c.telegram_id::text) AS name
    FROM leaders l JOIN customers c ON l.id=c.id AND c.shop_id=$1
)
SELECT jsonb_build_object('items',coalesce((SELECT jsonb_agg(i ORDER BY rank) FROM items i),'[]'),
    'summary',jsonb_build_object('total_invited',coalesce(sum(invited),0),'total_qualified',coalesce(sum(qualified),0),
        'total_commission',coalesce(sum(commission),0),'total_config_claims',coalesce(sum(config_claims),0))) FROM totals
