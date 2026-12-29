use super::*;
use axum::{
    Json, Router,
    routing::{post, put},
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
#[test]
fn address_policy() {
    for value in [
        "169.254.169.254",
        "::ffff:169.254.169.254",
        "64:ff9b::a9fe:a9fe",
        "2002:a9fe:a9fe::",
        "fd00:ec2::254",
        "100.64.0.1",
        "224.0.0.1",
    ] {
        assert!(!allowed(value.parse().unwrap(), true));
    }
    for value in [
        "127.0.0.1",
        "::1",
        "fc00::1",
        "10.1.1.1",
        "::ffff:192.168.0.2",
    ] {
        assert!(!allowed(value.parse().unwrap(), false));
        assert!(allowed(value.parse().unwrap(), true));
    }
    assert!(allowed("203.0.113.1".parse().unwrap(), false));
}
#[tokio::test]
#[ignore = "requires local test PostgreSQL and Redis"]
async fn reseller_worker() {
    let url = std::env::var("PAURU_TEST_DATABASE_URL")
        .unwrap()
        .replace("postgresql+asyncpg://", "postgresql://");
    assert!(url.contains("@127.0.0.1:") && url.ends_with("_test"));
    let mut db = PgConnection::connect(&url).await.unwrap();
    let redis_url = std::env::var("PAURU_TEST_REDIS_URL").unwrap();
    assert!(redis_url.starts_with("redis://127.0.0.1:"));
    let mut redis = redis::Client::open(redis_url)
        .unwrap()
        .get_multiplexed_async_connection()
        .await
        .unwrap();
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_micros() as i64;
    let key = format!("lock:service:modify:{id}");
    sqlx::raw_sql("SET search_path=pg_temp;
CREATE TEMP TABLE panels(id bigint,shop_id bigint,kind text,base_url text,username text,password_enc text,options json,is_active boolean,national_mode boolean,tls_cert_pem text,allow_private_address bool);
CREATE TEMP TABLE jobs(id bigint,shop_id bigint,payload json,queue text,kind text,status text,run_at timestamptz,attempts int,finished_at timestamptz,updated_at timestamptz,claim_token text,lease_until timestamptz,last_error text);
CREATE TEMP TABLE services(id bigint,shop_id bigint,panel_id bigint,customer_id bigint,panel_username text,status text,disabled_reason text,used_bytes bigint,data_limit bigint,expire_at timestamptz,online_at timestamptz,subscription_url text,panel_data json,alerts_sent json,sub_client text,sub_fetched_at timestamptz,pause_state json,synced_at timestamptz,updated_at timestamptz);
CREATE TEMP TABLE reseller_profiles(shop_id bigint,customer_id bigint,suspended_at timestamptz);
CREATE TEMP TABLE audit_log(shop_id bigint,actor_type text,action text,entity text,entity_id bigint,after json,created_at timestamptz,correlation_id text);
CREATE TEMP TABLE shop_settings(shop_id bigint,key text,value json);
INSERT INTO reseller_profiles VALUES(1,2,now());").execute(&mut db).await.unwrap();
    sqlx::query("INSERT INTO services VALUES($1,1,3,2,'alice','active')")
        .bind(id)
        .execute(&mut db)
        .await
        .unwrap();
    for (job, action) in [(1i64, "disable"), (2, "enable"), (3, "enable")] {
        sqlx::query("INSERT INTO jobs VALUES($1,1,$2,'bulk','service','queued',now(),0)")
            .bind(job)
            .bind(json!({"action":action,"reason":"reseller","service_id":id}))
            .execute(&mut db)
            .await
            .unwrap();
    }
    let count = Arc::new(AtomicUsize::new(0));
    let calls = count.clone();
    let reads = count.clone();
    let router=Router::new().route("/api/admin/token",post(||async{Json(json!({"access_token":"test"}))}))
  .route("/api/user/alice",put(move|Json(data):Json<Value>|async move{
    calls.fetch_add(1,Ordering::SeqCst);
    Json(json!({"username":"alice","status":data["status"],"data_limit":100,"used_traffic":"32","expire":1893456000000i64,"online_at":"2025-01-01T00:00:00Z","subscription_url":"/sub/test","sub_updated_at":1700000000,"sub_last_user_agent":"Happ/3.2.1/Android/12/PrivateDevice"}))
  }).get(move || {let n=reads.load(Ordering::SeqCst);async move {
    Json(json!({"username":"alice","status":if n==1{"disabled"}else{"active"},"used_traffic":32,"data_limit":100,"expire":0}))
  }}));
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = socket.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(socket, router).await.unwrap() });
    let mut target = Target {
        id: 3,
        base: format!("http://{addr}").parse().unwrap(),
        address: addr,
        master: Zeroizing::new("x".repeat(32)),
    };
    // Fixture encrypted with the Python secretbox panel purpose.
    sqlx::query("INSERT INTO panels VALUES(3,1,'marzban',$1,'test',$2,'{}',true,false,NULL,true)")
        .bind(target.base.as_str()).bind("gAAAAABrM9ZW5js6FuZIVbHimtDqC9_r6d_dwCG89v25ykCD0-I92NVYBUejqevMUIJ_JkuanR5ITkHgay1N9ixss1ZiLqfz7A==").execute(&mut db).await.unwrap();
    assert_eq!(pending(&mut db, 3, 0).await.unwrap(), vec![1, 2, 3]);
    assert_eq!(pending(&mut db, 3, 2).await.unwrap(), vec![3]);
    assert!(pending(&mut db, 4, 0).await.unwrap().is_empty());
    let ok: Option<String> = redis::cmd("SET")
        .arg(&key)
        .arg("python")
        .arg("NX")
        .arg("EX")
        .arg(60)
        .query_async(&mut redis)
        .await
        .unwrap();
    assert!(ok.is_some());
    assert!(!process(&mut db, &mut redis, &target, 1).await.unwrap());
    assert!(owner(&mut redis, &key, "python", true).await.unwrap());
    target.id = 4;
    assert!(!process(&mut db, &mut redis, &target, 1).await.unwrap());
    target.id = 3;
    target.base.set_path("/wrong");
    assert!(matches!(
        process(&mut db, &mut redis, &target, 1).await,
        Err(Error::Invalid)
    ));
    target.base.set_path("/");
    target.master = Zeroizing::new("y".repeat(32));
    assert!(matches!(
        process(&mut db, &mut redis, &target, 1).await,
        Err(Error::Invalid)
    ));
    target.master = Zeroizing::new("x".repeat(32));
    assert_eq!(count.load(Ordering::SeqCst), 0);
    assert!(process(&mut db, &mut redis, &target, 1).await.unwrap());
    assert!(!process(&mut db, &mut redis, &target, 1).await.unwrap());
    assert!(process(&mut db, &mut redis, &target, 2).await.unwrap());
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert!(sqlx::query_scalar::<_,bool>("SELECT status='disabled' AND disabled_reason='reseller' AND used_bytes=32 AND sub_client='Happ 3.2.1' AND extract(epoch from sub_fetched_at)=1700000000 AND extract(epoch from expire_at)=1893456000 FROM services").fetch_one(&mut db).await.unwrap());
    sqlx::query("UPDATE reseller_profiles SET suspended_at=NULL")
        .execute(&mut db)
        .await
        .unwrap();
    assert!(process(&mut db, &mut redis, &target, 3).await.unwrap());
    assert_eq!(count.load(Ordering::SeqCst), 2);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM audit_log")
            .fetch_one(&mut db)
            .await
            .unwrap(),
        2
    );
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT status='active' AND disabled_reason IS NULL FROM services"
        )
        .fetch_one(&mut db)
        .await
        .unwrap()
    );
    assert!(pending(&mut db, 3, 0).await.unwrap().is_empty());
    // Simulate a committed remote enable with a lost local acknowledgement.
    sqlx::query("UPDATE services SET status='disabled',disabled_reason='reseller'")
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::query("UPDATE jobs SET status='queued' WHERE id=3")
        .execute(&mut db)
        .await
        .unwrap();
    assert!(process(&mut db, &mut redis, &target, 3).await.unwrap());
    assert_eq!(count.load(Ordering::SeqCst), 2);
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT status FROM services")
            .fetch_one(&mut db)
            .await
            .unwrap(),
        "active"
    );
    server.abort();
}
