use super::*;
const SCORES: &str = include_str!("../management/lottery_scores.sql");

pub(super) async fn execute(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    join: bool,
) -> Result<Value> {
    let lot:Option<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',id,'title',title,'mode',mode,'prize',prize,'prizes',prizes,'prize_amount',prize_amount,'winners',winners,'points_per',points_per,'ends_at',ends_at)
 FROM lotteries WHERE shop_id=$1 AND status='open' AND starts_at<=now() AND ends_at>now() ORDER BY ends_at,id LIMIT 1 FOR SHARE").bind(shop).fetch_optional(&mut **tx).await?;
    let Some(mut item) = lot else {
        return if join {
            Err(Fail(404, "lottery_none"))
        } else {
            Ok(json!({"lottery":null}))
        };
    };
    let lot = item["id"].as_i64().ok_or(DOWN)?;
    if join {
        if item["mode"] != "join" {
            return Err(Fail(409, "lottery_closed"));
        }
        let blocked:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM reseller_profiles WHERE customer_id=$2 AND is_active AND (expires_at IS NULL OR expires_at>now())) AND NOT EXISTS(SELECT FROM shop_settings WHERE shop_id=$1 AND key='lottery_resellers_enabled' AND value::jsonb='true'::jsonb)").bind(shop).bind(id).fetch_one(&mut **tx).await?;
        if blocked {
            return Err(Fail(409, "lottery_closed"));
        }
        let added=sqlx::query("INSERT INTO lottery_entries(lottery_id,customer_id,tickets,created_at) VALUES($1,$2,1,now()) ON CONFLICT(lottery_id,customer_id) DO NOTHING").bind(lot).bind(id).execute(&mut **tx).await?.rows_affected();
        return Ok(json!({"ok":true,"joined":true,"already_joined":added==0}));
    }
    let summary:Value=sqlx::query_scalar(&format!("{SCORES}, ranked AS (
 SELECT customer_id,points,row_number() OVER (ORDER BY points DESC,reached,customer_id) AS rank FROM eligible),
 top_ten AS (SELECT rank,points,customer_id,trim(coalesce('@'||nullif(c.username,''),nullif(c.first_name,''),c.telegram_id::text,'')) AS label
 FROM ranked r JOIN customers c ON c.id=r.customer_id WHERE rank<=10)
 SELECT jsonb_build_object('joined',EXISTS(SELECT FROM lottery_entries WHERE lottery_id=$2 AND customer_id=$3),
 'my_rank',max(rank) FILTER(WHERE customer_id=$3),'my_points',coalesce(max(points) FILTER(WHERE customer_id=$3),0),
 'entrants',count(*),'total_tickets',coalesce(sum(points),0),
 'board',coalesce((SELECT jsonb_agg(jsonb_build_object('rank',rank,'points',points,'is_me',customer_id=$3,'name',
 CASE WHEN char_length(label)<=2 THEN '***' ELSE left(label,1)||'***'||right(label,1) END) ORDER BY rank) FROM top_ten),'[]'::jsonb)) FROM ranked"))
 .bind(shop).bind(lot).bind(id).fetch_one(&mut **tx).await?;
    item["prizes"] = json!(crate::management::lotteries::prizes(&item));
    let obj = item.as_object_mut().ok_or(DOWN)?;
    obj.remove("prize_amount");
    obj.remove("winners");
    obj.extend(summary.as_object().ok_or(DOWN)?.clone());
    crate::timestamps::row(&mut item);
    Ok(json!({"lottery":item}))
}
