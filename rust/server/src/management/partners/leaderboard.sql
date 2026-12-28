WITH balances AS (/* balances */),
bots AS (
 SELECT c.*,s.title,s.bot_username FROM partner_bot_configs c
 JOIN shops s ON s.id=c.shop_id AND s.parent_id=c.parent_shop_id WHERE c.parent_shop_id=$1
), sales AS (
 SELECT l.shop_id,
 count(*) FILTER(WHERE status='earned') orders_30d,
 count(*) FILTER(WHERE status='reversed') reversals,
 sum(sale_amount) FILTER(WHERE status='earned') gross_30d,
 sum(partner_share) FILTER(WHERE status='earned') partner_share_30d,
 sum(sale_amount) FILTER(WHERE status='earned' AND created_at>=now()-interval '7 days') current_week,
 sum(sale_amount) FILTER(WHERE status='earned' AND created_at>=now()-interval '14 days'
   AND created_at<now()-interval '7 days') prior_week
 FROM partner_order_ledger l WHERE parent_shop_id=$1 AND created_at>=now()-interval '30 days' GROUP BY l.shop_id
), users_by_panel AS (
 SELECT s.shop_id,s.panel_id,count(*) active_users,count(*) FILTER(WHERE s.status='active') live
 FROM services s JOIN bots b USING(shop_id) WHERE s.status IN ('active','on_hold') GROUP BY s.shop_id,s.panel_id
), gb AS (
 SELECT shop_id,panel_id,sum(data_gb) sold_gb FROM partner_order_ledger
 WHERE parent_shop_id=$1 AND status='earned' GROUP BY shop_id,panel_id
), usage AS (
 SELECT p.shop_id,p.id binding_id,p.parent_panel_id,coalesce(u.active_users,0) active_users,p.max_users,
 coalesce(round(u.active_users*100.0/nullif(p.max_users,0),1),0) user_pct,coalesce(g.sold_gb,0) sold_gb,
 round(p.data_limit_bytes/1073741824.0,1) gb_limit,
 coalesce(round(g.sold_gb*107374182400.0/nullif(p.data_limit_bytes,0),1),0) gb_pct,
 greatest(50,least(99,coalesce(nullif(b.panel_quota_warn_pct,0),80))) threshold
 FROM partner_panel_bindings p JOIN bots b USING(shop_id)
 LEFT JOIN users_by_panel u ON u.shop_id=p.shop_id AND u.panel_id=p.child_panel_id
 LEFT JOIN gb g ON g.shop_id=p.shop_id AND g.panel_id=p.child_panel_id
 WHERE p.is_active AND p.child_panel_id IS NOT NULL
), alerts AS (
 SELECT shop_id,jsonb_agg(to_jsonb(u)-'threshold' ORDER BY binding_id) quota_alerts
 FROM usage u WHERE greatest(user_pct,gb_pct)>=threshold GROUP BY shop_id
), trials AS (
 SELECT t.shop_id,count(*) n FROM trial_grants t JOIN bots USING(shop_id)
 WHERE t.created_at>=now()-interval '30 days' GROUP BY t.shop_id
), support AS (
 SELECT t.shop_id,count(*) n FROM tickets t JOIN bots USING(shop_id) WHERE t.status<>'closed' GROUP BY t.shop_id
), stats AS (
 SELECT b.shop_id,b.title,b.bot_username,b.hold_sales,coalesce(orders_30d,0) orders_30d,
 coalesce(gross_30d,0) gross_30d,coalesce(partner_share_30d,0) partner_share_30d,
 greatest(0,gross_30d-partner_share_30d) net_parent_30d,coalesce(a.live,0) active_services,
 (summary->>'remaining_payable')::numeric remaining_payable,(summary->>'pending_share')::numeric pending_share,
 coalesce(round(100.0*reversals/greatest(1,orders_30d+reversals),1),0) refund_rate,
 coalesce(t.n,0) trials_30d,round(coalesce(t.n,0)::numeric/greatest(1,orders_30d),2) trial_ratio,
 coalesce(h.n,0) open_tickets,coalesce(quota_alerts,'[]') quota_alerts,
 array_remove(ARRAY[
 CASE WHEN prior_week>=500000 AND coalesce(current_week,0)<floor(prior_week*0.6) THEN 'sales_drop' END,
 CASE WHEN reversals>=3 AND round(100.0*reversals/greatest(1,orders_30d+reversals),1)>=10 THEN 'high_refunds' END,
 CASE WHEN b.trial_auto_paused OR (b.trial_ratio_min_trials>0 AND b.trial_ratio_max_per_sale>0 AND
 t.n>=b.trial_ratio_min_trials AND t.n>greatest(1,orders_30d)*b.trial_ratio_max_per_sale) THEN 'trial_abuse' END,
 CASE WHEN h.n>=5 THEN 'high_tickets' END,
 CASE WHEN quota_alerts IS NOT NULL THEN 'panel_quota_80' END],NULL) risks
 FROM bots b JOIN balances USING(shop_id) LEFT JOIN sales USING(shop_id)
 LEFT JOIN (SELECT shop_id,sum(live) live FROM users_by_panel GROUP BY shop_id) a USING(shop_id)
 LEFT JOIN trials t USING(shop_id) LEFT JOIN support h USING(shop_id) LEFT JOIN alerts USING(shop_id)
)
SELECT jsonb_build_object('items',coalesce(jsonb_agg(to_jsonb(s) ORDER BY gross_30d DESC,orders_30d DESC,shop_id),'[]'),
 'totals',jsonb_build_object('partners_count',count(*),'gross_30d',coalesce(sum(gross_30d),0),
 'net_parent_30d',coalesce(sum(net_parent_30d),0),'unpaid_available',coalesce(sum(remaining_payable),0),
 'unpaid_pending',coalesce(sum(pending_share),0),'risk_count',count(*) FILTER(WHERE cardinality(risks)>0),
 'pending_applications',(SELECT count(*) FROM partner_applications WHERE parent_shop_id=$1 AND status='pending'),
 'pending_payout_requests',(SELECT count(*) FROM partner_payout_requests WHERE parent_shop_id=$1 AND status='pending'),
 'open_partner_tickets',(SELECT count(*) FROM partner_tickets WHERE parent_shop_id=$1 AND status='open'))) FROM stats s
