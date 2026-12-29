WITH customer AS (
    SELECT {customer_fields} FROM customers c WHERE c.shop_id=$1 AND c.id=$2
), links AS (
    SELECT coalesce((SELECT 'https://'||host FROM shop_domains WHERE shop_id=$1 AND for_links AND status='ok' LIMIT 1),nullif($3::text,'')) url
), services_for_customer AS (
    SELECT {service_fields},p.name AS panel,{customer_label} AS customer,
           links.url||'/s/'||nullif(s.sub_token,'') AS branded_url
    FROM services s JOIN customer c ON s.customer_id=c.id CROSS JOIN links
    LEFT JOIN panels p ON p.shop_id=s.shop_id AND p.id=s.panel_id WHERE s.shop_id=$1
), trial AS (
    SELECT g.status,g.generation,g.panel_id,p.name AS panel,g.created_at
    FROM trial_grants g LEFT JOIN panels p ON p.id=g.panel_id AND p.shop_id=g.shop_id
    WHERE g.shop_id=$1 AND g.customer_id=$2 ORDER BY g.id DESC LIMIT 1
), rep AS (
    SELECT r.id,r.group_id,g.title AS group_title,r.is_active AS active,
           coalesce(r.discount_override,g.discount_percent,0) AS discount_percent,r.billing_mode,
           coalesce(r.credit_limit,0) AS credit_limit,coalesce(r.billing_debt,0) AS billing_debt,
           r.max_active_services,r.suspended_at,r.suspend_reason
    FROM reseller_profiles r LEFT JOIN reseller_groups g ON g.shop_id=r.shop_id AND g.id=r.group_id
    WHERE r.shop_id=$1 AND r.customer_id=$2
), recent_payments AS (
    SELECT id,provider,status,amount,purpose,order_id,created_at,paid_at FROM payments
    WHERE shop_id=$1 AND customer_id=$2 ORDER BY id DESC LIMIT 30
), recent_tickets AS (
    SELECT id,subject,status,source,created_at,updated_at FROM tickets
    WHERE shop_id=$1 AND customer_id=$2 ORDER BY id DESC LIMIT 20
), wallet AS (
    SELECT id,balance FROM ledger_accounts WHERE shop_id=$1 AND customer_id=$2
), entries AS (
    SELECT e.id,e.amount,e.balance_after,j.kind,j.memo,e.created_at AS at
    FROM wallet w JOIN ledger_entries e ON e.account_id=w.id JOIN ledger_journals j ON j.id=e.journal_id
    WHERE j.shop_id=$1 ORDER BY e.id DESC LIMIT 30
)
SELECT jsonb_build_object(
    'customer',to_jsonb(c),
    'indicators',CASE WHEN $4::bool THEN jsonb_build_object(
        'days',greatest(0,floor(extract(epoch FROM now()-c.created_at)/86400)),
        'rejected',(SELECT count(*) FROM payments WHERE shop_id=$1 AND customer_id=$2 AND provider='card'
            AND status='failed' AND failure_reason='rejected'
            AND (receipt_file_id IS NOT NULL OR receipt_text IS NOT NULL OR receipt_sha256 IS NOT NULL))) END,
    'balance',coalesce((SELECT balance FROM wallet),0),
    'total_spent',(SELECT coalesce(sum(amount),0) FROM orders WHERE shop_id=$1 AND customer_id=$2 AND status='completed' AND amount>0),
    'referrals',(SELECT count(*) FROM customers WHERE shop_id=$1 AND referrer_id=$2),
    'reseller',(SELECT to_jsonb(r) FROM rep r),
    'trial',(SELECT to_jsonb(t) FROM trial t),
    'services',coalesce((SELECT jsonb_agg(to_jsonb(s)-'sub_token' ORDER BY id DESC) FROM services_for_customer s),'[]'),
    'payments',coalesce((SELECT jsonb_agg(p ORDER BY id DESC) FROM recent_payments p),'[]'),
    'payments_total',(SELECT count(*) FROM payments WHERE shop_id=$1 AND customer_id=$2),
    'tickets',coalesce((SELECT jsonb_agg(t ORDER BY id DESC) FROM recent_tickets t),'[]'),
    'ledger',coalesce((SELECT jsonb_agg(e ORDER BY id DESC) FROM entries e),'[]')
) FROM customer c
