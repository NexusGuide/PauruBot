WITH updated AS (
    UPDATE customers c SET
        note=CASE WHEN $3::jsonb ? 'note' THEN $3->>'note' ELSE note END,
        locale=CASE WHEN $3 ? 'locale' THEN $3->>'locale' ELSE locale END,
        color=CASE WHEN $3 ? 'color' THEN $3->>'color' ELSE color END,
        tags=CASE WHEN $3 ? 'tags' THEN ($3->'tags')::json ELSE tags END,
        risk=coalesce($3->>'risk',risk),
        card_trust=coalesce($3->>'card_trust',card_trust),
        hidden_panel_ids=CASE WHEN $3 ? 'hidden_panel_ids' THEN ($3->'hidden_panel_ids')::json ELSE hidden_panel_ids END,
        is_test=coalesce(($3->>'is_test')::boolean,is_test)
    WHERE shop_id=$1 AND id=$2 RETURNING {fields}
)
SELECT row_to_json(updated) FROM updated
