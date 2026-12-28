WITH plans AS (
    SELECT id,panel_id,category_id,title,description,role_id,data_gb,max_users,days,price,
           gb_price,user_price,day_price,gb_min,gb_max,days_min,days_max,renew_packages_enabled,
           renew_packages,renew_custom_enabled,renew_mode,renewable,audience,discounts_allowed,
           reseller_discount,sort,is_active
    FROM account_plans WHERE shop_id=$1
)
SELECT json_build_object(
    'items',(SELECT coalesce(json_agg(p ORDER BY sort,id),'[]') FROM plans p),
    'panels',(SELECT coalesce(json_agg(json_build_object(
        'id',id,'name',name,'is_active',is_active) ORDER BY id),'[]')
        FROM panels WHERE shop_id=$1 AND kind='pasarguard'),
    'categories',(SELECT coalesce(json_agg(json_build_object(
        'id',id,'title',title,'is_active',is_active,'parent_id',parent_id) ORDER BY sort,id),'[]')
        FROM categories WHERE shop_id=$1))
