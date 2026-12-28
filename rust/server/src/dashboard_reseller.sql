WITH profile AS (
    SELECT * FROM reseller_profiles
    WHERE shop_id=$1 AND id=$2 AND is_active AND (expires_at IS NULL OR expires_at>now())
), scope AS (
    SELECT customer_id FROM profile
    UNION
    SELECT r.customer_id FROM reseller_profiles r JOIN profile p ON p.id=r.parent_id
    WHERE r.shop_id=$1
)
SELECT json_build_object(
    'active_services',(SELECT count(*) FROM services WHERE shop_id=$1 AND status='active'
        AND customer_id IN (SELECT customer_id FROM scope)),
    'orders_month',o.orders,'spent_month',o.spent,
    'reseller',json_build_object(
        'balance',coalesce((SELECT balance FROM ledger_accounts WHERE shop_id=$1 AND customer_id=p.customer_id),0),
        'billing_mode',p.billing_mode,'debt',p.billing_debt,'credit_limit',p.credit_limit,
        'suspended',p.suspended_at IS NOT NULL,'discount_percent',p.discount_percent,
        'expires_at',p.expires_at,'level',CASE WHEN p.parent_id IS NULL THEN 1 ELSE 2 END,
        'sub_resellers',(SELECT count(*)-1 FROM scope)
    )
) FROM profile p CROSS JOIN (
    SELECT count(*) AS orders,coalesce(sum(amount),0) AS spent FROM orders
    WHERE shop_id=$1 AND customer_id IN (SELECT customer_id FROM scope)
        AND status='completed' AND completed_at>=now()-interval '30 days' AND completed_at<now()
) o
