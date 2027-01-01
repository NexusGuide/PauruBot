WITH store AS (
 SELECT s.id, CASE WHEN s.reseller_profile_id IS NOT NULL THEN coalesce(s.parent_id,s.id) ELSE s.id END AS owner,
        s.reseller_profile_id AS seller,
        (SELECT coalesce(jsonb_object_agg(key,value),'{}') FROM shop_settings
         WHERE shop_id=s.id AND key IN ('custom_buy_enabled','custom_panel_id','custom_location_id',
          'custom_min_gb','custom_max_gb','custom_min_days','custom_max_days','custom_gb_price','custom_day_price',
          'custom_base_price','catalog_discount_percent','catalog_discount_until','catalog_discount_category_ids',
          'panel_fx_pricing','usdt_rate','resale_prices','resale_markup_percent','location_show_prefix','location_prefixes')) AS cfg
 FROM shops s WHERE s.id=$1
), parties AS (
 SELECT c.id,c.shop_id,c.hidden_panel_ids, r.id AS rid, r.parent_id,
        g.hidden_panel_ids AS hidden,CASE WHEN g.is_active AND r.parent_id IS NULL THEN g.id END AS gid,
        CASE WHEN r.id IS NULL THEN greatest(0,least(50,c.tier_percent))
             ELSE greatest(0,least(100,coalesce(r.discount_override,CASE WHEN g.is_active THEN g.discount_percent END,0))) END AS pct
 FROM customers c JOIN store s ON c.shop_id IN(s.owner,s.id)
 LEFT JOIN reseller_profiles r ON r.customer_id=c.id AND r.shop_id=c.shop_id AND r.is_active AND (r.expires_at IS NULL OR r.expires_at>now())
 LEFT JOIN reseller_groups g ON g.id=r.group_id AND g.shop_id=c.shop_id
 WHERE (c.id=$2 AND c.shop_id=s.id) OR r.id=s.seller OR r.id IN (
 SELECT parent_id FROM reseller_profiles WHERE shop_id IN (s.id,s.owner) AND (customer_id=$2 OR id=s.seller))
), scope AS (
 SELECT s.*,c.pct,c.rid IS NOT NULL AS reseller,
        jsonb_build_array(to_jsonb(c),to_jsonb(parent),to_jsonb(seller),to_jsonb(upstream)) AS profiles,
        coalesce(c.hidden_panel_ids::jsonb,'[]')||coalesce(c.hidden::jsonb,'[]')||
        coalesce(seller.hidden_panel_ids::jsonb,'[]')||coalesce(seller.hidden::jsonb,'[]') AS hidden
 FROM store s JOIN parties c ON c.shop_id=s.id AND c.id=$2
 LEFT JOIN parties parent ON parent.rid=c.parent_id AND parent.shop_id=c.shop_id
 LEFT JOIN parties seller ON seller.rid=s.seller AND seller.shop_id=s.owner
 LEFT JOIN parties upstream ON upstream.rid=seller.parent_id AND upstream.shop_id=s.owner
), open_categories AS (
 SELECT c.id,c.sort,CASE WHEN p.id IS NULL THEN c.title ELSE p.title||' › '||c.title END AS title
 FROM categories c JOIN store s ON c.shop_id=s.owner
 LEFT JOIN categories p ON p.shop_id=c.shop_id AND p.id=c.parent_id
 WHERE c.is_active AND (c.parent_id IS NULL OR p.is_active)
), visible AS (
 SELECT p.id,p.delivery,p.title,p.description,p.days,p.data_gb,p.price,p.category_id,
        coalesce(p.location_id,a.location_id) AS location_id,p.panel_id,p.renewable,p.on_hold,
        nullif(p.button_style->>'emoji','') AS emoji,nullif(p.button_style->>'badge','') AS badge,p.sort
 FROM scope s JOIN plans p ON p.shop_id=s.owner
 LEFT JOIN panels a ON a.id=p.panel_id AND a.shop_id=s.owner
 WHERE p.is_active AND (p.category_id IS NULL OR p.category_id IN (SELECT id FROM open_categories))
 AND (p.audience='all' OR p.audience=CASE WHEN s.reseller THEN 'resellers' ELSE 'customers' END)
 AND (p.panel_id IS NULL OR NOT EXISTS(SELECT FROM jsonb_array_elements_text(s.hidden) h WHERE h=p.panel_id::text))
 AND CASE WHEN p.delivery='stock' THEN EXISTS(SELECT FROM stock_items WHERE plan_id=p.id AND status='available')
     WHEN p.panel_id IS NULL THEN EXISTS(SELECT FROM panels WHERE shop_id=s.owner AND is_active AND NOT national_mode AND location_id=p.location_id)
     ELSE a.is_active AND (NOT a.national_mode OR EXISTS(
       SELECT FROM plans target JOIN stock_items i ON i.plan_id=target.id AND i.status='available'
       WHERE target.shop_id=s.owner AND target.id=p.national_stock_plan_id AND target.is_active AND target.delivery='stock')) END
)
SELECT jsonb_build_object('cfg',s.cfg,'profiles',s.profiles,'pct',s.pct,
 'sale',CASE WHEN nullif(s.cfg->>'catalog_discount_until','') IS NULL THEN true
 WHEN pg_input_is_valid(s.cfg->>'catalog_discount_until','timestamptz') THEN (s.cfg->>'catalog_discount_until')::timestamptz>now() ELSE false END,
 'prices',(SELECT jsonb_object_agg(p.id::text,coalesce((
     SELECT jsonb_object_agg(CASE WHEN r.profile_id IS NULL THEN 'g'||r.group_id ELSE 'r'||r.profile_id END,r.price)
     FROM reseller_prices r WHERE r.plan_id=p.id AND r.shop_id IN (s.owner,s.id)
      AND (r.profile_id IN (SELECT rid FROM parties) OR r.group_id IN (SELECT gid FROM parties))
 ),'{}')) FROM visible p),
 'plans',coalesce((SELECT jsonb_agg(to_jsonb(p)-'sort' ORDER BY sort,price,id) FROM visible p),'[]'),
 'locations',coalesce((SELECT jsonb_agg(jsonb_build_object('id',id,'title',title,'flag',flag) ORDER BY sort,id) FROM locations
 WHERE shop_id=s.owner AND is_active AND id IN (SELECT location_id FROM visible)),'[]'),
 'categories',coalesce((SELECT jsonb_agg(to_jsonb(c)-'sort' ORDER BY sort,id) FROM open_categories c WHERE id IN (SELECT category_id FROM visible)),'[]'))
FROM scope s
