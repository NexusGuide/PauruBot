WITH bot AS (
    SELECT s.id,s.parent_id,s.reseller_profile_id,a.customer_id FROM shops s
    LEFT JOIN panel_accounts a ON a.shop_id=s.parent_id AND a.id=s.own_account_id WHERE s.id=$1
), ord AS (
    SELECT id,customer_id,plan_id,kind,status,source,amount,error,params->>'wholesale' AS wholesale,coalesce(updated_at,created_at) AS at
    FROM orders WHERE shop_id=$1 ORDER BY id DESC LIMIT $2
), pay AS (
    SELECT id,customer_id,order_id,provider,purpose,review_note,status,amount,failure_reason,coalesce(updated_at,created_at) AS at
    FROM payments WHERE shop_id=$1 ORDER BY id DESC LIMIT $2
), work AS (
    SELECT id,status,queue,kind,attempts,max_attempts,last_error,coalesce(updated_at,created_at) AS at,
           CASE WHEN $3::bool THEN payload END AS payload
    FROM jobs WHERE shop_id=$1 ORDER BY id DESC LIMIT $2
), audits AS (
    SELECT a.id,a.created_at,a.action,a.actor_type,a.entity,a.entity_id,
        CASE WHEN $3 THEN a.actor_id END AS actor_id,
        CASE WHEN $3 THEN nullif(jsonb_strip_nulls(jsonb_build_object(
            'before',nullif(a.before::jsonb,'{}'),'after',nullif(a.after::jsonb,'{}'),'ip',nullif(a.ip,''))),'{}') END AS meta
    FROM audit_log a CROSS JOIN bot b WHERE a.shop_id=b.id OR (a.shop_id=b.parent_id AND
        ((a.entity='reseller_profile' AND a.entity_id=b.reseller_profile_id AND starts_with(a.action,'reseller_bot.'))
        OR (a.entity='customer' AND a.entity_id=b.customer_id AND starts_with(a.action,'own_bot.'))))
    ORDER BY a.id DESC LIMIT $2
), events AS (
    SELECT 1 AS src,o.id AS seq,'order:'||o.id AS id,o.at,'orders' AS category,
       CASE WHEN o.status IN ('failed','refunded') OR nullif(o.error,'') IS NOT NULL THEN 'error'
            WHEN o.status IN ('pending','awaiting_payment','canceled') THEN 'warn' ELSE 'info' END AS level,
       'order.'||o.kind AS title,o.status::text AS status,coalesce({label},'#'||o.customer_id) AS actor,
       concat_ws(' · ',nullif(p.title,''),'#'||o.id) AS detail,nullif(o.error,'') AS error,o.amount,
       jsonb_build_object('order_id',o.id,'kind',o.kind,'status',o.status,'source',o.source)||
       CASE WHEN pg_input_is_valid(o.wholesale,'bigint') THEN
           CASE WHEN o.wholesale::bigint<>0 THEN jsonb_build_object('wholesale',o.wholesale::bigint) ELSE '{}'::jsonb END
           ELSE '{}'::jsonb END AS meta
    FROM ord o LEFT JOIN customers c ON c.id=o.customer_id AND c.shop_id=$1 LEFT JOIN plans p ON p.shop_id=$1 AND p.id=o.plan_id
    UNION ALL
    SELECT 2,p.id,'payment:'||p.id,p.at,'payments',
       CASE WHEN p.status IN ('failed','voided','disputed') OR nullif(p.failure_reason,'') IS NOT NULL THEN 'error'
            WHEN p.status IN ('pending','verifying','expired') THEN 'warn' ELSE 'info' END,
       'payment.'||p.provider,p.status,coalesce({label},'#'||p.customer_id),
       concat_ws(' · ',p.provider,p.purpose,'#'||p.id,nullif(p.review_note,'')),nullif(p.failure_reason,''),p.amount,
       jsonb_build_object('payment_id',p.id,'order_id',p.order_id,'provider',p.provider,'purpose',p.purpose,'review_note',p.review_note)
    FROM pay p LEFT JOIN customers c ON c.id=p.customer_id AND c.shop_id=$1
    UNION ALL
    SELECT 3,j.id,'job:'||j.id,j.at,'jobs',
       CASE WHEN j.status IN ('failed','dead') OR nullif(j.last_error,'') IS NOT NULL THEN 'error'
            WHEN j.status IN ('paused','canceled') THEN 'warn' ELSE 'info' END,
       j.queue||'.'||j.kind,j.status,'worker ('||j.attempts||'/'||j.max_attempts||')','job #'||j.id,nullif(j.last_error,''),NULL,
       jsonb_build_object('job_id',j.id,'queue',j.queue,'attempts',j.attempts)||
          CASE WHEN $3 THEN jsonb_build_object('payload',j.payload) ELSE '{}'::jsonb END
    FROM work j
    UNION ALL
    SELECT 4,a.id,'audit:'||a.id,a.created_at,'audit',
        CASE WHEN a.action~'stop|disconnect|hold|block|delete|reject' THEN 'warn' ELSE 'info' END,
        a.action,NULL,a.actor_type||coalesce('#'||a.actor_id,''),coalesce(a.entity,'')||
            CASE WHEN nullif(a.entity,'') IS NOT NULL THEN coalesce(' #'||nullif(a.entity_id,0),'') ELSE '' END,NULL,NULL,a.meta
    FROM audits a
)
SELECT to_jsonb(e)-'src'-'seq' FROM events e ORDER BY at DESC,src,seq DESC
