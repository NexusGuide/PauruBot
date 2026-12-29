WITH profile AS (
 SELECT id,customer_id,billing_debt FROM reseller_profiles
 WHERE shop_id=$1 AND id=$2 AND (NOT $3 OR (is_active AND (expires_at IS NULL OR expires_at>now())))
), wallet AS (
 SELECT a.id,a.balance FROM ledger_accounts a JOIN profile p ON a.customer_id=p.customer_id
 WHERE a.shop_id=$1 AND a.kind='wallet'
), entries AS (
 SELECT e.id,e.created_at AS at,0 AS priority,jsonb_build_object('type','ledger','at',e.created_at,
 'kind',j.kind,'amount',e.amount,'balance_after',e.balance_after,'memo',j.memo,
 'reference_type',j.reference_type,'reference_id',j.reference_id) AS item
 FROM wallet w JOIN ledger_entries e ON e.account_id=w.id
 JOIN ledger_journals j ON j.id=e.journal_id AND j.shop_id=$1 ORDER BY e.id DESC LIMIT 100
), audits AS (
 SELECT a.id,a.created_at AS at,1 AS priority,
 jsonb_build_object('type','audit','at',a.created_at,'kind',a.action) ||
 CASE WHEN $3 THEN '{}'::jsonb ELSE jsonb_build_object('actor_type',a.actor_type,
 'actor_id',a.actor_id,'before',a.before,'after',a.after) END AS item
 FROM audit_log a JOIN profile p ON (a.entity='reseller_profile' AND a.entity_id=p.id)
 OR (a.entity='customer' AND a.entity_id=p.customer_id)
 WHERE a.shop_id=$1 ORDER BY a.id DESC LIMIT 100
), history AS (
 SELECT * FROM entries UNION ALL SELECT * FROM audits ORDER BY at DESC,priority,id DESC LIMIT 100
)
SELECT coalesce((SELECT balance FROM wallet),0),p.billing_debt,
 (SELECT greatest(0,-sum(e.amount))::bigint FROM ledger_accounts a
 JOIN ledger_entries e ON e.account_id=a.id JOIN ledger_journals j ON j.id=e.journal_id
 WHERE a.customer_id=p.customer_id AND a.shop_id=$1 AND j.shop_id=$1
 AND e.created_at>=now()-interval '7 days' AND j.kind IN ('charge','usage','membership','refund')),
 coalesce((SELECT json_agg(item ORDER BY at DESC,priority,id DESC) FROM history),'[]'::json)
FROM profile p
