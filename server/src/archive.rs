use super::*;
fn mapped(a: &App, id: &str) -> Result<String> {
    Ok(a.lock()
        .query_row("SELECT folder FROM copies WHERE id=?", [id], |r| r.get(0))?)
}
pub fn pages(a: &App, id: &str) -> Option<Vec<String>> {
    native::offline(&mapped(a, id).ok()?).ok()
}
pub fn image(a: &App, id: &str, n: usize) -> Result<(String, Vec<u8>)> {
    let key = if n == 0 {
        a.lock().query_row("SELECT c.id FROM chapters c JOIN copies p ON p.id=c.id WHERE c.sid=? ORDER BY c.n,c.id LIMIT 1",[id],|r|r.get::<_,String>(0))?
    } else {
        id.to_string()
    };
    let folder = mapped(a, &key)?;
    let types = native::offline(&folder)?;
    let i = n.max(1);
    let m = types.get(i - 1).context("missing page")?;
    ensure!(matches!(
        m.as_str(),
        "image/jpeg" | "image/gif" | "image/png" | "image/avif" | "image/webp"
    ));
    let p = native::folder(&folder)?.join(i.to_string());
    ensure!(fs::metadata(&p)?.len() <= 24 << 20);
    Ok((m.clone(), fs::read(p)?))
}
async fn copy(a: &App, id: &str, expected: usize) -> Result<()> {
    if pages(a, id).is_some() {
        return Ok(());
    }
    let paths = super::paths(a, id).await?;
    ensure!(
        expected == 0 || expected == paths.len(),
        "page count mismatch"
    );
    let folder = format!("L{:x}", Sha256::digest(id.as_bytes()))[..33].to_string();
    let dir = native::folder(&folder)?;
    fs::create_dir_all(&dir)?;
    let mut types = vec![];
    for (i, p) in paths.iter().enumerate() {
        if id.starts_with('S') {
            sleep(Duration::from_millis(450)).await;
        }
        let s = space().context("space")?;
        ensure!(
            s["warning"] == false && s["free"].as_u64().unwrap_or(0) > 1100000000,
            "low disk"
        );
        let (m, b) = bytes(req(a, id.starts_with('K'), p)?, 24 << 20).await?;
        ensure!(
            !b.is_empty()
                && matches!(
                    m.as_str(),
                    "image/jpeg" | "image/png" | "image/webp" | "image/avif" | "image/gif"
                ),
            "invalid page"
        );
        fs::write(dir.join("tmp"), b)?;
        fs::rename(dir.join("tmp"), dir.join((i + 1).to_string()))?;
        types.push(m);
    }
    fs::write(dir.join("manifest"), serde_json::to_vec(&types)?)?;
    fs::rename(dir.join("manifest"), dir.join("complete.json"))?;
    a.lock().execute(
        "INSERT OR REPLACE INTO copies VALUES(?,?,?)",
        params![id, folder, types.len()],
    )?;
    a.lock()
        .execute("UPDATE chapters SET available=2 WHERE id=?", [id])?;
    Ok(())
}
async fn bookmarks(a: &App, sid: &str) -> Result<()> {
    let n = sid[1..].parse::<i64>()?;
    let mut found = None;
    for name in ["isBookmarked", "isBookmark", "bookmark"] {
        if let Ok(o) = gql(
            a,
            &format!("{{ manga(id:{n}) {{chapters {{nodes {{id saved:{name}}}}}}} }}"),
        )
        .await
        {
            if let Some(items) = o["manga"]["chapters"]["nodes"].as_array() {
                found = Some(items.clone());
                break;
            }
        }
    }
    let items = found.context("no supported bookmark field")?;
    let db = a.lock();
    let tx = db.unchecked_transaction()?;
    for ch in items.iter().filter(|x| x["saved"] == true) {
        let cid = format!("S{}", ch["id"].as_i64().context("missing chapter ID")?);
        tx.execute("INSERT INTO progress(id,page,done,mark,rev,at,seconds,profile) SELECT id,0,0,1,1,0,0,'owner' FROM chapters WHERE id=? AND sid=? ON CONFLICT(id,profile) DO UPDATE SET mark=1,rev=progress.rev+1 WHERE progress.mark=0",params![cid,sid])?;
    }
    tx.commit()?;
    Ok(())
}
pub async fn migrate(a: &App, args: &[String]) -> Result<()> {
    let online = args.iter().any(|x| x == "--include-online");
    let apply = args.iter().any(|x| x == "--apply");
    let only = args.iter().find(|x| !x.starts_with("--"));
    let mut left = 0;
    let mut total = 0;
    let mut saved = 0;
    let candidates = rows(
        &a.lock(),
        "SELECT id,title FROM series WHERE substr(id,1,1) IN ('S','K') AND coalesce(parent,id) NOT IN(SELECT id FROM removed) ORDER BY id",
        [],
    )?;
    for series in candidates {
        let sid = txt(&series["id"]);
        if only.is_some_and(|x| x != sid) {
            continue;
        }
        if let Err(e) = refresh(a, sid, false).await {
            println!("{sid} index failed {e}");
            left += 1;
            continue;
        }
        if apply
            && sid.starts_with('S')
            && let Err(e) = bookmarks(a, sid).await
        {
            println!("{sid} bookmark import unavailable · {e}");
        }
        let entries = rows(
            &a.lock(),
            "SELECT id,available,pages FROM chapters WHERE sid=? ORDER BY n",
            [sid],
        )?;
        println!("{sid} {} · {} chapters", series["title"], entries.len());
        if entries.is_empty() {
            left += 1
        }
        for c in entries {
            total += 1;
            let id = txt(&c["id"]);
            if pages(a, id).is_some() {
                saved += 1;
                continue;
            }
            if c["available"].as_i64().unwrap_or(0) <= 0
                && !(online && c["available"] == 0 && sid.starts_with('S'))
            {
                println!("{id} unavailable locally");
                left += 1;
                continue;
            }
            if !apply {
                left += 1;
                continue;
            }
            match copy(a, id, c["pages"].as_u64().unwrap_or(0) as usize).await {
                Ok(()) => {
                    saved += 1;
                    println!("{id} copied")
                }
                Err(e) => {
                    left += 1;
                    println!("{id} failed {e}")
                }
            }
        }
    }
    println!("Checked {total} chapters · {saved} local · {left} outstanding");
    ensure!(total > 0 && left == 0, "incomplete migration or preview");
    Ok(())
}
pub async fn monitor(a: Arc<App>) {
    loop {
        sleep(Duration::from_secs(15)).await;
        let Ok(_permit) = a.limit.try_acquire() else {
            continue;
        };
        let id=a.lock().query_row("SELECT w.id FROM watches w JOIN series s ON w.id=s.id WHERE enabled=1 AND coalesce(s.parent,s.id) NOT IN(SELECT id FROM removed) AND checked<=unixepoch()-3600*(SELECT value FROM preferences WHERE name='hours') ORDER BY checked,w.id LIMIT 1",[],|r|r.get::<_,String>(0));
        if let Ok(id) = id {
            let status = match native::refresh(&a, &id).await {
                Ok(()) => "Checked",
                Err(_) => "Check failed",
            };
            let _ = a.lock().execute(
                "UPDATE watches SET checked=?,result=? WHERE id=?",
                params![now(), status, id],
            );
        }
    }
}
