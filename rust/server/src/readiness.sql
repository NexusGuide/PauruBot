WITH partner AS (
    SELECT p.parent_shop_id,p.hold_sales,p.allowed_gateways
    FROM partner_bot_configs p JOIN shops s ON s.id=p.shop_id AND s.parent_id=p.parent_shop_id
    WHERE p.shop_id=$1
), cfg AS (
    SELECT key,value::jsonb AS val FROM shop_settings
    WHERE shop_id=coalesce((SELECT parent_shop_id FROM partner),$1)
    AND (key IN ('card_accounts','stars_rate','zibal_sandbox') OR key IN
        ('card_enabled','stars_enabled','zarinpal_enabled','zibal_enabled','plisio_enabled',
        'crypto_enabled','nowpayments_enabled','aqayepardakht_enabled','tetra98_enabled',
        'variza_enabled','abangateway_enabled','blupal_enabled','tronado_enabled','cubepay_enabled',
        'atlaspay_enabled','tonpay_enabled','bbc_enabled','cardpay_enabled','rialit_enabled','tetraminator_enabled'))
), local_cfg AS (
    SELECT key,value::jsonb AS val FROM shop_settings
    WHERE shop_id=$1 AND key IN ('support_username','terms_required','terms_version')
)
SELECT json_build_object(
    'panels',EXISTS(SELECT 1 FROM panels WHERE shop_id=$1 AND is_active AND is_healthy IS NOT FALSE),
    'plans',EXISTS(SELECT 1 FROM plans WHERE shop_id=$1 AND is_active),
    'support',EXISTS(SELECT 1 FROM local_cfg WHERE key='support_username' AND btrim(val #>> '{}')<>''),
    'terms',NOT EXISTS(SELECT 1 FROM local_cfg WHERE key='terms_required' AND val='true')
        OR coalesce((SELECT (val #>> '{}')::bigint FROM local_cfg WHERE key='terms_version'),1)>0,
    'partner',EXISTS(SELECT 1 FROM partner),
    'hold',(SELECT hold_sales FROM partner),
    'allowed',(SELECT allowed_gateways FROM partner),
    'card',NOT EXISTS(SELECT 1 FROM cfg WHERE key='card_enabled' AND val='false')
        AND EXISTS(SELECT 1 FROM cfg CROSS JOIN LATERAL
            jsonb_array_elements(CASE WHEN jsonb_typeof(val)='array' THEN val ELSE '[]' END) a
            WHERE key='card_accounts' AND coalesce(a->>'number','')<>'' AND coalesce(a->>'disabled','false')<>'true'),
    'stars',EXISTS(SELECT 1 FROM cfg WHERE key='stars_enabled' AND val='true')
        AND coalesce((SELECT (val #>> '{}')::bigint FROM cfg WHERE key='stars_rate'),2000)>0,
    'zibal_sandbox',(SELECT count(*)=2 FROM cfg WHERE key IN ('zibal_enabled','zibal_sandbox') AND val='true'),
    'enabled',(SELECT json_agg(left(key,-8)) FROM cfg WHERE right(key,8)='_enabled'
        AND key NOT IN ('card_enabled','stars_enabled') AND val='true')
)
