WITH parent AS (
 SELECT p.id,p.customer_id,p.max_subresellers,
 greatest(0,least(100,coalesce(p.discount_override,g.discount_percent,0))) AS discount
 FROM reseller_profiles p LEFT JOIN reseller_groups g ON g.id=p.group_id AND g.shop_id=p.shop_id AND g.is_active
 WHERE p.shop_id=$1 AND p.id=$2 AND p.parent_id IS NULL AND p.is_active
 AND (p.expires_at IS NULL OR p.expires_at>now())
), children AS (
 SELECT r.id,r.customer_id,r.discount_override,r.is_active,r.expires_at,r.created_at,
 {label} AS customer,c.telegram_id,
 greatest(0,least(100,coalesce(r.discount_override,g.discount_percent,0))) AS discount_percent,
 coalesce(a.balance,0) AS balance
 FROM reseller_profiles r JOIN parent p ON p.id=r.parent_id
 JOIN customers c ON c.id=r.customer_id AND c.shop_id=$1
 LEFT JOIN reseller_groups g ON g.id=r.group_id AND g.shop_id=$1 AND g.is_active
 LEFT JOIN ledger_accounts a ON a.shop_id=$1 AND a.customer_id=r.customer_id AND a.kind='wallet'
 WHERE r.shop_id=$1
), attributed AS (
 SELECT o.id,o.amount,ch.id AS profile FROM children ch
 JOIN shops h ON h.reseller_profile_id=ch.id
 JOIN orders o ON o.shop_id=h.id
 WHERE o.status='completed' AND o.completed_at>=now()-interval '30 days'
 UNION ALL
 SELECT o.id,o.amount,ch.id FROM children ch JOIN orders o ON o.customer_id=ch.customer_id
 WHERE o.status='completed' AND o.completed_at>=now()-interval '30 days'
 AND NOT EXISTS(SELECT FROM shops h JOIN children x ON x.id=h.reseller_profile_id WHERE h.id=o.shop_id)
), earnings AS (
 SELECT j.reference_id AS order_id,sum(e.amount) AS commission
 FROM ledger_journals j JOIN ledger_entries e ON e.journal_id=j.id
 JOIN ledger_accounts a ON a.id=e.account_id JOIN parent p ON p.customer_id=a.customer_id
 WHERE j.kind='commission' AND j.reference_type='order' AND j.reference_id IN (SELECT id FROM attributed)
 GROUP BY j.reference_id
), stats AS (
 SELECT o.profile,count(*) AS orders_month,sum(o.amount) AS sales_month,sum(e.commission) AS commission_month
 FROM attributed o LEFT JOIN earnings e ON e.order_id=o.id GROUP BY o.profile
), items AS (
 SELECT ch.*,coalesce(s.orders_month,0) AS orders_month,coalesce(s.sales_month,0) AS sales_month,
 coalesce(s.commission_month,0) AS commission_month
 FROM children ch LEFT JOIN stats s ON s.profile=ch.id
)
SELECT json_build_object('max_discount',p.discount,'limit',p.max_subresellers,
 'total_commission_month',coalesce((SELECT sum(commission_month) FROM items),0),
 'items',coalesce((SELECT json_agg(i ORDER BY id) FROM items i),'[]'::json)) FROM parent p
