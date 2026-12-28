WITH target AS (
 SELECT shop_id FROM partner_bot_configs WHERE parent_shop_id=$1 AND ($2::bigint IS NULL OR shop_id=$2)
), earned AS (
 SELECT shop_id,count(*) FILTER(WHERE status='earned') sold_orders,
 sum(data_gb) FILTER(WHERE status='earned') sold_gb,
 sum(sale_amount) FILTER(WHERE status='earned') gross_sales,
 sum(floor_cost) FILTER(WHERE status='earned') floor_total,
 sum(partner_share) FILTER(WHERE status='earned') earned_share,
 sum(partner_share) FILTER(WHERE status='earned' AND matures_at<=now()) available_share,
 sum(partner_share) FILTER(WHERE status='reversed') reversed_share
 FROM partner_order_ledger JOIN target USING(shop_id) WHERE parent_shop_id=$1 GROUP BY shop_id
), paid AS (
 SELECT shop_id,sum(amount) settled_total FROM partner_payouts JOIN target USING(shop_id) WHERE parent_shop_id=$1 GROUP BY shop_id
)
SELECT shop_id,jsonb_build_object(
 'sold_orders',coalesce(sold_orders,0),'sold_gb',coalesce(sold_gb,0),
 'gross_sales',coalesce(gross_sales,0),'floor_total',coalesce(floor_total,0),
 'earned_share',coalesce(earned_share,0),'available_share',coalesce(available_share,0),
 'pending_share',greatest(0,coalesce(earned_share,0)-coalesce(available_share,0)),
 'reversed_share',coalesce(reversed_share,0),'settled_total',coalesce(settled_total,0),
 'remaining_payable',greatest(0,coalesce(available_share,0)-coalesce(settled_total,0)),
 'remaining_balance',greatest(0,coalesce(earned_share,0)-coalesce(settled_total,0))) AS summary
FROM target LEFT JOIN earned USING(shop_id) LEFT JOIN paid USING(shop_id)
