// Included from native.rs. Only compact metadata is retained on the server.
static CATALOG_WAKE:tokio::sync::Notify=tokio::sync::Notify::const_new();
static COUNT_WAKE:tokio::sync::Notify=tokio::sync::Notify::const_new();
fn index_catalog(db:&Db,o:&V,stamp:i64)->Result<()> {
    let tx=db.unchecked_transaction()?;
    for row in list(o) {
        let id=txt(&row["id"]);
        let sig=txt(&row["sig"]);
        ensure!(id.starts_with('F') && valid(id) && !sig.is_empty());
        let before=tx.query_row("SELECT version FROM flame_versions WHERE id=?",[id],|r|r.get::<_,String>(0)).optional()?;
        if before.as_deref()!=Some(sig){
            if let Some(total)=row["count"].as_u64(){
                tx.execute("INSERT INTO flame_counts VALUES(?1,?2,?3,0) ON CONFLICT(id) DO UPDATE SET total=?2,checked=?3,requested=0 WHERE checked<=?3 OR total IS NULL",params![id,total,stamp])?;
            }else if before.is_some(){
                tx.execute("UPDATE flame_counts SET requested=?1 WHERE id=?2 AND checked<?1",params![stamp,id])?;
            }
            tx.execute("INSERT OR REPLACE INTO flame_versions VALUES(?,?)",params![id,sig])?;
        }
    }
    tx.execute("INSERT OR REPLACE INTO flame_catalog VALUES(1,?,?)",params![o.to_string(),stamp])?;
    tx.commit()?;
    COUNT_WAKE.notify_one();
    Ok(())
}
pub fn seed_catalog(db:&Db)->Result<()>{
    if db.query_row("SELECT count(*) FROM flame_catalog",[],|r|r.get::<_,i64>(0))?==0 {
        let seed:V=serde_json::from_str(include_str!("seed.json"))?;
        index_catalog(db,&seed["titles"],seed["stamp"].as_i64().context("missing date")?)?;
    }
    Ok(())
}
async fn renew_catalog(a:&App)->Result<()>{
    let l=flame(a,"latest.json").await?;
    let b=flame(a,"browse.json").await?;
    let mut order=Map::new();
    for (i,x) in list(&l["allSeries"]).iter().enumerate(){
        let keys=list(&x["chapters"]).iter().map(|y|txt(&y["token"])).collect::<Vec<_>>().join(",");
        order.insert(scalar(&x["series_id"]),(i,hash(&keys)));
    }
    ensure!(!order.is_empty());
    let mut titles=flame_list(&b,false,"")?;
    ensure!(!titles.is_empty());
    for x in &mut titles{
        if let Some((pos,sig))=order.get(&txt(&x["id"])[1..]){
            x["latest"]=json!(pos);x["sig"]=json!(sig);
        }else{x["sig"]=json!("unlisted")}
    }
    index_catalog(&a.lock(),&json!(titles),now())
}
pub async fn catalog_worker(a:Arc<App>){
    loop{
        CATALOG_WAKE.notified().await;
        let due=a.lock().query_row("SELECT stamp FROM flame_catalog WHERE singleton=1",[],|r|r.get::<_,i64>(0)).unwrap_or_default();
        if now()-due>=600 && let Err(e)=renew_catalog(&a).await{
            tracing::warn!("Flame catalog refresh: {e}");
            sleep(Duration::from_secs(60)).await;
        }
    }
}
fn catalog_list(db:&Db,latest:bool,term:&str)->Result<(Vec<V>,i64)> {
    let (body,stamp)=db.query_row("SELECT body,stamp FROM flame_catalog WHERE singleton=1",[],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?)))?;
    if now()-stamp>=600 {CATALOG_WAKE.notify_one();}
    let mut titles:Vec<V>=serde_json::from_str(&body)?;
    let q=norm(term);
    titles.retain(|x|norm(txt(&x["title"])).contains(&q));
    if latest{titles.sort_by_key(|x|x["latest"].as_u64().unwrap_or(u64::MAX));}
    for x in &mut titles{
        if let Some(obj)=x.as_object_mut(){obj.remove("sig");obj.remove("count");obj.remove("latest");}
    }
    Ok((titles,stamp))
}
