WITH matched AS NOT MATERIALIZED (
 SELECT c.id,c.telegram_id,c.username,c.first_name,c.phone,c.locale,c.is_banned,c.ban_reason,
 c.tags,c.note,c.color,c.risk,c.card_trust,c.hidden_panel_ids,c.created_at,c.last_seen_at,
 c.blocked_bot_at,c.referrer_id,c.is_test
 FROM customers c WHERE c.shop_id=$1
 AND ($2::text IS NULL OR c.username ILIKE $2 ESCAPE '!' OR c.first_name ILIKE $2 ESCAPE '!'
 OR c.phone ILIKE $2 ESCAPE '!' OR c.telegram_id=$3 OR c.id=$3)
 AND ($4::boolean IS NULL OR c.is_banned=$4)
 AND ($5::text IS NULL OR c.tags::jsonb @> jsonb_build_array($5::text))
 AND ($6::text IS NULL OR c.risk=$6) AND ($7::text IS NULL OR c.color=$7)
 AND ($8::text IS NULL OR CASE WHEN $8 IN ('active','ending') THEN
   EXISTS (SELECT FROM services s WHERE s.shop_id=$1 AND s.customer_id=c.id AND s.status='active'
     AND ($8='active' OR s.expire_at<=now()+interval '3 days'))
   OR EXISTS (SELECT FROM panel_accounts a WHERE a.shop_id=$1 AND a.customer_id=c.id AND a.status='active'
     AND ($8='active' OR a.expire_at<=now()+interval '3 days'))
 ELSE ($8='buyers')=EXISTS(SELECT FROM orders o WHERE o.shop_id=$1 AND o.customer_id=c.id AND o.status='completed') END)
), page AS MATERIALIZED (
 SELECT * FROM matched c ORDER BY {sort} LIMIT $9 OFFSET $10
), svc AS (
 SELECT customer_id,count(*) n,min(expire_at) expiry FROM services
 WHERE shop_id=$1 AND status='active' AND customer_id IN (SELECT id FROM page) GROUP BY customer_id
), acc AS (
 SELECT customer_id,count(*) n,min(expire_at) expiry FROM panel_accounts
 WHERE shop_id=$1 AND status='active' AND customer_id IN (SELECT id FROM page) GROUP BY customer_id
)
SELECT json_build_object('total',(SELECT count(*) FROM matched),'items',coalesce(
 json_agg(to_jsonb(c)||jsonb_build_object('active_services',coalesce(s.n,0),'active_accounts',coalesce(a.n,0),
 'next_expiry',least(s.expiry,a.expiry),'balance',coalesce(w.balance,0)) ORDER BY {sort}),'[]'::json))
FROM page c LEFT JOIN svc s ON s.customer_id=c.id LEFT JOIN acc a ON a.customer_id=c.id
LEFT JOIN ledger_accounts w ON w.shop_id=$1 AND w.kind='wallet' AND w.customer_id=c.id
