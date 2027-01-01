WITH recipient AS (
 SELECT c.id,c.is_banned,c.shop_id,c.telegram_id,c.first_name,c.username,s.title,
 CASE WHEN coalesce(nullif(c.locale,''),s.default_locale)='en' THEN 'en' ELSE 'fa' END AS locale,
 p.amount,p.meta#>>'{void,reason}' AS reason,p.meta#>'{void,service_id}' AS service
 FROM customers c JOIN shops s ON s.id=c.shop_id
 LEFT JOIN payments p ON $3 AND p.id=$2 AND p.shop_id=c.shop_id AND p.customer_id=c.id AND p.status='voided'
 WHERE c.shop_id=$1 AND (CASE WHEN $3 THEN p.id IS NOT NULL ELSE c.id=$2 END)
 AND (NOT $4 OR NOT c.marketing_opt_out)
)
SELECT jsonb_build_object('id',r.id,'banned',r.is_banned,'chat',r.telegram_id,'first_name',r.first_name,'username',r.username,
 'shop',r.title,'locale',r.locale,'amount',r.amount,'reason',r.reason,'service',r.service,
 'answer',(SELECT coalesce(m.text,'') FROM ticket_messages m JOIN tickets t ON t.id=m.ticket_id
 WHERE t.shop_id=r.shop_id AND t.customer_id=r.id AND t.id=$5 AND m.id=$6 AND m.author_type='staff' AND NOT m.is_internal),
 'dismiss',(SELECT value FROM shop_settings WHERE shop_id=r.shop_id AND key='record_delete_button'),
 'overrides',coalesce((SELECT jsonb_object_agg(key,value) FROM bot_texts WHERE shop_id=r.shop_id AND locale=r.locale),'{}')
 ||coalesce((SELECT jsonb_object_agg(text_key,temporary_value) FROM temporary_bot_texts WHERE shop_id=r.shop_id AND lang=r.locale AND expires_at>now()),'{}'))
FROM recipient r
