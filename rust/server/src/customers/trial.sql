-- Resale shops inherit the parent's trial round, but own their grants.
WITH owner AS (
    SELECT CASE WHEN c.id IS NOT NULL THEN s.parent_id ELSE s.id END AS id
    FROM shops s
    LEFT JOIN reseller_profiles r ON r.id=s.reseller_profile_id AND r.shop_id=s.parent_id
    LEFT JOIN customers c ON c.id=r.customer_id AND c.shop_id=s.parent_id
    WHERE s.id=$1
), current_round AS (
    SELECT coalesce(nullif((cfg.value::jsonb #>> '{}')::integer,0),1) AS generation
    FROM owner LEFT JOIN shop_settings cfg ON cfg.shop_id=owner.id AND cfg.key='trial_generation'
)
UPDATE trial_grants g SET generation=-g.id FROM current_round r
WHERE g.shop_id=$1 AND g.customer_id=$2 AND g.generation=r.generation
