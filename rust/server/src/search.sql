{scope}, matches AS (
 (SELECT 1 AS rank,'customer' AS kind,c.id,
 coalesce(nullif(c.first_name,''),'@'||nullif(c.username,''),c.telegram_id::text) AS label,
 coalesce('@'||nullif(c.username,''),c.telegram_id::text) AS sub,'/customers/'||c.id AS destination
 FROM customers c WHERE shop_id=$1 AND telegram_id>0 AND ($2 IS NULL OR c.id IN (SELECT customer_id FROM scope))
 AND (first_name ILIKE $3 ESCAPE '!' OR username ILIKE $3 ESCAPE '!' OR phone ILIKE $3 ESCAPE '!'
 OR telegram_id::text LIKE $3 ESCAPE '!') ORDER BY c.id DESC LIMIT 5)
 UNION ALL
 (SELECT 2,'service',s.id,coalesce(nullif(s.label,''),s.panel_username),
 coalesce(nullif(c.first_name,''),nullif(c.username,''),c.telegram_id::text),'/customers/'||c.id
 FROM services s JOIN customers c ON c.shop_id=s.shop_id AND c.id=s.customer_id
 WHERE $4 AND s.shop_id=$1 AND s.status<>'deleted' AND ($2 IS NULL OR c.id IN (SELECT customer_id FROM scope))
 AND (s.label ILIKE $3 ESCAPE '!' OR s.panel_username ILIKE $3 ESCAPE '!') ORDER BY s.id DESC LIMIT 5)
 UNION ALL
 (SELECT 3,'ticket',id,subject,'#'||id||' · '||status,'/tickets/'||id FROM tickets
 WHERE $5 AND shop_id=$1 AND ($2 IS NULL OR customer_id IN (SELECT customer_id FROM scope))
 AND subject ILIKE $3 ESCAPE '!' ORDER BY id DESC LIMIT 5)
)
SELECT coalesce(json_agg(json_build_object('kind',kind,'id',id,'label',label,'sub',sub,'to',destination)
 ORDER BY rank,id DESC),'[]') FROM matches
