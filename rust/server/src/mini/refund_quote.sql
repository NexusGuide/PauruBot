SELECT jsonb_build_object(
 'amount',o.amount,
 'remaining',extract(epoch FROM s.expire_at - now()),
 'days',coalesce(nullif(p.days,0),
    CASE WHEN o.params#>>'{custom,days}' ~ '^[0-9]{1,9}$'
         THEN nullif((o.params#>>'{custom,days}')::integer,0) END,sp.days,0),
 'credited',(SELECT e.amount FROM ledger_entries e
    JOIN ledger_accounts a ON a.id=e.account_id AND a.shop_id=o.shop_id AND a.customer_id=o.customer_id
    JOIN ledger_journals j ON j.id=e.journal_id AND j.shop_id=o.shop_id
    WHERE j.idempotency_key='order:'||o.id||':cashback' LIMIT 1))
FROM orders o
JOIN services s ON s.id=o.service_id AND s.shop_id=o.shop_id AND s.customer_id=o.customer_id
LEFT JOIN plans p ON p.id=o.plan_id AND p.shop_id=o.shop_id
LEFT JOIN plans sp ON sp.id=s.plan_id AND sp.shop_id=s.shop_id
WHERE o.shop_id=$1 AND o.customer_id=$2 AND o.service_id=$3 AND o.status='completed'
 AND o.kind IN ('purchase','renew','upgrade') AND o.amount>0
 AND NOT EXISTS (SELECT FROM reseller_profiles r WHERE r.shop_id=$1 AND r.customer_id=$2 AND r.billing_mode IN ('usage','hourly'))
ORDER BY o.completed_at DESC,o.id DESC LIMIT 1
