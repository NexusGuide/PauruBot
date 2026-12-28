-- Apply limits before personal dismissals, matching the browser API.
WITH candidates(kind,id,stamp,fields) AS (
    (SELECT 'payment',p.id,p.updated_at,jsonb_build_object(
        'customer',{customer},'amount',p.amount,'duplicate_of',p.duplicate_of_id)
     FROM payments p JOIN customers c ON c.id=p.customer_id AND c.shop_id=p.shop_id
     WHERE 'payment'=ANY($3::text[]) AND p.shop_id=$1 AND p.status='verifying'
     ORDER BY p.id LIMIT 50)
    UNION ALL
    (SELECT 'ticket',id,updated_at,jsonb_build_object('subject',subject)
     FROM tickets WHERE 'ticket'=ANY($3) AND shop_id=$1 AND status='open'
     ORDER BY updated_at,id LIMIT 50)
    UNION ALL
    (SELECT 'order',id,updated_at,jsonb_build_object('amount',amount,'error',error)
     FROM orders WHERE 'order'=ANY($3) AND shop_id=$1 AND status IN ('failed','refunded')
        AND updated_at>=now()-interval '7 days' ORDER BY id DESC LIMIT 50)
    UNION ALL
    (SELECT 'job',id,updated_at,jsonb_build_object('kind',queue||'/'||kind,'error',last_error)
     FROM jobs WHERE 'job'=ANY($3) AND shop_id=$1 AND status='dead' ORDER BY id DESC LIMIT 50)
    UNION ALL
    SELECT 'application',id,created_at,'{}'::jsonb FROM reseller_applications
    WHERE 'application'=ANY($3) AND shop_id=$1 AND status='pending'
    UNION ALL
    (SELECT 'cancellation',r.id,r.created_at,jsonb_build_object(
        'customer',{customer},'service_id',r.service_id,'subject',coalesce(nullif(s.label,''),s.panel_username),
        'amount',coalesce(r.quoted_refund,0),'error',r.reason)
     FROM cancellation_requests r JOIN customers c ON c.id=r.customer_id AND c.shop_id=r.shop_id
     JOIN services s ON s.id=r.service_id AND s.shop_id=r.shop_id AND s.customer_id=r.customer_id
     WHERE 'cancellation'=ANY($3) AND r.shop_id=$1 AND r.status='pending' ORDER BY r.id LIMIT 50)
)
SELECT coalesce(jsonb_agg(fields || jsonb_build_object('type',kind,'id',id,'at',stamp)
    ORDER BY stamp,array_position($3,kind),id),'[]'::jsonb)
FROM candidates q WHERE NOT EXISTS (
    SELECT 1 FROM inbox_dismissals d WHERE d.staff_id=$2 AND d.item_type=q.kind AND d.item_id=q.id
)
