//! Native adapters derived from Keiyoushi Flame Comics v4 and Asura Scans v73.
//! Modified for Alexandria. Apache-2.0, see sources/NOTICE.md.
use super::*;
use rusqlite::OptionalExtension as _;
use reqwest::Url;
use scraper::{Html, Selector};
include!("catalog.rs");
const FL: &str = "https://flamecomics.xyz";
const AS: &str = "https://asurascans.com";
pub fn is(id: &str) -> bool {
    id.starts_with(['F', 'A', 'R'])
}
fn slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() < 240
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
}
fn hash(key: &str) -> String {
    format!("{:x}", Sha256::digest(key))[..32].to_owned()
}
fn scalar(x: &V) -> String {
    x.as_str().map(String::from).unwrap_or_else(|| {
        if x.is_number() {
            x.to_string()
        } else {
            String::new()
        }
    })
}
fn strings(x: &V) -> String {
    if x.is_string() {
        return txt(x).into();
    }
    list(x)
        .iter()
        .map(|i| {
            if i.is_object() {
                txt(&i["name"])
            } else {
                txt(i)
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}
fn norm(s: &str) -> String {
    s.to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == ' ')
        .collect()
}
fn clean(s: &str) -> String {
    Html::parse_fragment(s)
        .root_element()
        .text()
        .collect::<Vec<_>>()
        .join("\n")
}
fn url_ok(f: bool, s: &str) -> Result<Url> {
    let u = Url::parse(s)?;
    let h = u.host_str().context("no host")?;
    ensure!(
        u.scheme() == "https"
            && u.port().is_none()
            && u.username().is_empty()
            && u.password().is_none()
    );
    ensure!(if f {
        matches!(h, "flamecomics.xyz" | "cdn.flamecomics.xyz")
    } else {
        h == "asurascans.com" || h.ends_with(".asurascans.com")
    });
    Ok(u)
}
static RATE: [tokio::sync::Mutex<()>; 2] = [
    tokio::sync::Mutex::const_new(()),
    tokio::sync::Mutex::const_new(()),
];
static BUILD: tokio::sync::Mutex<String> = tokio::sync::Mutex::const_new(String::new());
static IMG_RATE: [tokio::sync::Mutex<()>;2]=[tokio::sync::Mutex::const_new(()),tokio::sync::Mutex::const_new(())];
async fn fetch(a: &App, f: bool, s: &str, cap: usize) -> Result<(String, Vec<u8>)> {
    let mut url = url_ok(f, s)?;
    for _ in 0..3 {
        let page=cap==24<<20 && url.host_str()!=Some("flamecomics.xyz") && url.host_str()!=Some("asurascans.com");
        let guard=if page {IMG_RATE[f as usize].lock().await}else{RATE[f as usize].lock().await};
        sleep(Duration::from_millis(if page{180}else{1020})).await;
        drop(guard);
        let mut r = a
            .public
            .get(url.clone())
            .header("Referer", if f { FL } else { AS })
            .header("User-Agent", "Alexandria/0.2")
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("source unreachable"))?;
        if r.status().as_u16()==429{
            let delay=r.headers().get("retry-after").and_then(|v|v.to_str().ok()).and_then(|v|v.parse::<u64>().ok()).unwrap_or(60).clamp(1,900);
            let _guard=if page {IMG_RATE[f as usize].lock().await}else{RATE[f as usize].lock().await};
            sleep(Duration::from_secs(delay)).await;
        }
        if r.status().is_redirection() {
            url = url_ok(
                f,
                url.join(r.headers().get("location").context("redirect")?.to_str()?)?
                    .as_str(),
            )?;
            continue;
        }
        ensure!(
            r.status().is_success(),
            "source HTTP {}",
            r.status().as_u16()
        );
        let mime = r
            .headers()
            .get("content-type")
            .and_then(|x| x.to_str().ok())
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .to_string();
        let mut b = vec![];
        while let Some(chunk) = r.chunk().await? {
            ensure!(b.len() + chunk.len() <= cap);
            b.extend(chunk)
        }
        return Ok((mime, b));
    }
    anyhow::bail!("redirect limit")
}
async fn document(a: &App, f: bool, url: &str) -> Result<String> {
    Ok(String::from_utf8(fetch(a, f, url, 12 << 20).await?.1)?)
}
fn build(html: &str) -> Result<String> {
    let doc = Html::parse_document(html);
    let v: V = serde_json::from_str(
        &doc.select(&Selector::parse("script#__NEXT_DATA__").unwrap())
            .next()
            .context("build metadata missing")?
            .inner_html(),
    )?;
    let b = txt(&v["buildId"]);
    ensure!(slug(b));
    Ok(b.into())
}
async fn flame(a: &App, path: &str) -> Result<V> {
    for i in 0..2 {
        let mut b = BUILD.lock().await;
        if b.is_empty() {
            *b = build(&document(a, true, FL).await?)?
        }
        let url = format!("{FL}/_next/data/{b}/{path}");
        drop(b);
        match document(a, true, &url).await {
            Err(e) if i == 0 && e.to_string() == "source HTTP 404" => {
                BUILD.lock().await.clear();
                continue;
            }
            result => {
                let mut o: V = serde_json::from_str(&result?)?;
                ensure!(o["pageProps"].is_object());
                return Ok(o["pageProps"].take());
            }
        }
    }
    anyhow::bail!("build unavailable")
}
fn unbox(v: V) -> V {
    match v {
        V::Array(mut a) if (1..=2).contains(&a.len()) && a[0].is_number() => {
            if a.len() == 1 {
                V::Null
            } else {
                unbox(a.pop().unwrap())
            }
        }
        V::Array(a) => V::Array(a.into_iter().map(unbox).collect()),
        V::Object(o) => V::Object(o.into_iter().map(|(k, x)| (k, unbox(x))).collect()),
        x => x,
    }
}
fn astro(html: &str) -> Vec<V> {
    let d = Html::parse_document(html);
    d.select(&Selector::parse("[props]").unwrap())
        .filter_map(|e| serde_json::from_str(e.attr("props")?).ok().map(unbox))
        .collect()
}
fn base(s: &str) -> &str {
    if let Some((b, r)) = s.rsplit_once('-')
        && r.len() == 8
        && r.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    {
        b
    } else {
        s
    }
}
fn asura_id(s: &str) -> String {
    format!("A{}", hash(base(s)))
}
fn key(x: &V) -> &str {
    txt(&x["public_url"])
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|s| slug(s))
        .unwrap_or(txt(&x["slug"]))
}
fn remember(a: &App, id: &str, k: &str) -> Result<()> {
    ensure!(slug(k) && asura_id(k) == id);
    a.lock().execute(
        "INSERT OR REPLACE INTO native_keys VALUES(?,?)",
        params![id, k],
    )?;
    Ok(())
}
fn getkey(a: &App, id: &str) -> Result<String> {
    Ok(a.lock()
        .query_row("SELECT k FROM native_keys WHERE id=?", [id], |r| r.get(0))?)
}
fn flame_list(o: &V, latest: bool, term: &str) -> Result<Vec<V>> {
    let mut items = o[if latest { "allSeries" } else { "series" }]
        .as_array()
        .context("catalog missing")?
        .clone();
    if !latest && term.is_empty() {
        items.sort_by_key(|x| x["popularityRank"].as_i64().unwrap_or(i64::MAX))
    }
    let q = norm(term);
    Ok(items
        .iter()
        .filter(|x| norm(txt(&x["title"])).contains(&q))
        .filter_map(|x| {
            let n=x["series_id"].as_u64()?;
Some(json!({"id":format!("F{n}"),"title":x["title"],"thumb":cdn(n,None,txt(&x["cover"]),&x["last_edit"]).ok()}))
        })
        .collect())
}
pub async fn search(a: &App, q: &Q) -> Result<V> {
    let arg = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
    let f = arg("source") == "flame";
    let term = arg("q").trim();
    ensure!(term.len() <= 250);
    let page = arg("page").parse::<usize>().unwrap_or(1).clamp(1, 500);
    let mut more = false;
    let mut stamp=0;let mut results = vec![]; let (mut pending,mut failed)=(0,0);
    if !f && !arg("related").is_empty() {
        let id = arg("related");
        ensure!(id.starts_with('A') && valid(id));
        let k = getkey(a, id)?;
        ensure!(slug(&k));
        let html = document(a, false, &format!("{AS}/comics/{k}")).await?;
        let doc = Html::parse_document(&html);
        for h in doc.select(&Selector::parse("h2").unwrap()) {
            if !h
                .text()
                .collect::<String>()
                .to_lowercase()
                .contains("recommended")
            {
                continue;
            }
            if let Some(div) = h.next_siblings().find_map(scraper::ElementRef::wrap) {
                for l in div.select(&Selector::parse("a[href*='/comics/']").unwrap()) {
                    let Some(k) = l
                        .attr("href")
                        .and_then(|u| u.split("/comics/").nth(1))
                        .filter(|k| slug(k))
                    else {
                        continue;
                    };
                    let Some(span) = l.select(&Selector::parse(".mt-2 span").unwrap()).next()
                    else {
                        continue;
                    };
                    let id = asura_id(k);
                    remember(a, &id, k)?;
                    results.push(json!({"id":id,"title":span.text().collect::<String>()}))
                }
            }
        }
    } else if term.starts_with("https://") {
        let u = url_ok(f, term)?;
        let mut parts = u.path_segments().context("path")?;
        let kind = parts.next().unwrap_or("");
        let k = parts.next().context("series slug")?;
        let id = if f {
            ensure!(kind == "series");
            format!("F{}", k.parse::<u64>()?)
        } else {
            ensure!(matches!(kind, "series" | "comics" | "manga"));
            let id = asura_id(k);
            remember(a, &id, k)?;
            id
        };
        let (m, direct_chapters) = details(a, &id).await?;
        if !f || arg("min_chapters")!="100" || count_public(&id,&direct_chapters)? >= 100 {results.push(json!({"id":id,"title":m["title"]}));}
    } else if f {
        let latest = arg("sort") == "latest";
        let (mut all,ts)=catalog_list(&a.lock(),latest,term)?; stamp=ts;
        if arg("min_chapters")=="100" {
            (all,pending,failed)=filtered(&a.lock(),all,100)?;
        }
        more = all.len() > page * 40;
        results = all.into_iter().skip((page - 1) * 40).take(40).collect();
    } else {
        let mut url = Url::parse("https://api.asurascans.com/api/series")?;
        url.query_pairs_mut()
            .append_pair("offset", &((page - 1) * 20).to_string())
            .append_pair("limit", "20");
        if !term.is_empty() {
            url.query_pairs_mut().append_pair("search", term);
        }
        for k in [
            "sort",
            "order",
            "genres",
            "artist",
            "author",
            "type",
            "status",
            "min_chapters",
        ] {
            if !arg(k).is_empty() {
                ensure!(arg(k).len() < 256);
                url.query_pairs_mut().append_pair(k, arg(k));
            }
        }
        let o: V = serde_json::from_str(&document(a, false, url.as_str()).await?)?;
        more = o["meta"]["has_more"] == true;
        for x in o["data"].as_array().context("catalog missing")? {
            let k = key(x);
            if !slug(k) {
                continue;
            }
            let id = asura_id(k);
            remember(a, &id, k)?;
            results.push(json!({"id":id,"title":x["title"],"thumb":x.get("cover").unwrap_or(&x["coverUrl"])}))
        }
    }
    let db=a.lock();let tx=db.unchecked_transaction()?;
    for x in &mut results {
        let thumb = x["thumb"].take();
        let u = txt(&thumb);
        if url_ok(f, u).is_ok() {
            tx.execute(
                "INSERT OR REPLACE INTO paths SELECT ?1,0,?2 WHERE NOT EXISTS(SELECT 1 FROM paths WHERE id=?1 AND n=0 AND path=?2)",
                params![txt(&x["id"]), u],
            )?;
            x["preview"] = json!(true)
        }
    }
    tx.commit()?;
    Ok(json!({"fetchSourceManga":{"catalog_at":stamp,"mangas":results,"hasNextPage":more,"pending":pending,"failed":failed}}))
}

fn unlocked(x: &V) -> bool {
    [
        "is_premium",
        "is_locked",
        "draft",
        "hidden",
        "isLocked",
        "premium",
    ]
    .iter()
    .all(|k| x[*k].is_null() || x[*k] == false || x[*k] == 0)
        && (x["early_access_until"].is_null()
            || txt(&x["early_access_until"])
                .parse::<DateTime<Utc>>()
                .is_ok_and(|d| d <= Utc::now()))
}
fn asura_details(html: &str) -> Result<(V, V)> {
    let props = astro(html);
    let mut m = props
        .iter()
        .find(|x| x["title"].is_string() && x["coverUrl"].is_string())
        .context("series metadata")?
        .clone();
    let u = props
        .iter()
        .find(|x| x["publicUrl"].is_string())
        .context("series URL")?;
    m["public_url"] = u["publicUrl"].clone();
    m["slug"] = u["seriesSlug"].clone();
    let c = props
        .iter()
        .find(|x| x["chapters"].is_array())
        .context("chapter list")?;
    Ok((m, c["chapters"].clone()))
}
async fn quick_details(a:&App,id:&str)->Result<(V,V)>{
    if !id.starts_with('F'){return details(a,id).await}
    type Entries=std::collections::VecDeque<(String,i64,String)>;
    static RECENT:Mutex<Entries>=Mutex::new(Entries::new());
    {
        let mut recent=RECENT.lock().unwrap();
        recent.retain(|x|x.1>now());
        if let Some(x)=recent.iter().find(|x|x.0==id){return Ok(serde_json::from_str(&x.2)?)}
    }
    let value=details(a,id).await?;
    let encoded=serde_json::to_string(&value)?;
    if encoded.len()<2<<20 {
        let mut recent=RECENT.lock().unwrap();
        while recent.len()>=8{recent.pop_front();}
        recent.push_back((id.to_string(),now()+180,encoded));
    }
    Ok(value)
}
async fn details(a: &App, id: &str) -> Result<(V, V)> {
    if id.starts_with('R') {
        return feed_details(a, id).await;
    }
    if id.starts_with('F') {
        let n = id[1..].parse::<u64>()?;
        let mut o = flame(a, &format!("series/{n}.json?id={n}")).await?;
        ensure!(o["series"]["series_id"] == n && unlocked(&o["series"]));
        Ok((o["series"].take(), o["chapters"].take()))
    } else {
        let k = getkey(a, id)?;
        let html = match document(a, false, &format!("{AS}/comics/{k}")).await {
            Err(e) if e.to_string() == "source HTTP 404" && k != base(&k) => {
                document(a, false, &format!("{AS}/comics/{}", base(&k))).await?
            }
            r => r?,
        };
        let (m, c) = asura_details(&html)?;
        remember(a, id, key(&m))?;
        Ok((m, c))
    }
}
fn cdn(series: u64, token: Option<&str>, name: &str, t: &V) -> Result<String> {
    ensure!(name.len() < 256 && !matches!(name, "" | "." | "..") && !name.contains(['/', '\\']));
    let mut u = Url::parse(&format!(
        "https://cdn.flamecomics.xyz/uploads/images/series/{series}"
    ))?;
    if let Some(token) = token {
        ensure!(slug(token));
        u.path_segments_mut().unwrap().push(token);
    }
    u.path_segments_mut().unwrap().push(name);
    if let Ok(n) = scalar(t).parse::<u64>() {
        u.set_query(Some(&n.to_string()))
    }
    Ok(u.to_string())
}
pub async fn refresh(a: &App, id: &str) -> Result<()> {
    let (m, c) = details(a, id).await?;
    store(&a.lock(), id, &m, &c, false).map(|_| ())
}
pub async fn add(a: &App, id: &str) -> Result<usize> {
    let (m, c) = details(a, id).await?;
    store(&a.lock(), id, &m, &c, true)
}
fn store(db: &Db, id: &str, m: &V, c: &V, enqueue: bool) -> Result<usize> {
    store_mode(db,id,m,c,enqueue,false)
}
fn store_mode(db:&Db,id:&str,m:&V,c:&V,enqueue:bool,save:bool)->Result<usize>{
    let f = id.starts_with('F');
    let label = if f {
        "Flame Comics"
    } else if id.starts_with('R') {
        txt(&m["provider"])
    } else {
        "Asura Scans"
    };
    let t = txt(&m["title"]);
    ensure!(!t.is_empty());
    let cover = if f {
        cdn(id[1..].parse()?, None, txt(&m["cover"]), &m["last_edit"])?
    } else {
        txt(&m["coverUrl"]).to_owned()
    };
    let mut desc = clean(txt(&m["description"]));
    for (k, label) in [
        ("artist", "Artist"),
        ("altTitles", "Other titles"),
        ("alternativeTitles", "Other titles"),
        ("status", "Status"),
        ("rating", "Rating"),
        ("bookmarkCount", "Followers"),
        ("popularityRank", "Rank"),
    ] {
        let s = if m[k].is_number() {
            scalar(&m[k])
        } else {
            strings(&m[k])
        };
        if !s.is_empty() {
            desc.push_str(&format!("\n{label} · {s}"))
        }
    }
    let tags = format!(
        "{} {}",
        txt(&m["type"]),
        strings(&m[if f { "tags" } else { "genres" }])
    );
    let tx = db.unchecked_transaction()?;
    let watching=tx.query_row("SELECT enabled FROM watches WHERE id=? AND (SELECT coalesce(parent,id) FROM series WHERE id=watches.id) NOT IN(SELECT id FROM removed)",[id],|r|r.get::<_,bool>(0)).unwrap_or(false);
    let mut count = 0;
    tx.execute(
        "UPDATE chapters SET available=-1 WHERE sid=? AND available=0",
        [id],
    )?;
    for x in c.as_array().context("missing chapter list")? {
        if !unlocked(x) {
            continue;
        }
        let n = scalar(&x[if f { "chapter" } else { "number" }]).parse::<f64>()?;
        ensure!(n.is_finite() && n.abs() < 1e9);
        let token = if f {
            ensure!(scalar(&x["series_id"]) == id[1..]);
            let k = txt(&x["token"]);
            ensure!(slug(k));
            k.to_owned()
        } else {
            n.to_string()
        };
        let cid = format!("{}{}", &id[..1], hash(&format!("{id}/{token}")));
        let mut name = format!("Chapter {n}");
        let title = txt(&x["title"]).trim();
        if !title.is_empty() {
            name.push_str(&format!(" - {title}"))
        }
        let stamp = if f {
            x["release_date"].as_i64().unwrap_or(0)
        } else {
            txt(&x["created_at"])
                .parse::<DateTime<Utc>>()
                .map(|t| t.timestamp())
                .unwrap_or(0)
        };
        if id.starts_with('R') {
            tx.execute(
                "INSERT OR REPLACE INTO feed_pages VALUES(?,?,?)",
                params![cid, txt(&m["source"]), x["pages"].to_string()],
            )?;
        }
        if watching && !enqueue && !save {
            tx.execute("INSERT OR IGNORE INTO native_jobs SELECT ?1,'Pending',0,0,?2 WHERE NOT EXISTS(SELECT 1 FROM chapters WHERE id=?1)",params![cid,now()])?;
        }
        tx.execute("INSERT INTO chapters(id,sid,name,n,pages,available,edition,stamp,changed) VALUES(?,?,?,?,0,0,?,?,?) ON CONFLICT(id) DO UPDATE SET name=excluded.name,n=excluded.n,stamp=excluded.stamp,available=CASE WHEN chapters.available=1 THEN 1 ELSE 0 END",params![cid,id,name,n,label,stamp,now()])?;
        tx.execute(
            "INSERT OR REPLACE INTO native_keys VALUES(?,?)",
            params![cid, token],
        )?;
        count += 1;
    }
    tx.execute("INSERT INTO series(id,title,author,lang,summary,tags,total,origin,changed) VALUES(?,?,?,'en',?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET title=excluded.title,author=excluded.author,summary=excluded.summary,tags=excluded.tags,total=excluded.total,changed=excluded.changed WHERE (title,author,summary,tags,total) IS NOT (excluded.title,excluded.author,excluded.summary,excluded.tags,excluded.total)",params![id,t,strings(&m["author"]),desc,tags,count,label,now()])?;
    tx.execute(
        "INSERT OR REPLACE INTO paths VALUES(?,0,?)",
        params![id, cover],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO watches VALUES(?,1,?,'Indexed')",
        params![id, now()],
    )?;
    if save {
        tx.execute("UPDATE watches SET enabled=0 WHERE id=?",[id])?;
        tx.execute("DELETE FROM removed WHERE id=(SELECT coalesce(parent,id) FROM series WHERE id=?)",[id])?;
    }
    if enqueue {tx.execute("UPDATE watches SET enabled=1 WHERE id=?",[id])?;}
    let queued = if enqueue {
        tx.execute(
            "DELETE FROM removed WHERE id=(SELECT coalesce(parent,id) FROM series WHERE id=?)",
            [id],
        )?;
        tx.execute("INSERT OR IGNORE INTO native_jobs(id,state,current,total,at) SELECT id,'Pending',0,0,? FROM chapters WHERE sid=? AND available=0 ORDER BY n,stamp,id",params![now(),id])?
    } else {
        0
    };
    tx.commit()?;
    Ok(queued)
}
fn flame_pages(x: &V, n: u64, k: &str) -> Result<Vec<String>> {
    ensure!(unlocked(x) && x["series_id"] == n && x["token"] == k);
    let images = x["images"].as_object().context("images")?;
    let mut entries: Vec<_> = images.iter().collect();
    if entries.iter().all(|(s, _)| s.parse::<usize>().is_ok()) {
        entries.sort_by_key(|(s, _)| s.parse::<usize>().unwrap())
    }
    entries
        .into_iter()
        .map(|(_, i)| cdn(n, Some(k), txt(&i["name"]), &x["release_date"]))
        .collect()
}
fn asura_pages(html: &str) -> Result<Vec<String>> {
    let props = astro(html);
    let x = props
        .iter()
        .find(|v| v["pages"].is_array())
        .context("no public pages")?;
    ensure!(unlocked(x));
    list(&x["pages"])
        .iter()
        .map(|p| {
            ensure!(
                p["tiles"].is_null() && unlocked(p),
                "protected page, read on Asura"
            );
            let u = txt(&p["url"]);
            url_ok(false, u)?;
            Ok(u.to_string())
        })
        .collect()
}
pub async fn pages(a: &App, id: &str, sid: &str) -> Result<Vec<String>> {
    if id.starts_with('R') {
        let row = data(&a.lock(), "SELECT urls FROM feed_pages WHERE id=?", id)?;
        return Ok(serde_json::from_str(txt(&row["urls"]))?);
    }
    let k = getkey(a, id)?;
    if sid.starts_with('F') {
        let n = sid[1..].parse::<u64>()?;
        ensure!(slug(&k));
        let o = flame(a, &format!("series/{n}/{k}.json?id={n}&token={k}")).await?;
        flame_pages(&o["chapter"], n, &k)
    } else {
        let s = getkey(a, sid)?;
        ensure!(slug(&s) && k.parse::<f64>().is_ok());
        asura_pages(&document(a, false, &format!("{AS}/comics/{s}/chapter/{k}")).await?)
    }
}
pub async fn image(a: &App, id: &str, n: usize) -> Result<(String, Vec<u8>)> {
    if n > 0
        && let Ok(types) = offline(id)
        && let Some(m) = types.get(n - 1)
        && matches!(
            m.as_str(),
            "image/jpeg" | "image/png" | "image/webp" | "image/gif" | "image/avif"
        )
    {
        let p = folder(id)?.join(n.to_string());
        if fs::metadata(&p).is_ok_and(|s| s.len() <= 24 << 20) {
            return Ok((m.clone(), fs::read(p)?));
        }
    }
    let path: String = {
        let db = a.lock();
        db.query_row("SELECT path FROM paths WHERE id=?1 AND n=?2 AND (?2=0 OR EXISTS(SELECT 1 FROM chapters WHERE id=?1 AND available>=0))",params![id,n],|r|r.get(0))?
    };
    let (m, b) = if id.starts_with('R') {
        feed_image(a,id,&path,if n==0{4<<20}else{24<<20}).await?
    } else if n == 0 {
        let u = url_ok(id.starts_with('F'), &path)?;
        ensure!(
            u.host_str() == Some("cdn.flamecomics.xyz")
                || u.path().contains("/covers/")
                || u.path().contains("/cover/")
        );
        bytes(
            a.public
                .get(u)
                .header("Referer", if id.starts_with('F') { FL } else { AS }),
            4 << 20,
        )
        .await?
    } else {
        fetch(a, id.starts_with('F'), &path, 24 << 20).await?
    };
    ensure!(matches!(
        m.as_str(),
        "image/jpeg" | "image/png" | "image/webp" | "image/gif" | "image/avif"
    ));
    Ok((m, b))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn routes() -> Result<()> {
        assert_eq!(
            build(
                r#"<script id="__NEXT_DATA__" type="application/json">{"buildId":"good-x"}</script>"#
            )?,
            "good-x"
        );
        assert!(url_ok(true, "https://flamecomics.xyz.example.org/x").is_err());
        assert!(url_ok(false, "https://127.0.0.1/").is_err());
        assert!(cdn(1, None, "../abc", &V::Null).is_err());
        let o = json!({"series":[{"series_id":1,"title":"X-Z","popularityRank":2},{"series_id":2,"title":"ZZ","popularityRank":1}]});
        assert_eq!(flame_list(&o, false, "")?[0]["id"], "F2");
        assert_eq!(flame_list(&o, false, "xz")?[0]["id"], "F1");
        Ok(())
    }
    #[test]
    fn asura_public() -> Result<()> {
        let html = r#"<astro-island props='{"title":[0,"Example"],"coverUrl":[0,"https://asurascans.com/a"],"publicUrl":[0,"/comics/example-12345678"],"seriesSlug":[0,"example"],"chapters":[1,[[0,{"number":[0,1]}],[0,{"number":[0,2],"is_premium":[0,true]}],[0,{"number":[0,3],"early_access_until":[0,"2099-01-01T00:00:00Z"]}]]]}'></astro-island>"#;
        let (m, c) = asura_details(html)?;
        let db = Db::open_in_memory()?;
        db.execute_batch(include_str!("../migrations/001.sql"))?;
        db.execute_batch(include_str!("../migrations/002.sql"))?;
        db.execute_batch(include_str!("../migrations/003.sql"))?;
        let id = asura_id(key(&m));
        assert_eq!(id, asura_id("example"));
        assert_eq!(store(&db, &id, &m, &c, false)?, 0);
        assert_eq!(store(&db, &id, &m, &c, true)?, 1);
        assert_eq!(store(&db, &id, &m, &c, true)?, 0);
        db.execute("UPDATE native_jobs SET state='Cancelled'", [])?;
        assert_eq!(store(&db, &id, &m, &c, true)?, 0);
        assert_eq!(
            data(&db, "SELECT total FROM series WHERE id=?", &id)?["total"],
            1
        );
        let mut more = c.clone();
        more.as_array_mut().unwrap().push(json!({"number":42}));
        store(&db, &id, &m, &more, false)?;
        store(&db, &id, &m, &more, false)?;
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM native_jobs WHERE state='Pending'",
                [],
                |r| r.get::<_, usize>(0)
            )?,
            1
        );
        db.execute("UPDATE watches SET enabled=0", [])?;
        more.as_array_mut().unwrap().push(json!({"number":43}));
        store(&db, &id, &m, &more, false)?;
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM native_jobs WHERE state='Pending'",
                [],
                |r| r.get::<_, usize>(0)
            )?,
            1
        );
        let pages = r#"<astro-island props='{"pages":[1,[[0,{"url":[0,"https://cdn.asurascans.com/a.webp"]}]]]}'></astro-island>"#;
        assert_eq!(asura_pages(pages)?.len(), 1);
        assert!(asura_pages(&pages.replace("\"url\"", "\"tiles\":[1,[]],\"url\"")).is_err());
        Ok(())
    }
    #[test]
    fn live_flame_capture() -> Result<()> {
        let Ok(dir) = std::env::var("FLAME_CAPTURE") else {
            return Ok(());
        };
        let load = |file: &str| -> Result<V> {
            let x: V = serde_json::from_slice(&fs::read(format!("{dir}/{file}"))?)?;
            Ok(x["pageProps"].clone())
        };
        let b = build(&fs::read_to_string(format!("{dir}/home"))?)?;
        assert!(slug(&b));
        let catalog = flame_list(&load("browse")?, false, "")?;
        assert!(!flame_list(&load("latest")?, true, "")?.is_empty());
        let o = load("fs")?;
        let n = o["series"]["series_id"].as_u64().unwrap();
        let id = format!("F{n}");
        assert!(catalog.iter().any(|x| x["id"] == id));
        let db = Db::open_in_memory()?;
        db.execute_batch(include_str!("../migrations/001.sql"))?;
        db.execute_batch(include_str!("../migrations/002.sql"))?;
        db.execute_batch(include_str!("../migrations/003.sql"))?;
        let count = store(&db, &id, &o["series"], &o["chapters"], true)?;
        assert_eq!(count, o["chapters"].as_array().unwrap().len());
        assert_eq!(store(&db, &id, &o["series"], &o["chapters"], true)?, 0);
        let x = load("fp")?;
        let c = &x["chapter"];
        let k = txt(&c["token"]);
        let paths = flame_pages(c, n, k)?;
        assert!(!paths.is_empty());
        assert_eq!(data(&db, "SELECT k FROM native_keys WHERE k=?", k)?["k"], k);
        println!(
            "{} titles, {} chapters, {} page references",
            catalog.len(),
            list(&o["chapters"]).len(),
            paths.len()
        );
        Ok(())
    }
}

pub fn folder(id: &str) -> Result<PathBuf> {
    ensure!((is(id) || id.starts_with('L')) && slug(id) && id.len() == 33);
    Ok(PathBuf::from(env::var("ALEX_HOME")?)
        .join("native")
        .join(id))
}
pub fn offline(id: &str) -> Result<Vec<String>> {
    let list: Vec<String> = serde_json::from_slice(&fs::read(folder(id)?.join("complete.json"))?)?;
    ensure!(!list.is_empty() && list.len() <= 5000);
    Ok(list)
}
pub fn queue(a: &App) -> Result<Vec<V>> {
    rows(
        &a.lock(),
        "SELECT j.*,c.name,s.title FROM native_jobs j JOIN chapters c USING(id) JOIN series s ON c.sid=s.id ORDER BY j.at DESC",
        [],
    )
}
pub fn submit(a: &App, id: &str, op: &str) -> Result<V> {
    let db = a.lock();
    let tx = db.unchecked_transaction()?;
    if op == "download" {
        ensure!(data(&tx, "SELECT available FROM chapters WHERE id=?", id)?["available"] == 0);
        folder(id)?;
        tx.execute("INSERT INTO native_jobs VALUES(?,'Pending',0,0,?) ON CONFLICT(id) DO UPDATE SET state='Pending',at=excluded.at WHERE state IN ('Failed','Cancelled')",params![id,now()])?;
    } else {
        tx.execute("UPDATE native_jobs SET state='Cancelled' WHERE id=? AND state IN ('Pending','Running')",[id])?;
    }
    tx.execute(
        "INSERT INTO audit VALUES(?,?)",
        params![now(), format!("{op} {id}")],
    )?;
    tx.commit()?;
    Ok(json!({"ok":true}))
}
async fn download(a: &App, id: &str) -> Result<()> {
    let dir = folder(id)?;
    fs::create_dir_all(&dir)?;
    if offline(id).is_err() {
        let paths = super::paths(a, id).await?;
        let mut types = vec![];
        for (i, path) in paths.iter().enumerate() {
            ensure!(
                data(&a.lock(), "SELECT state FROM native_jobs WHERE id=?", id)?["state"]
                    == "Running"
            );
            let free = space().context("storage unavailable")?;
            ensure!(
                free["warning"] == false && free["free"].as_u64().unwrap_or(0) > 1024 * 1024 * 1024
            );
            static BUFFER_SLOTS:tokio::sync::Semaphore=tokio::sync::Semaphore::const_new(3);
            let _slot=BUFFER_SLOTS.acquire().await?;
            ensure!(data(&a.lock(),"SELECT state FROM native_jobs WHERE id=?",id)?["state"]=="Running");
            let (m, b) = if id.starts_with('R') {
                feed_image(a, id, path, 24 << 20).await?
            } else {
                fetch(a, id.starts_with('F'), path, 24 << 20).await?
            };
            ensure!(
                !b.is_empty()
                    && matches!(
                        m.as_str(),
                        "image/jpeg" | "image/png" | "image/webp" | "image/gif" | "image/avif"
                    )
            );
            types.push(m);
            fs::write(dir.join("part"), b)?;
            fs::rename(dir.join("part"), dir.join((i + 1).to_string()))?;
            a.lock().execute(
                "UPDATE native_jobs SET current=?,total=? WHERE id=?",
                params![i + 1, paths.len(), id],
            )?;
        }
        ensure!(data(&a.lock(),"SELECT state FROM native_jobs WHERE id=?",id)?["state"]=="Running");
        fs::write(dir.join("pending.json"), serde_json::to_vec(&types)?)?;
        fs::rename(dir.join("pending.json"), dir.join("complete.json"))?;
    }
    let db = a.lock();
    let tx = db.unchecked_transaction()?;
    ensure!(data(&tx,"SELECT state FROM native_jobs WHERE id=?",id)?["state"]=="Running");
    tx.execute("UPDATE chapters SET available=1 WHERE id=?", [id])?;
    tx.execute("UPDATE native_jobs SET state='Stored' WHERE id=?", [id])?;
    tx.commit()?;
    Ok(())
}
const WORKERS:usize=16;
fn claim(db:&Db)->Result<Option<String>>{
    let tx=db.unchecked_transaction()?;
    let id=tx.query_row("UPDATE native_jobs SET state='Running',current=0,total=0 WHERE id=(SELECT id FROM native_jobs WHERE state='Pending' AND id NOT IN(SELECT id FROM active_downloads) ORDER BY at,rowid LIMIT 1) RETURNING id",[],|r|r.get::<_,String>(0)).optional()?;
    if let Some(key)=&id{tx.execute("INSERT INTO active_downloads VALUES(?)",[key])?;}
    tx.commit()?;
    Ok(id)
}
pub async fn worker(a: Arc<App>) {
    if a.lock().execute_batch("CREATE TEMP TABLE active_downloads(id TEXT PRIMARY KEY);UPDATE native_jobs SET state='Pending' WHERE state='Running';").is_err(){
        tracing::error!("download queue initialization failed");return
    }
    for _ in 0..WORKERS {
        let a=a.clone();
        tokio::spawn(async move{
            loop {
                let next=claim(&a.lock());
                let Ok(Some(id))=next else{sleep(Duration::from_secs(3)).await;continue};
                if let Err(e)=download(&a,&id).await{
                    tracing::warn!("native download {id}: {e}");
                    let _=a.lock().execute("UPDATE native_jobs SET state='Failed' WHERE id=? AND state='Running'",[&id]);
                }
                let _=a.lock().execute("DELETE FROM active_downloads WHERE id=?",[id]);
            }
        });
    }
}
#[cfg(test)]
mod worker_tests {
    use super::*;
    #[test] fn distinct_jobs()->Result<()>{
        let db=Db::open_in_memory()?;
        db.execute_batch("CREATE TABLE native_jobs(id TEXT PRIMARY KEY,state TEXT,current INTEGER,total INTEGER,at INTEGER);CREATE TEMP TABLE active_downloads(id TEXT PRIMARY KEY)")?;
        for i in 0..17 {db.execute("INSERT INTO native_jobs VALUES(?,'Pending',0,0,0)",[format!("F{i}")])?;}
        let mut ids=std::collections::HashSet::new();
        for _ in 0..WORKERS{assert!(ids.insert(claim(&db)?.unwrap()));}
        assert_eq!(ids.len(),16);
        db.execute("UPDATE native_jobs SET state='Pending' WHERE id='F0'",[])?;
        assert_eq!(claim(&db)?.unwrap(),"F16");assert!(claim(&db)?.is_none());
        Ok(())
    }
}
// Declarative providers. Only an administrator can install a repository.
pub fn registry(a: &App) -> Result<Vec<V>> {
    let file = a.dir.join("sources.json");
    if !file.exists() {
        return Ok(vec![]);
    }
    let entries: Vec<V> = serde_json::from_slice(&fs::read(file)?)?;
    for e in &entries {
        ensure!(
            txt(&e["id"]).starts_with("repo-")
                && slug(txt(&e["id"]))
                && !txt(&e["name"]).is_empty()
        )
    }
    Ok(entries)
}
fn provider(a: &App, source: &str) -> Result<V> {
    registry(a)?
        .into_iter()
        .find(|e| e["id"] == source)
        .context("provider disabled")
}
fn allowed(e: &V, path: &str) -> Result<Url> {
    let u = Url::parse(path)?;
    ensure!(
        u.scheme() == "https"
            && u.username().is_empty()
            && u.password().is_none()
            && u.port().is_none()
            && u.domain()
                .is_some_and(|h| list(&e["hosts"]).iter().any(|v| v == h))
    );
    Ok(u)
}
async fn catalog(a: &App, e: &V) -> Result<Vec<V>> {
    let o: V = if e["url"].is_string() {
        let _guard = RATE[0].lock().await;
        sleep(Duration::from_secs(1)).await;
        let (_, b) = bytes(a.public.get(allowed(e, txt(&e["url"]))?), 8 << 20).await?;
        serde_json::from_slice(&b)?
    } else {
        e.clone()
    };
    ensure!(o["api"] == 1);
    Ok(o["series"].as_array().context("missing series")?.clone())
}
pub async fn feed_search(a: &App, q: &Q) -> Result<V> {
    let source = q.get("source").context("source")?;
    let e = provider(a, source)?;
    let term = norm(q.get("q").map(String::as_str).unwrap_or(""));
    let offset = q
        .get("page")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, 500)
        * 40
        - 40;
    let mut c = catalog(a, &e).await?;
    if q.get("sort").is_some_and(|v| v == "latest") {
        c.sort_by_key(|x| std::cmp::Reverse(x["updated"].as_i64().unwrap_or(0)))
    }
    let mut items = vec![];
    for x in c
        .iter()
        .filter(|x| unlocked(x) && norm(txt(&x["title"])).contains(&term))
        .skip(offset)
        .take(41)
    {
        let key = txt(&x["id"]);
        ensure!(slug(key));
        let id = format!("R{}", hash(&format!("{source}/{key}")));
        let preview = allowed(&e, txt(&x["coverUrl"])).is_ok();
        let db = a.lock();
        db.execute(
            "INSERT OR REPLACE INTO feeds VALUES(?,?,?)",
            params![id, source, key],
        )?;
        if preview {
            db.execute(
                "INSERT OR REPLACE INTO paths VALUES(?,0,?)",
                params![id, txt(&x["coverUrl"])],
            )?;
        }
        items.push(json!({"id":id,"title":x["title"],"preview":preview}))
    }
    let more = items.len() > 40;
    items.truncate(40);
    Ok(json!({"fetchSourceManga":{"mangas":items,"hasNextPage":more}}))
}
async fn feed_details(a: &App, id: &str) -> Result<(V, V)> {
    let row = data(&a.lock(), "SELECT * FROM feeds WHERE id=?", id)?;
    let e = provider(a, txt(&row["source"]))?;
    let mut m = catalog(a, &e)
        .await?
        .into_iter()
        .find(|x| x["id"] == row["slug"] && unlocked(x))
        .context("series unavailable")?;
    m["provider"] = e["name"].clone();
    m["source"] = e["id"].clone();
    let chapters = m["chapters"].take();
    for ch in chapters
        .as_array()
        .context("missing chapters")?
        .iter()
        .filter(|x| unlocked(x))
    {
        ensure!((1..=5000).contains(&list(&ch["pages"]).len()));
        for path in list(&ch["pages"]) {
            allowed(&e, txt(path))?;
        }
    }
    Ok((m, chapters))
}
async fn feed_image(a: &App, id: &str, path: &str, cap: usize) -> Result<(String, Vec<u8>)> {
    let row = data(
        &a.lock(),
        "SELECT source FROM feed_pages WHERE id=?1 UNION ALL SELECT source FROM feeds WHERE id=?1",
        id,
    )?;
    let u = allowed(&provider(a, txt(&row["source"]))?, path)?;
    let _guard = RATE[0].lock().await;
    sleep(Duration::from_millis(500)).await;
    bytes(a.public.get(u), cap).await
}

fn public_chapters(c:&V)->Result<Vec<&V>> {
    Ok(c.as_array().context("missing chapters")?.iter().filter(|x|unlocked(x) && x["notice"]!=1).collect())
}
fn chapter_key(id:&str,x:&V)->Result<String>{
    if id.starts_with('F'){
        ensure!(scalar(&x["series_id"])==id[1..] && slug(txt(&x["token"])));
        Ok(txt(&x["token"]).to_string())
    }else{
        let n=scalar(&x["number"]).parse::<f64>()?;
        ensure!(n.is_finite());
        Ok(n.to_string())
    }
}
fn count_public(id:&str,c:&V)->Result<usize>{
    Ok(public_chapters(c)?.into_iter().filter_map(|x|chapter_key(id,x).ok()).collect::<std::collections::HashSet<_>>().len())
}
fn cache_count(db:&Db,id:&str,n:usize)->Result<()> {
    db.execute("INSERT OR REPLACE INTO flame_counts VALUES(?,?,?,0)",params![id,n,now()])?;
    Ok(())
}
pub async fn count_worker(a:Arc<App>){
    let mut failures=0;
    loop{
        if failures>=3 {sleep(Duration::from_secs(90)).await;failures=0;}
        let next=a.lock().query_row("SELECT id FROM flame_counts WHERE requested>0 ORDER BY requested DESC,rowid LIMIT 1",[],|r|r.get::<_,String>(0));
        let Ok(id)=next else {let _=tokio::time::timeout(Duration::from_secs(60),COUNT_WAKE.notified()).await; continue};
        let count=details(&a,&id).await.and_then(|(_,c)|count_public(&id,&c));
        if let Ok(n)=count{
            failures=0;
            let _=cache_count(&a.lock(),&id,n);
        }else{
            failures+=1;
            let _=a.lock().execute("UPDATE flame_counts SET requested=0,checked=CASE WHEN total IS NULL THEN ?1 ELSE ?1-604800+900 END WHERE id=?2",params![now(),id]);
        }
    }
}
fn filtered(db:&Db,all:Vec<V>,min:usize)->Result<(Vec<V>,usize,usize)>{
    let tx=db.unchecked_transaction()?;
    let mut keep=vec![];
    let (mut pending,mut failed)=(0,0);
    for mut item in all {
        let id=txt(&item["id"]);
        tx.execute("INSERT INTO flame_counts(id,requested) VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET requested=?2 WHERE requested=0 AND checked < ?2 - CASE WHEN total IS NULL THEN 900 ELSE 604800 END",params![id,now()])?;
        let (count,waiting)=tx.query_row("SELECT total,requested FROM flame_counts WHERE id=?",[id],|r|Ok((r.get::<_,Option<usize>>(0)?,r.get::<_,i64>(1)?)))?;
        if waiting>0{pending+=1;} if let Some(n)=count{
            if n>=min {item["count"]=json!(n);keep.push(item)}
        }else if waiting==0{failed+=1}
    }
    tx.commit()?;
    if pending>0 { COUNT_WAKE.notify_one(); }
    Ok((keep,pending,failed))
}
pub async fn preview(a:&App,id:&str,chapter:&str)->Result<V>{
    ensure!(is(id));
    let (m,c)=quick_details(a,id).await?;
    let rows=public_chapters(&c)?;
    if id.starts_with('F'){cache_count(&a.lock(),id,count_public(id,&c)?)?;}
    let mut entries=vec![];
    for x in rows{
        let Ok(k)=chapter_key(id,x) else {continue};
        let cid=hash(&format!("{id}/{k}"));
        let num=scalar(&x[if id.starts_with('F'){"chapter"}else{"number"}]);
        if chapter.is_empty(){
            entries.push(json!({"key":cid,"number":num,"title":txt(&x["title"])}));
        }else if chapter==cid {
            let urls:Vec<String>=if id.starts_with('R'){
                serde_json::from_value(x["pages"].clone())?
            }else if id.starts_with('F'){
                let n=id[1..].parse::<u64>()?;
                let o=flame(a,&format!("series/{n}/{k}.json?id={n}&token={k}")).await?;
                flame_pages(&o["chapter"],n,&k)?
            }else{
                let s=getkey(a,id)?;
                ensure!(slug(&s));
                asura_pages(&document(a,false,&format!("{AS}/comics/{s}/chapter/{k}")).await?)?
            };
            ensure!((1..=5000).contains(&urls.len()));
            let token=format!("T{}",uuid::Uuid::new_v4().simple());
            let db=a.lock();
            db.execute("DELETE FROM sample_pages WHERE expires<=? OR id IN(SELECT id FROM sample_pages ORDER BY rowid DESC LIMIT -1 OFFSET 15)",[now()])?;
            db.execute("INSERT INTO sample_pages VALUES(?,?,?,?)",params![token,id,serde_json::to_string(&urls)?,now()+7200])?;
            return Ok(json!({"via":token,"pages":urls.len(),"id":id,"number":num,"sample":true,"progress":{"page":1,"rev":0}}))
        }
    }
    ensure!(chapter.is_empty());
    let saved=a.lock().query_row("SELECT 1 FROM series WHERE id=? AND coalesce(parent,id) NOT IN(SELECT id FROM removed)",[id],|_|Ok(())).is_ok();
    Ok(json!({"id":id,"title":m["title"],"author":strings(&m["author"]),"description":clean(txt(&m["description"])),"chapters":entries,"saved":saved}))
}
pub async fn sample_image(a:&App,id:&str,n:usize)->Result<(String,Vec<u8>)>{
    ensure!(n>0);
    let r=data(&a.lock(),"SELECT sid,urls FROM sample_pages WHERE id=? AND expires>unixepoch()",id)?;
    let sid=txt(&r["sid"]);
    let urls:Vec<String>=serde_json::from_str(txt(&r["urls"]))?;
    let url=urls.get(n-1).context("page missing")?;
    let (m,b)=if sid.starts_with('R'){feed_image(a,sid,url,24<<20).await?}else{fetch(a,sid.starts_with('F'),url,24<<20).await?};
    ensure!(matches!(m.as_str(),"image/jpeg"|"image/png"|"image/webp"|"image/gif"|"image/avif"));
    Ok((m,b))
}
pub async fn save_only(a:&App,id:&str)->Result<()>{
    let (m,c)=details(a,id).await?;
    store_mode(&a.lock(),id,&m,&c,false,true)?;
    Ok(())
}
#[cfg(test)]
mod count_tests{
 use super::*;
 #[test] fn boundary()->Result<()>{
    let db=Db::open_in_memory()?;
    db.execute_batch("CREATE TABLE devices(id TEXT);")?;
    db.execute_batch(include_str!("../migrations/004.sql"))?;
    let items=vec![json!({"id":"F1"}),json!({"id":"F2"}),json!({"id":"F3"})];
    cache_count(&db,"F1",99)?;cache_count(&db,"F2",100)?;
    let (v,p,f)=filtered(&db,items,100)?;
    assert_eq!((v.len(),p,f),(1,1,0));assert_eq!(v[0]["id"],"F2");
    assert_eq!(count_public("F1",&json!([{"token":"x","series_id":1},{"token":"x","series_id":1},{"token":"y","series_id":1,"is_locked":true}]))?,1);
    Ok(())
 }
}
