WITH scores AS (
 SELECT e.customer_id,e.tickets::bigint points,0::bigint purchases,0::bigint spent,e.created_at reached
 FROM lottery_entries e JOIN lotteries l ON l.id=e.lottery_id
 WHERE l.shop_id=$1 AND l.id=$2 AND l.mode='join'
 UNION ALL
 SELECT o.customer_id,CASE WHEN l.mode='points' THEN floor(sum(o.amount)/nullif(l.points_per,0))::bigint ELSE count(*) END,
 count(*),sum(o.amount)::bigint,max(o.completed_at)
 FROM lotteries l JOIN orders o ON o.shop_id=l.shop_id
 WHERE l.shop_id=$1 AND l.id=$2 AND l.mode IN ('points','purchases')
 AND o.status='completed' AND o.amount>0 AND o.completed_at>=l.starts_at AND o.completed_at<l.ends_at
 GROUP BY o.customer_id,l.mode,l.points_per
), eligible AS (
 SELECT s.* FROM scores s JOIN customers c ON c.id=s.customer_id
 WHERE c.shop_id=$1 AND NOT c.is_banned AND points>0
)
