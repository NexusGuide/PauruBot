WITH profile AS (
    SELECT id,customer_id FROM reseller_profiles WHERE shop_id=$1 AND id=$2::bigint
      AND is_active AND (expires_at IS NULL OR expires_at>now())
), scope AS (
    SELECT customer_id FROM profile
    UNION ALL SELECT r.customer_id FROM reseller_profiles r JOIN profile p ON p.id=r.parent_id WHERE r.shop_id=$1
)
