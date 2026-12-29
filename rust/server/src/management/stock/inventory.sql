WITH inventory AS (
    SELECT s.id,s.status,s.plan_id,s.name,s.note,s.customer_id,s.order_id,s.created_at,s.sold_at,
           s.content_bytes,s.part_count,p.title,
           s.sold_at+nullif(p.days,0)*interval '1 day' AS expires_at
    FROM stock_items s JOIN plans p ON p.shop_id=s.shop_id AND p.id=s.plan_id
    WHERE s.shop_id=$1 AND ($2::bigint IS NULL OR s.plan_id=$2)
      AND ($3::text IS NULL OR s.status=$3)
      AND ($4::text='' OR strpos(lower(coalesce(s.name,s.note,'')),lower($4))>0)
      AND ($5::int IS NULL OR (s.status='sold' AND p.days>0 AND s.sold_at+p.days*interval '1 day'<=now()+make_interval(days=>$5)))
), page AS (
    SELECT id,coalesce(nullif(name,''),nullif(note,''),'#'||id) AS name,
           plan_id,title AS plan,status,part_count AS parts,content_bytes AS bytes,
           customer_id,order_id,created_at,sold_at,expires_at,
           CASE WHEN expires_at IS NOT NULL THEN greatest(0,floor(extract(epoch FROM expires_at-now())/86400)) END AS remaining_days
    FROM inventory ORDER BY id DESC LIMIT $6 OFFSET $7
), totals AS (
    SELECT status,count(*) AS n,sum(coalesce(nullif(content_bytes,0),length(payload_enc))) AS used
    FROM stock_items WHERE shop_id=$1 GROUP BY status
), options AS (
    SELECT id,title,delivery,panel_id,national_stock_plan_id AS stock_plan_id,is_active AS active,sort
    FROM plans WHERE shop_id=$1
)
SELECT jsonb_build_object(
    'items',coalesce((SELECT jsonb_agg(p ORDER BY id DESC) FROM page p),'[]'),
    'total',(SELECT count(*) FROM inventory),
    'counts','{"available":0,"sold":0,"disabled":0}'::jsonb||coalesce(jsonb_object_agg(status,n),'{}'),
    'storage',jsonb_build_object('used',coalesce(sum(used),0),'limit',$8::bigint),
    'plans',coalesce((SELECT jsonb_agg(to_jsonb(o)-'sort' ORDER BY sort,id) FROM options o),'[]'),
    'panels',coalesce((SELECT jsonb_agg(jsonb_build_object('id',id,'name',name,'national_mode',national_mode) ORDER BY id)
                       FROM panels WHERE shop_id=$1),'[]')
) FROM totals
