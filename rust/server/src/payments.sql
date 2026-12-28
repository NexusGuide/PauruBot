WITH filtered AS NOT MATERIALIZED (
    SELECT * FROM payments WHERE shop_id=$1
      AND ($2::bigint IS NULL OR id=$2) AND ($3::bigint IS NULL OR customer_id=$3)
      AND ($4::text IS NULL OR status=$4) AND ($5::text IS NULL OR provider=$5)
), page AS (
    SELECT o.* FROM filtered o ORDER BY {sort} LIMIT $6 OFFSET $7
)
SELECT (SELECT count(*) FROM filtered),coalesce(json_agg(o ORDER BY {sort}),'[]'::json)
FROM (
    SELECT p.id,p.customer_id,p.order_id,p.purpose,p.provider,p.status,p.amount,p.currency,
        p.provider_amount,p.provider_currency,p.provider_tx_id,p.receipt_text,p.duplicate_of_id,
        p.review_note,p.created_at,p.paid_at,p.fulfilled_at,p.reviewed_at,p.failure_reason,
        {customer} AS customer, coalesce(p.receipt_file_id,'')<>'' AS has_receipt,
        p.meta->'void' AS void,p.meta->'late_tx' AS late_tx,p.meta->'disputed_tx' AS disputed_tx,
        p.meta->'disputed_amount' AS disputed_amount
    FROM page p JOIN customers c ON c.shop_id=p.shop_id AND c.id=p.customer_id
) o
