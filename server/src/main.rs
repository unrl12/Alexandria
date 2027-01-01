mod archive;
mod thumb;
mod native;
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use rusqlite::{Connection as Db, params};
use serde::Deserialize;
use serde_json::{Value as V, json};
use std::{
    collections::BTreeMap as Map,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
fn space() -> Option<V> {
    let p = std::ffi::CString::new(std::env::var("ALEX_HOME").ok()?).ok()?;
    // statvfs writes a complete structure only on success.
    let mut b = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    let s = unsafe {
        if libc::statvfs(p.as_ptr(), b.as_mut_ptr()) != 0 {
            return None;
        }
        b.assume_init()
    };
    Some(
        json!({"total":s.f_blocks*s.f_frsize,"free":s.f_bavail*s.f_frsize,"warning":s.f_bavail<s.f_blocks/10}),
    )
}
fn now() -> i64 {
    Utc::now().timestamp()
}
fn rows(db: &Db, sql: &str, args: impl rusqlite::Params) -> Result<Vec<V>> {
    let mut q = db.prepare_cached(sql)?;
    let cols = q
        .column_names()
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>();
    let mut list = vec![];
    let mut stream = q.query(args)?;
    while let Some(r) = stream.next()? {
        let mut o = json!({});
        for (i, c) in cols.iter().enumerate() {
            use rusqlite::types::ValueRef::*;
            o[c] = match r.get_ref(i)? {
                Integer(v) => json!(v),
                Real(v) => json!(v),
                Text(v) => json!(String::from_utf8_lossy(v)),
                _ => V::Null,
            };
        }
        list.push(o)
    }
    Ok(list)
}
use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use hyper::{body::Incoming, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    net::{IpAddr, SocketAddr},
};
use subtle::ConstantTimeEq;
use tokio::time::{sleep, timeout};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        ServerConfig,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    },
};
use tower::ServiceExt;
#[derive(Deserialize)]
struct Site {
    host: String,
    bind: SocketAddr,
    origins: Vec<String>,
    interval: u64,
    #[serde(default)]
    chapter_interval: u64,
}
struct App {
    db: Mutex<Db>,
    http: reqwest::Client,
    public: reqwest::Client,
    dir: PathBuf,
    limit: tokio::sync::Semaphore,
    busy: std::sync::atomic::AtomicBool,
}
impl App {
    fn lock(&self) -> std::sync::MutexGuard<'_, Db> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }
}
struct Desk {
    app: Arc<App>,
    site: Site,
    key: Vec<u8>,
    sessions: Mutex<Map<String, (IpAddr, i64)>>,
    rate: Mutex<Map<(IpAddr, bool), (i64, u32)>>,
    origin: String,
    frames: String,
}
#[derive(Clone)]
struct User(String, bool, bool, bool);
type Shared = Arc<Desk>;
async fn guard(State(d): State<Shared>, mut req: Request, next: Next) -> Response {
    let ip = *req.extensions().get::<IpAddr>().unwrap();
    let path = req.uri().path().to_string();
    let login = path == "/api/v1/session";
    let headers = req.headers().clone();
    let h = |s: &str| headers.get(s).and_then(|v| v.to_str().ok()).unwrap_or("");
    if h("host") != &d.origin[8..]
        || req.method() == "POST" && !h("origin").is_empty() && h("origin") != d.origin
        || !h("forwarded").is_empty()
        || !h("x-forwarded-host").is_empty()
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let t = now();
    {
        let mut r = d.rate.lock().unwrap();
        r.retain(|_, v| t - v.0 < 60);
        let e = r.entry((ip, login)).or_insert((t, 0));
        e.1 += 1;
        if e.1 > if login { 8 } else { 800 } {
            return StatusCode::TOO_MANY_REQUESTS.into_response();
        }
    }
    if path.starts_with("/api/") && !login {
        let mut m = d.sessions.lock().unwrap();
        m.retain(|_, v| v.1 > t);
        let token = h("authorization").strip_prefix("Bearer ").unwrap_or("");
        let user = if m.get(token).is_some_and(|v| v.0 == ip) {
            User("owner".into(), true, true, true)
        } else {
            let Ok((profile, queue, catalog)) = d.app.lock().query_row(
                "SELECT profile,queue,EXISTS(SELECT 1 FROM mobile_catalog WHERE device=devices.id) FROM devices WHERE digest=?",
                [Sha256::digest(token).to_vec()],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?,r.get::<_,bool>(2)?)),
            ) else {
                return StatusCode::UNAUTHORIZED.into_response();
            };
            if path.ends_with("/events") || path.ends_with("/changes") {
                return StatusCode::FORBIDDEN.into_response();
            }
            User(profile, false, queue, queue && catalog)
        };
        req.extensions_mut().insert(user);
        if path == "/api/v1/logout" && req.method() == "POST" {
            m.remove(token);
        }
    }
    let mut r = next.run(req).await;
    let hd = r.headers_mut();
    for (k, v) in [
        ("cache-control", "no-store"),
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
        (
            "permissions-policy",
            "camera=(), microphone=(), geolocation=()",
        ),
        ("content-security-policy", &d.frames),
    ] {
        hd.insert(k, v.parse().unwrap());
    }
    r
}
async fn login(
    State(d): State<Shared>,
    axum::Extension(ip): axum::Extension<IpAddr>,
    Json(v): Json<V>,
) -> Response {
    let ok = bool::from(
        d.key
            .ct_eq(&Sha256::digest(v["key"].as_str().unwrap_or(""))[..]),
    );
    let _ = d.app.lock().execute(
        "INSERT INTO audit VALUES(?,?)",
        params![now(), if ok { "login" } else { "invalid key" }],
    );
    if !ok {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let token = uuid::Uuid::new_v4().simple().to_string();
    d.sessions
        .lock()
        .unwrap()
        .insert(token.clone(), (ip, now() + 43200));
    Json(json!({"token":token})).into_response()
}
fn local(ip: IpAddr) -> bool {
    ip.is_loopback()
        || matches!(ip,IpAddr::V4(v) if v.octets()[0]==100&&(64..128).contains(&v.octets()[1]))
}
fn valid_origin(s: &str) -> bool {
    reqwest::Url::parse(s)
        .is_ok_and(|u| u.scheme() == "https" && u.origin().ascii_serialization() == s)
}
async fn serve(
    app: Shared,
    tls: TlsAcceptor,
    listener: tokio::net::TcpListener,
    router: Router,
) -> std::io::Result<()> {
    let limit = Arc::new(tokio::sync::Semaphore::new(48));
    loop {
        let Ok((stream, peer)) = listener.accept().await else {
            sleep(Duration::from_millis(250)).await;
            continue;
        };
        if !local(peer.ip()) || app.site.bind.ip().is_loopback() && !peer.ip().is_loopback() {
            continue;
        }
        let _ = stream.set_nodelay(true);
        let Ok(permit) = limit.clone().try_acquire_owned() else {
            continue;
        };
        let (tls, router, app) = (tls.clone(), router.clone(), app.clone());
        tokio::spawn(async move {
            let _permit = permit;
            let Ok(Ok(stream)) = timeout(Duration::from_secs(6), tls.accept(stream)).await else {
                return;
            };
            if stream.get_ref().1.server_name() != Some(&app.site.host) {
                return;
            }
            let serve = service_fn(move |req: hyper::Request<Incoming>| {
                let mut req = req.map(Body::new);
                req.extensions_mut().insert(peer.ip());
                router.clone().oneshot(req)
            });
            let _ = timeout(
                Duration::from_secs(90),
                hyper::server::conn::http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(Duration::from_secs(8))
                    .max_buf_size(32768)
                    .serve_connection(TokioIo::new(stream), serve),
            )
            .await;
        });
    }
}
#[tokio::main(worker_threads = 3)]
async fn main() -> Result<()> {
    unsafe {
        libc::umask(0o077);
    }
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .init();
    let data = PathBuf::from(env::var("ALEX_HOME")?);
    let db = Db::open(data.join("library.db"))?;
    ensure!(
        db.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))? <= 1,
        "newer database"
    );
    db.execute_batch(include_str!("../migrations/001.sql"))?;
    db.execute_batch(include_str!("../migrations/002.sql"))?;
    db.execute_batch(include_str!("../migrations/003.sql"))?;
    db.execute_batch(include_str!("../migrations/004.sql"))?;
    db.execute_batch(include_str!("../migrations/005.sql"))?;
    native::seed_catalog(&db)?;
    db.busy_timeout(Duration::from_secs(8))?;
    let mut public = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(40))
        .redirect(reqwest::redirect::Policy::none());
    if let Ok(proxy) = env::var("ALEX_PUBLIC_PROXY") {
        public = public.proxy(reqwest::Proxy::https(proxy)?);
    }
    if let Ok(bundle) = env::var("ALEX_PUBLIC_CA") {
        for cert in reqwest::Certificate::from_pem_bundle(&fs::read(bundle)?)? {
            public = public.add_root_certificate(cert);
        }
    }
    let a = Arc::new(App {
        public: public.build()?,
        db: Mutex::new(db),
        http: reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(40))
            .redirect(reqwest::redirect::Policy::none())
            .build()?,
        dir: PathBuf::from(env::var("CREDENTIALS_DIRECTORY")?),
        limit: tokio::sync::Semaphore::new(5),
        busy: false.into(),
    });
    if env::args().nth(1).as_deref() == Some("migrate") {
        return archive::migrate(&a, &env::args().skip(2).collect::<Vec<_>>()).await;
    }
    let dir = PathBuf::from(env::var("CREDENTIALS_DIRECTORY")?);
    let site: Site = serde_json::from_slice(&fs::read(dir.join("site.json"))?)?;
    let origin = format!("https://{}:{}", site.host, site.bind.port());
    ensure!(
        local(site.bind.ip())
            && valid_origin(&origin)
            && site.origins.iter().all(|o| valid_origin(o))
    );
    let frames = format!(
        "default-src 'none'; script-src 'self'; connect-src 'self'; img-src 'self' blob: data:; style-src 'self' 'unsafe-inline'; frame-ancestors 'self' {}; base-uri 'none'; form-action 'self'",
        site.origins.join(" ")
    );
    let password = fs::read_to_string(dir.join("owner"))?;
    ensure!(password.trim().len() >= 32);
    let cert = CertificateDer::pem_file_iter(dir.join("alexandria.crt"))?
        .collect::<Result<Vec<_>, _>>()?;
    let key = PrivateKeyDer::from_pem_file(dir.join("alexandria.key"))?;
    let tls = TlsAcceptor::from(Arc::new(
        ServerConfig::builder_with_provider(Arc::new(
            tokio_rustls::rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(cert, key)?,
    ));
    let d = Arc::new(Desk {
        app: a.clone(),
        site,
        origin: origin.clone(),
        frames,
        key: Sha256::digest(password.trim()).to_vec(),
        sessions: Default::default(),
        rate: Default::default(),
    });
    let main = tokio::net::TcpListener::bind(d.site.bind).await?;
    tokio::spawn(native::worker(a.clone()));
    tokio::spawn(native::catalog_worker(a.clone()));
    tokio::spawn(native::count_worker(a.clone()));
    tokio::spawn(archive::monitor(a.clone()));
    if d.site.chapter_interval > 0 && !standalone(&a) {
        tokio::spawn(warm(a.clone(), d.site.chapter_interval));
    }
    let interval = d.site.interval.clamp(300, 86400);
    tokio::spawn(async move {
        loop {
            if !java_asleep() {
                BACKGROUND.scope((), sync(a.clone())).await;
            }
            sleep(Duration::from_secs(interval)).await;
        }
    });
    let mut stop = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {r=serve(d.clone(),tls,main,router(d))=>r?,_=stop.recv()=>{},_=tokio::signal::ctrl_c()=>{}}
    Ok(())
}
use axum::extract::{Path, Query};
type Q = Map<String, String>;
fn txt(v: &V) -> &str {
    v.as_str().unwrap_or("")
}
fn list(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn valid(s: &str) -> bool {
    !s.is_empty()
        && s.len() < 100
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}
fn data(d: &Db, s: &str, key: &str) -> Result<V> {
    rows(d, s, [key])?.pop().context("missing")
}
fn rev(d: &Db) -> i64 {
    d.query_row("SELECT coalesce(max(seq),0) FROM changes", [], |r| r.get(0))
        .unwrap_or(0)
}
fn req(a: &App, k: bool, path: &str) -> Result<reqwest::RequestBuilder> {
    let key = if k { "komga" } else { "suwayomi" };
    let v: V = serde_json::from_slice(&fs::read(a.dir.join("engines.json"))?)?;
    let c = &v[key];
    let base = txt(&c["url"]).trim_end_matches('/');
    let url = reqwest::Url::parse(base)?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url
                .host_str()
                .and_then(|s| s.parse::<IpAddr>().ok())
                .is_some_and(local)
            && url.query().is_none()
            && url.fragment().is_none()
            && url.username().is_empty()
            && url.password().is_none()
    );
    ensure!(!path.split('/').any(|p| matches!(p, "." | "..")));
    let full = format!("{base}/api/{path}");
    let mut r = if path == "graphql" {
        a.http.post(full)
    } else {
        a.http.get(full)
    };
    if !txt(&c["username"]).is_empty() {
        r = r.basic_auth(txt(&c["username"]), Some(txt(&c["password"])))
    }
    Ok(r)
}
async fn bytes(r: reqwest::RequestBuilder, cap: usize) -> Result<(String, Vec<u8>)> {
    let mut res = r
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("engine offline"))?;
    ensure!(
        res.status().is_success(),
        "engine HTTP {}",
        res.status().as_u16()
    );
    let mime = res
        .headers()
        .get("content-type")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .to_string();
    let mut out = vec![];
    while let Some(chunk) = res.chunk().await? {
        ensure!(out.len() + chunk.len() <= cap);
        out.extend(chunk)
    }
    Ok((mime, out))
}
tokio::task_local! { static BACKGROUND: (); }

fn java_asleep() -> bool {
    env::var_os("ALEX_JAVA_SOCKET").is_some() && !PathBuf::from(env::var_os("ALEX_JAVA_SOCKET").unwrap()).with_extension("ready").exists()
}

// Keep the connection open through the full response, including large page transfers.
async fn java_lease() -> Result<Option<tokio::net::UnixStream>> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Some(path) = env::var_os("ALEX_JAVA_SOCKET") else { return Ok(None) };
    let background = BACKGROUND.try_with(|_| ()).is_ok();
    if background { ensure!(!java_asleep(), "Java sleeping"); }
    let mut socket = tokio::net::UnixStream::connect(path).await?;
    socket.write_u8(if background { 0 } else { 1 }).await?;
    ensure!(timeout(Duration::from_secs(60), socket.read_u8()).await?? == 1, "Java unavailable");
    Ok(Some(socket))
}
async fn gql(a: &App, q: &str) -> Result<V> {
    let _lease = java_lease().await?;
    let (_, b) = bytes(
        req(a, false, "graphql")?.json(&json!({"query":q})),
        12 << 20,
    )
    .await?;
    let mut v: V = serde_json::from_slice(&b)?;
    ensure!(
        list(&v["errors"]).is_empty() && v["data"].is_object(),
        "Suwayomi rejected this operation or schema"
    );
    Ok(v["data"].take())
}
async fn kom(a: &App, path: &str) -> Result<Vec<V>> {
    let mut all = vec![];
    for n in 0..500 {
        let (_, b) = bytes(
            req(a, true, &format!("v1/{path}?page={n}&size=100"))?,
            4 << 20,
        )
        .await?;
        let mut v: V = serde_json::from_slice(&b)?;
        ensure!(v["content"].is_array());
        all.append(v["content"].as_array_mut().unwrap());
        if v["last"] == true || n + 1 >= v["totalPages"].as_i64().unwrap_or(i64::MAX) {
            return Ok(all);
        }
    }
    anyhow::bail!("pagination limit")
}
const F: &str = "id title author description genre sourceId source { name lang } chapters { totalCount } categories { nodes { name } }";
fn save_series(d: &Db, k: bool, x: &V) -> Result<String> {
    let id = if k {
        format!("K{}", txt(&x["id"]))
    } else {
        format!("S{}", x["id"].as_i64().context("id")?)
    };
    ensure!(valid(&id) && id.len() > 1);
    let m = if k { &x["metadata"] } else { x };
    let title = if txt(&m["title"]).is_empty() {
        txt(&x["name"])
    } else {
        txt(&m["title"])
    };
    ensure!(!title.is_empty());
    let names = |v: &V| {
        list(v)
            .iter()
            .map(|x| {
                if x.is_object() {
                    txt(&x["name"])
                } else {
                    txt(x)
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let author = if k {
        names(&m["authors"])
    } else {
        txt(&x["author"]).to_string()
    };
    let lang = if k {
        txt(&m["language"])
    } else {
        txt(&x["source"]["lang"])
    };
    let tags = if k {
        names(&m["genres"])
    } else {
        format!(
            "{} {}",
            names(&x["genre"]),
            names(&x["categories"]["nodes"])
        )
    };
    let total = if k {
        &x["booksCount"]
    } else {
        &x["chapters"]["totalCount"]
    };
    d.execute("INSERT INTO series(id,title,author,lang,summary,tags,total,origin,changed) VALUES(?,?,?,?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET title=excluded.title,author=excluded.author,lang=excluded.lang,summary=excluded.summary,tags=excluded.tags,total=excluded.total,origin=excluded.origin,changed=excluded.changed WHERE (title,author,lang,summary,tags,total,origin) IS NOT (excluded.title,excluded.author,excluded.lang,excluded.summary,excluded.tags,excluded.total,excluded.origin)",params![id,title,author,lang,txt(&m[if k{"summary"}else{"description"}]),tags,total.as_i64(),if k{"Komga"}else{txt(&x["source"]["name"])},now()])?;
    Ok(id)
}
async fn index(a: &App, k: bool) -> Result<String> {
    let (v, version) = if k {
        (kom(a, "series").await?, "REST v1".into())
    } else {
        let info = gql(a, "{aboutServer { version } __schema { queryType { fields { name args {name} } } }}").await?;
        let schema = list(&info["__schema"]["queryType"]["fields"])
            .iter()
            .find(|f| f["name"] == "mangas")
            .context("mangas")?;
        let paged = ["first", "offset"]
            .iter()
            .all(|arg| list(&schema["args"]).iter().any(|a| a["name"] == *arg));
        let mut catalog = Vec::new();
        loop {
            let pagination = if paged {
                format!(",first:100,offset:{}", catalog.len())
            } else {
                String::new()
            };
            let mut v=gql(a,&format!("{{ mangas(condition:{{inLibrary:true}}{pagination}) {{ totalCount nodes {{ {F} }} }} }}")).await?;
            let count = v["mangas"]["totalCount"].as_u64().context("count")?;
            ensure!(count <= 50000, "catalog exceeds limit");
            let items = v["mangas"]["nodes"].as_array_mut().context("series")?;
            let size = items.len();
            catalog.append(items);
            if catalog.len() as u64 == count {
                break;
            }
            ensure!(
                paged && size > 0 && (catalog.len() as u64) < count,
                "partial catalog"
            );
        }
        (catalog, txt(&info["aboutServer"]["version"]).to_string())
    };
    let db = a.lock();
    let tx = db.unchecked_transaction()?;
    for x in &v {
        save_series(&tx, k, x)?;
    }
    tx.commit()?;
    Ok(format!("{version} · {} titles", v.len()))
}
fn health(a: &App, key: &str, msg: &str) {
    let _ = a.lock().execute(
        "INSERT OR REPLACE INTO health VALUES(?,?,?)",
        params![key, now(), msg],
    );
}
fn standalone(a: &App) -> bool {
    fs::read(a.dir.join("engines.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<V>(&b).ok())
        .is_some_and(|v| v["native_only"] == true)
}
async fn sync(a: Arc<App>) {
    use std::sync::atomic::Ordering;
    if a.busy.swap(true, Ordering::SeqCst) {
        return;
    }
    if fs::read(a.dir.join("engines.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<V>(&b).ok())
        .is_some_and(|v| v["native_only"] == true)
    {
        health(&a, "Native", "Local index · refresh series on open");
        a.busy.store(false, Ordering::SeqCst);
        return;
    }
    let komga = async {
        let config: V = serde_json::from_slice(&fs::read(a.dir.join("engines.json"))?)?;
        if config["komga"].is_object() {
            index(&a, true).await
        } else {
            Ok("Disabled".to_string())
        }
    };
    let (k, s) = tokio::join!(komga, index(&a, false));
    for (name, result) in [("Komga", k), ("Suwayomi", s)] {
        health(
            &a,
            name,
            &result.unwrap_or_else(|e| {
                tracing::warn!("index failed {name}: {e}");
                "Unavailable · check authentication or schema".into()
            }),
        )
    }
    let _ = a.lock().execute(
        "DELETE FROM changes WHERE seq<(SELECT max(seq)-100000 FROM changes)",
        [],
    );
    let _ = a
        .lock()
        .execute("DELETE FROM audit WHERE at<?", [now() - 7776000]);
    a.busy.store(false, Ordering::SeqCst);
}
const C: &str =
    "id name chapterNumber scanlator pageCount isRead lastPageRead isDownloaded uploadDate";
async fn refresh(a: &App, s: &str, fetch: bool) -> Result<()> {
    ensure!(valid(s) && s.len() > 1);
    if native::is(s) {
        return native::refresh(a, s).await;
    }
    if standalone(a) && s.starts_with(['K', 'S']) {
        let missing = a.lock().query_row(
            "SELECT count(*) FROM chapters WHERE sid=? AND id NOT IN(SELECT id FROM copies)",
            [s],
            |r| r.get::<_, usize>(0),
        )?;
        ensure!(missing == 0, "missing local copies");
        return Ok(());
    }
    if s.starts_with('L') {
        return Ok(());
    }
    let k = s.starts_with('K');
    let id = &s[1..];
    let v = if k {
        kom(a, &format!("series/{id}/books")).await?
    } else {
        let n = id.parse::<i64>()?;
        if fetch {
            gql(
                a,
                &format!("mutation {{fetchChapters(input:{{mangaId:{n}}}){{chapters{{{C}}}}}}}"),
            )
            .await?["fetchChapters"]["chapters"]
                .take()
        } else {
            gql(
                a,
                &format!("{{ manga(id:{n}) {{chapters {{nodes {{{C}}}}}}}}}"),
            )
            .await?["manga"]["chapters"]["nodes"]
                .take()
        }
        .as_array()
        .context("chapters")?
        .clone()
    };
    let db = a.lock();
    let tx = db.unchecked_transaction()?;
    for x in &v {
        let id = if k {
            format!("K{}", txt(&x["id"]))
        } else {
            format!("S{}", x["id"].as_i64().context("id")?)
        };
        ensure!(valid(&id) && id.len() > 1);
        let pages = if k {
            &x["media"]["pagesCount"]
        } else {
            &x["pageCount"]
        };
        let title = if k {
            txt(&x["metadata"]["title"])
        } else {
            txt(&x["name"])
        };
        let n = if k {
            &x["metadata"]["numberSort"]
        } else {
            &x["chapterNumber"]
        };
        let avail = if k {
            if x["media"]["status"] == "READY" {
                2
            } else {
                -1
            }
        } else if x["isDownloaded"] == true {
            1
        } else {
            0
        };
        let stamp = if k {
            txt(&x["created"])
                .parse::<DateTime<Utc>>()
                .map(|v| v.timestamp())
                .unwrap_or(0)
        } else {
            x["uploadDate"].as_i64().unwrap_or(0) / 1000
        };
        tx.execute("INSERT INTO chapters(id,sid,name,n,pages,available,edition,stamp,changed) VALUES(?,?,?,?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET pages=excluded.pages,available=excluded.available,edition=excluded.edition,name=excluded.name,n=excluded.n,changed=excluded.changed WHERE (pages,available,name,n,edition) IS NOT (excluded.pages,excluded.available,excluded.name,excluded.n,excluded.edition)",params![id,s,if title.is_empty(){txt(&x["name"])}else{title},n.as_f64(),pages.as_i64().unwrap_or(0),avail,txt(&x["scanlator"]),stamp,now()])?;
        tx.execute("UPDATE chapters SET available=2,pages=(SELECT pages FROM copies WHERE id=?1) WHERE id=?1 AND EXISTS(SELECT 1 FROM copies WHERE id=?1)",[&id])?;
        let (page, done) = if k {
            (
                x["readProgress"]["page"].as_i64().unwrap_or(0),
                x["readProgress"]["completed"] == true,
            )
        } else {
            let p = x["lastPageRead"].as_i64().unwrap_or(0);
            (if p > 0 { p + 1 } else { 0 }, x["isRead"] == true)
        };
        if page > 0 || done {
            tx.execute(
                "INSERT OR IGNORE INTO progress VALUES(?,?,?,0,1,0,0,'owner')",
                params![id, page, done],
            )?;
        }
    }
    tx.execute(
        "UPDATE series SET total=?,changed=? WHERE id=? AND total IS NOT ?",
        params![v.len(), now(), s, v.len()],
    )?;
    tx.commit()?;
    Ok(())
}
fn chapters(user: &User, db: &Db, s: &str) -> Result<Vec<V>> {
    rows(
        db,
        "SELECT c.*,coalesce(p.page,0) page,coalesce(p.done,0) done,coalesce(p.mark,0) mark,coalesce(p.rev,0) rev,p.at FROM chapters c LEFT JOIN progress p ON p.id=c.id AND p.profile=?2 WHERE c.sid=?1 OR c.sid IN(SELECT id FROM series WHERE parent=?1) ORDER BY c.n,c.available DESC,c.id",
        [s, &user.0],
    )
}
fn library(user: &User, d: &Db, q: &Q) -> Result<V> {
    let arg = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
    let page = arg("page").parse::<i64>().unwrap_or(0).clamp(0, 100000);
    let min = arg("min").parse::<i64>().unwrap_or(0);
    let order = match arg("sort") {
        "length" => "s.total DESC",
        "recent" => "s.changed DESC",
        "continue" => "last DESC",
        _ => "s.title COLLATE NOCASE",
    };
    // Restrict ordinary shelves to a single page before joining chapters.
    let sql = if arg("filter").is_empty() && order!="last DESC"
        && arg("local").parse::<i64>().unwrap_or(0)==0
        && arg("unread").parse::<i64>().unwrap_or(0)==0 {
        format!("WITH selected AS MATERIALIZED (
            SELECT s.*,count(*) OVER() matches FROM series s
            WHERE s.parent IS NULL AND s.id NOT IN(SELECT id FROM removed)
            AND (s.title||' '||s.author||' '||s.tags||' '||s.category||' '||s.lang||' '||s.origin) LIKE ?1
            AND coalesce(s.total,0) BETWEEN ?2 AND ?7 AND s.id LIKE ?3 AND ?4=''
            AND s.author LIKE ?8 AND s.lang LIKE ?9 AND s.tags LIKE ?10 AND ?11=0 AND ?12=0
            ORDER BY {order},s.id LIMIT 48 OFFSET ?5)
            SELECT s.*,max(p.at) last,sum(CASE WHEN c.available>0 THEN 1 ELSE 0 END) local_count,
            sum(ifnull(p.done,0)) read_count,sum(ifnull(p.mark,0)) saved
            FROM selected s LEFT JOIN chapters c ON c.sid=s.id OR c.sid IN(SELECT id FROM series WHERE parent=s.id)
            LEFT JOIN progress p ON p.id=c.id AND p.profile=?6 GROUP BY s.id ORDER BY {order},s.id")
    } else {
    format!(
        "SELECT s.*,max(p.at) last,sum(CASE WHEN c.available>0 THEN 1 ELSE 0 END) local_count, sum(ifnull(p.done,0)) read_count,sum(ifnull(p.mark,0)) saved,count(*) OVER() matches FROM series s LEFT JOIN chapters c ON c.sid=s.id OR c.sid IN(SELECT id FROM series WHERE parent=s.id) LEFT JOIN progress p ON p.id=c.id AND p.profile=?6 WHERE s.parent IS NULL AND s.id NOT IN(SELECT id FROM removed) AND (s.title||' '||s.author||' '||s.tags||' '||s.category||' '||s.lang||' '||s.origin) LIKE ?1 AND coalesce(s.total,0)>=?2 AND s.id LIKE ?3 AND coalesce(s.total,0)<=?7 AND s.author LIKE ?8 AND s.lang LIKE ?9 AND s.tags LIKE ?10 GROUP BY s.id HAVING (?1 IS NOT NULL) AND (?4='' OR (?4='saved' AND saved>0) OR (?4='continue' AND last>0) OR (?4='unread' AND read_count=0) OR (?4='downloaded' AND local_count>0 AND local_count=count(c.id)) OR (?4='finished' AND read_count>0 AND read_count=count(c.id)) OR (?4='duplicates' AND EXISTS(SELECT 1 FROM series u WHERE u.id<>s.id AND u.title=s.title COLLATE NOCASE AND u.parent IS NULL)) OR (?4='ongoing' AND last>0 AND read_count<count(c.id)) OR (?4='missing' AND count(DISTINCT CAST(c.n AS INTEGER))<CAST(max(c.n) AS INTEGER)-CAST(min(c.n) AS INTEGER)+1)) AND local_count>=?11 AND (?12=0 OR s.total-read_count>=?12) ORDER BY {order},s.id LIMIT 48 OFFSET ?5"
    )
    };
    let items = rows(
        d,
        &sql,
        params![
            format!("%{}%", arg("q")),
            min,
            format!("{}%", arg("engine")),
            arg("filter"),
            page * 48,
            &user.0,
            arg("max").parse::<i64>().unwrap_or(i64::MAX),
            format!("%{}%", arg("author")),
            format!("%{}%", arg("lang")),
            format!("%{}%", arg("genre")),
            arg("local").parse::<i64>().unwrap_or(0),
            arg("unread").parse::<i64>().unwrap_or(0)
        ],
    )?;
    Ok(
        json!({"shelves":rows(d,"SELECT * FROM shelves ORDER BY name",[])?,"items":items,"cursor":rev(d),"page":page}),
    )
}
fn record(user: &User, db: &Db, v: &V) -> Result<V> {
    let id = txt(&v["id"]);
    let op = txt(&v["op"]);
    let other = txt(&v["other"]);
    let tx = db.unchecked_transaction()?;
    match op {
        "remove_series" | "restore_series" => {
            ensure!(user.1 && v["confirm"] == true);
            let root: String = tx.query_row(
                "SELECT coalesce(parent,id) FROM series WHERE id=?",
                [id],
                |r| r.get(0),
            )?;
            if op == "remove_series" {
                tx.execute(
                    "INSERT OR REPLACE INTO removed VALUES(?,?)",
                    params![root, now()],
                )?;
                tx.execute("UPDATE native_jobs SET state='Cancelled' WHERE state IN ('Pending','Running') AND id IN(SELECT c.id FROM chapters c JOIN series s ON c.sid=s.id WHERE coalesce(s.parent,s.id)=?)",[&root])?;
            } else {
                tx.execute("DELETE FROM removed WHERE id=?", [&root])?;
            }
            tx.execute(
                "INSERT INTO changes(kind,id,at) VALUES('series',?,?)",
                params![root, now()],
            )?;
        }
        "clear_history" | "forget_history" => {
            ensure!(v["confirm"] == true);
            if op == "clear_history" {
                tx.execute("DELETE FROM history WHERE profile=?", [&user.0])?;
            } else {
                tx.execute(
                    "DELETE FROM history WHERE profile=? AND id=?",
                    params![user.0, id],
                )?;
            }
        }
        "progress" => {
            let c = data(&tx, "SELECT pages FROM chapters WHERE id=?", id)?;
            let p = rows(
                &tx,
                "SELECT * FROM progress WHERE id=? AND profile=?",
                [id, &user.0],
            )?
            .pop()
            .unwrap_or(json!({"rev":0,"page":0,"done":0,"mark":0,"seconds":0}));
            if p["rev"] != v["rev"] {
                return Ok(json!({"conflict":p}));
            }
            let page = v["page"].as_i64().unwrap_or(p["page"].as_i64().unwrap());
            ensure!(page >= 0 && page <= c["pages"].as_i64().unwrap_or(0));
            if page > 0 && v["page"].is_number() {
                tx.execute(
                    "INSERT OR REPLACE INTO history VALUES(?,?,?)",
                    params![user.0, id, now()],
                )?;
            }
            let done = v["done"].as_bool().unwrap_or(p["done"] == 1);
            tx.execute("INSERT INTO activity VALUES(?,date('now'),?,?) ON CONFLICT(profile,day) DO UPDATE SET seconds=seconds+excluded.seconds,finished=finished+excluded.finished",params![user.0,v["seconds"].as_i64().unwrap_or(0).clamp(0,60),done && p["done"]!=1])?;
            let mark = v["mark"].as_bool().unwrap_or(p["mark"] == 1);
            tx.execute(
                "INSERT OR REPLACE INTO progress VALUES(?,?,?,?,?,?,?,?)",
                params![
                    id,
                    page,
                    done,
                    mark,
                    p["rev"].as_i64().unwrap() + 1,
                    now(),
                    p["seconds"].as_i64().unwrap()
                        + v["seconds"].as_i64().unwrap_or(0).clamp(0, 60),
                    user.0
                ],
            )?;
        }
        "shelf" => {
            let filters: Q = serde_json::from_value(v["filters"].clone())?;
            ensure!(valid(id) && filters.len() <= 16);
            tx.execute(
                "INSERT OR REPLACE INTO shelves VALUES(?,?)",
                params![id, serde_json::to_string(&filters)?],
            )?;
        }
        "forget" => {
            ensure!(v["confirm"] == true);
            tx.execute("DELETE FROM shelves WHERE name=?", [id])?;
        }
        "category" => {
            let name = txt(&v["category"]);
            ensure!(name.len() < 80);
            tx.execute(
                "UPDATE series SET category=?,changed=? WHERE id=?",
                params![name, now(), id],
            )?;
        }
        "merge" => {
            ensure!(v["confirm"] == true && id != other);
            let a = data(&tx, "SELECT * FROM series WHERE id=?", id)?;
            let b = data(&tx, "SELECT * FROM series WHERE id=?", other)?;
            ensure!(
                a["parent"].is_null()
                    && b["parent"].is_null()
                    && tx.query_row(
                        "SELECT count(*) FROM series WHERE parent=?",
                        [other],
                        |r| r.get::<_, i64>(0)
                    )? == 0
            );
            tx.execute(
                "UPDATE series SET parent=?,changed=? WHERE id=?",
                params![id, now(), other],
            )?;
        }
        "split" => {
            tx.execute("UPDATE chapters SET other=NULL WHERE sid=?1 OR other IN(SELECT id FROM chapters WHERE sid=?1)",[id])?;
            tx.execute(
                "UPDATE series SET parent=NULL,changed=? WHERE id=?",
                params![now(), id],
            )?;
        }
        "pair" => {
            ensure!(v["confirm"] == true && id != other);
            let x = data(&tx, "SELECT * FROM chapters WHERE id=?", id)?;
            let y = data(&tx, "SELECT * FROM chapters WHERE id=?", other)?;
            ensure!(
                x["other"].is_null()
                    && y["other"].is_null()
                    && x["pages"] == y["pages"]
                    && x["pages"] != 0
                    && x["sid"] != y["sid"]
                    && tx.query_row(
                        "SELECT count(DISTINCT coalesce(parent,id)) FROM series WHERE id IN (?,?)",
                        [txt(&x["sid"]), txt(&y["sid"])],
                        |r| r.get::<_, i64>(0)
                    )? == 1
            );
            tx.execute(
                "UPDATE chapters SET other=CASE WHEN id=?1 THEN ?2 ELSE ?1 END WHERE id IN (?1,?2)",
                params![id, other],
            )?;
        }
        "unpair" => {
            tx.execute(
                "UPDATE chapters SET other=NULL WHERE id=?1 OR other=?1",
                [id],
            )?;
        }
        _ => anyhow::bail!("operation"),
    }
    tx.execute(
        "INSERT INTO audit VALUES(?,?)",
        params![now(), format!("{op} {id}")],
    )?;
    tx.commit()?;
    Ok(json!({"ok":true,"cursor":rev(db)}))
}
async fn paths(a: &App, id: &str) -> Result<Vec<String>> {
    if let Some(ps) = archive::pages(a, id) {
        return Ok(ps);
    }
    let c = data(&a.lock(), "SELECT * FROM chapters WHERE id=?", id)?;
    let sid = txt(&c["sid"]);
    let mut result = vec![];
    if native::is(id) {
        if let Ok(ps) = native::offline(id) {
            return Ok(ps);
        }
        ensure!(c["available"] != -1);
        result = native::pages(a, id, sid).await?
    } else if id.starts_with('K') {
        for n in 1..=c["pages"].as_i64().unwrap_or(0).min(5000) {
            result.push(format!("v1/books/{}/pages/{n}", &id[1..]))
        }
    } else {
        let n = id[1..].parse::<i64>()?;
        let r = gql(
            a,
            &format!("mutation {{fetchChapterPages(input:{{chapterId:{n}}}){{pages}}}}"),
        )
        .await?;
        for (i, p) in list(&r["fetchChapterPages"]["pages"]).iter().enumerate() {
            let raw = txt(p).split('?').next().unwrap();
            let prefix = format!("/api/v1/manga/{}/chapter/", &sid[1..]);
            let rest = raw.strip_prefix(&prefix).context("page path")?;
            let (ch, idx) = rest.split_once("/page/").context("page format")?;
            ensure!(ch.parse::<i64>().is_ok() && idx == i.to_string());
            result.push(raw[5..].to_string())
        }
    }
    ensure!(!result.is_empty() && result.len() <= 5000);
    let db = a.lock();
    let tx = db.unchecked_transaction()?;
    tx.execute(
        "UPDATE chapters SET pages=? WHERE id=? AND pages!=?",
        params![result.len(), id, result.len()],
    )?;
    tx.execute("DELETE FROM paths WHERE id=?", [id])?;
    for (i, p) in result.iter().enumerate() {
        tx.prepare_cached("INSERT INTO paths VALUES(?,?,?)")?
            .execute(params![id, i + 1, p])?;
    }
    tx.commit()?;
    Ok(result)
}
async fn image(
    axum::Extension(user): axum::Extension<User>,
    State(d): State<Shared>,
    Path((id, n)): Path<(String, usize)>,
) -> Response {
    let a = &d.app;
    let Ok(_permit) = a.limit.acquire().await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    if !valid(&id) || id.len() < 2 {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if id.starts_with('T') {
        if !user.3 {return StatusCode::FORBIDDEN.into_response()}
        return match native::sample_image(a,&id,n).await {
            Ok((m,b))=>([("content-type",m)],b).into_response(),
            Err(_)=>StatusCode::BAD_GATEWAY.into_response()
        }
    }
    if n == 0
        && !native::is(&id)
        && !(user.1 && id.starts_with('S') && id[1..].parse::<u64>().is_ok())
        && data(&a.lock(), "SELECT id FROM series WHERE id=?", &id).is_err()
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let mut ids = vec![id.clone()];
    if n > 0
        && let Ok(x) = data(
            &a.lock(),
            "SELECT other FROM chapters x WHERE id=? AND pages=(SELECT pages FROM chapters WHERE id=x.other)",
            &id,
        )
        && x["other"].is_string()
    {
        ids.push(txt(&x["other"]).into())
    }
    for key in ids {
        if !native::is(&key)
            && let Ok((m,b)) = if n==0 {thumb::image(a,&key).await} else {archive::image(a,&key,n)}
        {
            return ([("content-type", m), ("x-edition", key)], b).into_response();
        }
        if key.starts_with('L') {
            continue;
        }
        if native::is(&key) {
            if let Ok((m,b)) = if n==0 {thumb::image(a,&key).await} else {native::image(a,&key,n).await} {
                return ([("content-type", m), ("x-edition", key)], b).into_response();
            }
            continue;
        }
        let k = key.starts_with('K');
        let path = if n == 0 {
            format!(
                "v1/{}/{}/thumbnail",
                if k { "series" } else { "manga" },
                &key[1..]
            )
        } else {
            let Some(p) = a
                .lock()
                .query_row(
                    "SELECT path FROM paths WHERE id=? AND n=?",
                    params![key, n],
                    |r| r.get::<_, String>(0),
                )
                .ok()
            else {
                continue;
            };
            p
        };
        let _lease = if k { None } else {
            match java_lease().await {
                Ok(lease) => lease,
                Err(_) => continue,
            }
        };
        if let Ok(r) = req(a, k, &path)
            && let Ok((m, b)) = bytes(r, 24 << 20).await
            && matches!(
                m.as_str(),
                "image/jpeg" | "image/png" | "image/webp" | "image/avif" | "image/gif"
            )
        {
            return ([("content-type", m), ("x-edition", key)], b).into_response();
        }
    }
    StatusCode::BAD_GATEWAY.into_response()
}
async fn handle(user: &User, a: &App, op: &str, q: Q, v: V) -> Result<V> {
    let arg = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
    let id = if v["id"].is_string() {
        txt(&v["id"])
    } else {
        arg("id")
    };
    ensure!(id.is_empty() || valid(id));
    match op{
 "preview"=>{ensure!(user.3);native::preview(a,id,arg("chapter")).await},
 "save_only"=>{ensure!(user.3 && native::is(id));native::save_only(a,id).await?;Ok(json!({"ok":true}))},
 "watch"=>{ensure!(user.3 && native::is(id) && v["enabled"].is_boolean());let db=a.lock();ensure!(db.execute("UPDATE watches SET enabled=? WHERE id=?",params![v["enabled"]==true,id])?==1);Ok(json!({"ok":true}))},
 "interval"=>{ensure!(user.1);let h=v["hours"].as_i64().context("hours")?;ensure!((1..=168).contains(&h));a.lock().execute("UPDATE preferences SET value=? WHERE name='hours'",[h])?;Ok(json!({"ok":true}))},
 "independence"=>{ensure!(user.1);let offline=standalone(a);let db=a.lock();Ok(json!({"standalone":offline,"hours":db.query_row("SELECT value FROM preferences WHERE name='hours'",[],|r|r.get::<_,i64>(0))?,"copies":db.query_row("SELECT count(*) FROM copies",[],|r|r.get::<_,i64>(0))?,"remaining":rows(&db,"SELECT s.id,s.title,count(c.id)-count(p.id) missing FROM series s LEFT JOIN chapters c ON s.id=c.sid LEFT JOIN copies p ON p.id=c.id WHERE substr(s.id,1,1) IN ('K','S') AND coalesce(s.parent,s.id) NOT IN(SELECT id FROM removed) GROUP BY s.id HAVING count(c.id)=0 OR count(c.id)>count(p.id)",[])?, "watches":rows(&db,"SELECT w.*,s.title FROM watches w JOIN series s ON w.id=s.id WHERE coalesce(parent,s.id) NOT IN(SELECT id FROM removed) ORDER BY s.title",[])?}))},
 "history"|"removed"=>{
 let offset=arg("page").parse::<usize>().unwrap_or(0).min(100000)*48;
 let db=a.lock();
 let mut items=if op=="history"{rows(&db,"SELECT h.id,h.at,c.name,c.sid,s.title,coalesce(p.page,1) page,c.pages FROM history h JOIN chapters c ON h.id=c.id JOIN series s ON c.sid=s.id LEFT JOIN progress p ON p.id=h.id AND p.profile=h.profile WHERE h.profile=? ORDER BY h.at DESC,h.rowid DESC LIMIT 49 OFFSET ?",params![user.0,offset])?}else{ensure!(user.1);rows(&db,"SELECT s.id,s.title,s.origin,r.at FROM removed r JOIN series s ON r.id=s.id ORDER BY r.at DESC,r.rowid DESC LIMIT 49 OFFSET ?",[offset])?};
 let more=items.len()>48;items.truncate(48);Ok(json!({"items":items,"more":more}))},
 "native_queue"=>Ok(json!(native::queue(a)?)),
 "download"|"cancel" if native::is(id)=>native::submit(a,id,op),
 "add"|"follow"|"update" if native::is(id)=>{ensure!(user.3);let queued=if op=="follow"{native::refresh(a,id).await?;let db=a.lock();db.execute("UPDATE watches SET enabled=1 WHERE id=?",[id])?;db.execute("DELETE FROM removed WHERE id=?",[id])?;0}else if op=="add"{native::add(a,id).await?}else{native::refresh(a,id).await?;0};a.lock().execute("INSERT INTO audit VALUES(?,?)",params![now(),format!("{op} {id}")])?;Ok(json!({"ok":true,"queued":queued}))},
 "search" if arg("source").starts_with("repo-")=>native::feed_search(a,&q).await,
 "search" if matches!(arg("source"),"flame"|"asura")=>native::search(a,&q).await,
 "compare"|"publish"=>{ensure!(!native::is(id));reconcile(a,user,id,&v).await},
 "library"=>library(user,&a.lock(),&q),
 "changes"=>Ok(json!(rows(&a.lock(),"SELECT * FROM changes WHERE seq>? ORDER BY seq LIMIT 500",[arg("after").parse::<i64>().unwrap_or(0)])?)),
 "device"=>{ensure!(user.1);let profile=txt(&v["profile"]);ensure!(valid(profile)&&valid(id));let token=format!("{}{}",uuid::Uuid::new_v4().simple(),uuid::Uuid::new_v4().simple());let db=a.lock();
 let device=uuid::Uuid::new_v4().simple().to_string();
 let tx=db.unchecked_transaction()?;
 let catalog=v["catalog"]==true && v["queue"]==true;
 tx.execute("INSERT INTO devices VALUES(?,?,?,?,?,?)",params![device,profile,id,Sha256::digest(&token).to_vec(),now(),v["queue"]==true])?;
 if catalog {tx.execute("INSERT INTO mobile_catalog VALUES(?)",[device])?;}
 tx.execute("INSERT INTO audit VALUES(?,?)",params![now(),format!("paired {id} catalog={catalog}")])?;
 tx.commit()?;Ok(json!({"token":token}))},
 "revoke"=>{ensure!(user.1);let db=a.lock();db.execute("DELETE FROM devices WHERE id=?",[id])?;db.execute("INSERT INTO audit VALUES(?,?)",params![now(),format!("revoked {id}")])?;Ok(json!({"ok":true}))},
 "status"=>{let db=a.lock();Ok(json!({"indexing":rows(&db,"SELECT * FROM tasks ORDER BY at DESC LIMIT 8",[])?,"suggestions":rows(&db,"SELECT s.id,s.title,s.origin,s.total FROM series s WHERE s.id NOT IN(SELECT id FROM removed) AND s.total>=100 AND s.parent IS NULL AND NOT EXISTS(SELECT 1 FROM chapters c JOIN progress p ON c.id=p.id WHERE p.profile=?1 AND c.sid=s.id AND (p.page>0 OR p.done=1)) ORDER BY s.total DESC,s.title LIMIT 6",[&user.0])?,"space":space(),"activity":rows(&db,"SELECT * FROM activity WHERE profile=? ORDER BY day DESC LIMIT 31",[&user.0])?,"catalog_control":user.3,"subscriptions":if user.3{rows(&db,"SELECT w.id,s.title,w.enabled FROM watches w JOIN series s ON s.id=w.id WHERE coalesce(parent,s.id) NOT IN(SELECT id FROM removed) ORDER BY s.title",[])?}else{vec![]},"queue_control":user.2,"standalone":standalone(a),"admin":user.1,"profile":user.0,"devices":if user.1{rows(&db,"SELECT id,label,profile,created,queue,EXISTS(SELECT 1 FROM mobile_catalog WHERE device=devices.id) AS catalog FROM devices",[])?}else{vec![]},"engines":rows(&db,"SELECT * FROM health",[])?,"busy":a.busy.load(std::sync::atomic::Ordering::SeqCst),"stats":rows(&db,"SELECT (SELECT count(*) FROM series WHERE coalesce(parent,id) NOT IN(SELECT id FROM removed)) titles,(SELECT count(*) FROM chapters) chapter_count,sum(done) completed,sum(mark) bookmarks,sum(seconds) seconds FROM progress WHERE profile=?",[&user.0])?,"log":if user.1{rows(&db,"SELECT * FROM audit ORDER BY rowid DESC LIMIT 20",[])?}else{vec![]},"cursor":rev(&db)}))},
 "series"=>{let s=data(&a.lock(),"SELECT *, (SELECT enabled FROM watches WHERE watches.id=series.id) watching,coalesce(parent,id) IN (SELECT id FROM removed) removed FROM series WHERE id=?",id)?;let linked=rows(&a.lock(),"SELECT id,title,origin FROM series WHERE parent=?",[id])?;let mut failed=vec![];
 for key in std::iter::once(id).chain(linked.iter().map(|x|txt(&x["id"]))){if !native::is(key) && refresh(a,key,false).await.is_err(){failed.push(key)}}
 let db=a.lock();Ok(json!({"standalone":standalone(a),"series":s,"linked":linked,"chapters":chapters(user,&db,id)?,"stale":failed,"similar":rows(&db,"SELECT id,title,origin,lang FROM series WHERE title=? COLLATE NOCASE AND id<>? AND parent IS NULL",params![txt(&s["title"]),id])?}))},
 "read"=>{let c=data(&a.lock(),"SELECT * FROM chapters WHERE id=?",id)?;let mut ids=vec![c.clone()];
 if let Some(other)=c["other"].as_str(){let alt=data(&a.lock(),"SELECT * FROM chapters WHERE id=?",other)?;if alt["pages"]==c["pages"]{ids.push(alt)};ids.sort_by_key(|x|-x["available"].as_i64().unwrap_or(0))}
 for x in ids{let key=txt(&x["id"]);if let Ok(ps)=paths(a,key).await{if key!=id&&Some(ps.len() as i64)!=c["pages"].as_i64(){continue}let progress=rows(&a.lock(),"SELECT * FROM progress WHERE id=? AND profile=?",[id,&user.0])?.pop().unwrap_or(json!({"page":1,"rev":0}));a.lock().execute("INSERT OR REPLACE INTO history VALUES(?,?,?)",params![user.0,id,now()])?;return Ok(json!({"id":id,"via":key,"pages":ps.len(),"progress":progress}))}}
 anyhow::bail!("no pages")},
 "sources"=>{let mut r=if arg("native")=="1"{json!({"sources":{"nodes":[]}})}else{gql(a,"{sources { nodes { id name lang } }}").await.unwrap_or(json!({"sources":{"nodes":[]},"offline":true}))};let items=r["sources"]["nodes"].as_array_mut().context("missing sources")?;items.insert(0,json!({"name":"Asura Scans · Rust","id":"asura","lang":"en"}));items.insert(0,json!({"name":"Flame Comics · Rust","id":"flame","lang":"en"}));for e in native::registry(a)?{items.push(json!({"id":e["id"],"name":e["name"],"lang":"en"}))}for x in r["sources"]["nodes"].as_array_mut().context("sources")?{if x["id"].is_number(){x["id"]=json!(x["id"].to_string())}}Ok(r)},
 "extensions" => {
    ensure!(user.1 && !standalone(a));
    gql(a, "{extensionStores{nodes{name indexUrl}} extensions{nodes{pkgName name lang versionName isInstalled hasUpdate storeIndexUrl}}}").await
 },
 "refreshStores" => {
    ensure!(user.1 && !standalone(a));
    gql(a, "mutation{fetchExtensions(input:{}){clientMutationId}}").await
 },
 "addStore" | "removeStore" => {
    ensure!(user.1 && !standalone(a) && v["confirm"] == true);
    let raw = txt(&v["url"]).trim();
    ensure!(raw.len() <= 2048);
    let url = reqwest::Url::parse(raw)?;
    ensure!(url.scheme() == "https" && url.username().is_empty()
        && url.password().is_none() && url.fragment().is_none());
    let method = if op == "addStore" { "addExtensionStore" } else { "removeExtensionStore" };
    let query = format!("mutation {{ {method}(input:{{indexUrl:{}}}){{clientMutationId}} }}",json!(raw));
    gql(a, &query).await
 },
 "pause"|"resume"=>{ensure!(v["confirm"]==true);let method=if op=="pause"{"stopDownloader"}else{"startDownloader"};let r=gql(a,&format!("mutation {{ {method}(input:{{}}){{downloadStatus{{state}}}} }}")).await?;a.lock().execute("INSERT INTO audit VALUES(?,?)",params![now(),op])?;Ok(r)},
 "summary"=>{let queue=BACKGROUND.scope((), gql(a,"{downloadStatus {state queue {state}}}")).await.ok();let db=a.lock();Ok(json!({"storage":space(),"busy":a.busy.load(std::sync::atomic::Ordering::SeqCst),"queue":queue.as_ref().and_then(|r|r["downloadStatus"]["queue"].as_array().map(Vec::len)),"unread_indexed":db.query_row("SELECT count(*) FROM chapters c LEFT JOIN progress p ON c.id=p.id AND p.profile=? WHERE coalesce(p.done,0)=0",[&user.0],|r|r.get::<_,i64>(0))?,"series":db.query_row("SELECT count(*) FROM series WHERE parent IS NULL AND id NOT IN(SELECT id FROM removed)",[],|r|r.get::<_,i64>(0))?}))},
 "queue" if standalone(a)=>{let jobs=rows(&a.lock(),"SELECT -j.rowid ref,j.state,j.current,j.total,c.name,s.title FROM native_jobs j JOIN chapters c USING(id) JOIN series s ON c.sid=s.id WHERE j.state IN ('Pending','Running') ORDER BY j.at,j.rowid",[])?;
 let queue:Vec<_>=jobs.iter().map(|j|json!({"state":j["state"],"progress":j["current"].as_f64().unwrap_or(0.)/j["total"].as_f64().unwrap_or(1.).max(1.),"chapter":{"id":j["ref"],"name":j["name"]},"manga":{"title":j["title"]}})).collect();
 Ok(json!({"downloadStatus":{"state":"Native","queue":queue}}))},
 "cancel" if standalone(a)&&id.starts_with("S-")=>{let key=a.lock().query_row("SELECT id FROM native_jobs WHERE rowid=?", [id[2..].parse::<i64>()?],|r|r.get::<_,String>(0))?;native::submit(a,&key,"cancel")},
 "queue"=>gql(a,"{downloadStatus {state queue {state progress tries chapter {id name} manga {id title}}}}").await,
 "search"=>{let source=arg("source").parse::<i64>()?;let term=arg("q");ensure!(term.len()<=150);let p=arg("page").parse::<usize>().unwrap_or(1).clamp(1,500);
 let kind=if term.is_empty(){"POPULAR"}else{"SEARCH"};
 gql(a,&format!("mutation {{fetchSourceManga(input:{{source:\"{source}\",type:{kind},page:{p},query:{}}}){{mangas{{id title}} hasNextPage}}}}",json!(term))).await},
 "add"|"update"|"download"|"cancel"|"install"|"upgrade"=>{
 ensure!(id.starts_with('S')&&id.len()>1);let n=&id[1..];
 if op=="download"{let pending=gql(a,"{downloadStatus{queue{chapter{id}}}}").await?;let queued=pending["downloadStatus"]["queue"].as_array().context("queue access")?;let chapter=n.parse::<i64>()?;if queued.iter().any(|q|q["chapter"]["id"]==chapter){return Ok(json!({"ok":true,"already_queued":true}))}let entry=data(&a.lock(),"SELECT available FROM chapters WHERE id=?",id)?;ensure!(entry["available"]==0)}
 let query=match op{
 "add"=>format!("updateManga(input:{{id:{},patch:{{inLibrary:true}}}}){{manga{{{F}}}}}",n.parse::<i64>()?),
 "update"=>{refresh(a,id,true).await?;return Ok(json!({"ok":true}))},
 "install"|"upgrade"=>{ensure!(v["confirm"]==id);format!("updateExtension(input:{{id:{},patch:{{{}:true}}}}){{extension{{name}}}}",json!(n),if op=="install"{"install"}else{"update"})},
 _=>format!("{}ChapterDownload(input:{{id:{}}}){{downloadStatus{{state}}}}",if op=="download"{"enqueue"}else{"dequeue"},n.parse::<i64>()?)};
 let r=gql(a,&format!("mutation {{ {query} }}")).await?;if op=="add"{save_series(&a.lock(),false,&r["updateManga"]["manga"])?;
 a.lock().execute("DELETE FROM removed WHERE id=(SELECT coalesce(parent,id) FROM series WHERE id=?)",[id])?;let outcome=enqueue_legacy(a,id).await;
 a.lock().execute("INSERT INTO audit VALUES(?,?)",params![now(),format!("add {id} downloads {outcome:?}")])?;
 return Ok(match outcome{Ok(n)=>json!({"ok":true,"queued":n}),Err(_)=>json!({"ok":true,"warning":"Added · check Suwayomi queue, some chapters could not be queued."})})}
 a.lock().execute("INSERT INTO audit VALUES(?,?)",params![now(),format!("{op} {id}")])?;Ok(json!({"ok":true}))},
 _=>record(user,&a.lock(),&v)
 }
}
async fn enqueue_legacy(a: &App, id: &str) -> Result<usize> {
    refresh(a, id, true).await?;
    let pending = gql(a, "{downloadStatus{queue{chapter{id}}}}").await?;
    let queued = pending["downloadStatus"]["queue"]
        .as_array()
        .context("missing queue")?;
    let mut ids = Vec::new();
    for row in rows(
        &a.lock(),
        "SELECT id FROM chapters WHERE sid=? AND available=0 ORDER BY n,id",
        [id],
    )? {
        let n = txt(&row["id"])
            .strip_prefix('S')
            .context("chapter")?
            .parse::<i64>()?;
        if !queued.iter().any(|q| q["chapter"]["id"] == n) {
            ids.push(n);
        }
    }
    for batch in ids.chunks(20) {
        let query = batch
            .iter()
            .map(|n| {
                format!("c{n}:enqueueChapterDownload(input:{{id:{n}}}){{downloadStatus{{state}}}}")
            })
            .collect::<Vec<_>>()
            .join(" ");
        let result = gql(a, &format!("mutation {{ {query} }}")).await?;
        ensure!(batch.iter().all(|n| result[format!("c{n}")].is_object()));
    }
    Ok(ids.len())
}
fn reply(r: Result<V>) -> Response {
    if r.as_ref()
        .err()
        .is_some_and(|e| e.to_string() == "source HTTP 403")
    {
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({"error":"Source refused access (403). Use its official site."})),
        )
            .into_response();
    }
    match r {
        Ok(v) => Json(v).into_response(),
        Err(e) => {
            tracing::warn!(
                "operation failed: {}",
                e.to_string()
                    .lines()
                    .next()
                    .unwrap_or("error")
                    .chars()
                    .take(100)
                    .collect::<String>()
            );
            (
                StatusCode::BAD_REQUEST,
                Json(json!({"error":"Request failed. Check engine access, schema or input."})),
            )
                .into_response()
        }
    }
}
async fn read(
    axum::Extension(user): axum::Extension<User>,
    State(d): State<Shared>,
    Path(op): Path<String>,
    Query(q): Query<Q>,
) -> Response {
    if op=="preview" && !user.3 {return StatusCode::FORBIDDEN.into_response()}
    let mobile_read = user.3 && match op.as_str() {
        "sources" => q.get("native").is_some_and(|s| s=="1"),
        "search" => q.get("source").is_some_and(|s| matches!(s.as_str(),"flame"|"asura") || s.starts_with("repo-")),
        _ => false
    };
    if !user.1 && !mobile_read && matches!(op.as_str(), "search" | "sources" | "extensions" | "changes") {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !matches!(
        op.as_str(),
        "library" | "preview"
            | "independence"
            | "status"
            | "changes"
            | "series"
            | "read"
            | "sources"
            | "extensions"
            | "summary"
            | "history"
            | "removed"
            | "native_queue"
            | "queue"
            | "search"
    ) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let _permit = d.app.limit.acquire().await;
    reply(handle(&user, &d.app, &op, q, V::Null).await)
}
async fn act(
    axum::Extension(user): axum::Extension<User>,
    State(d): State<Shared>,
    Json(v): Json<V>,
) -> Response {
    let op = txt(&v["op"]).to_owned();
    let mobile_action=user.3 && native::is(txt(&v["id"])) && matches!(op.as_str(),"save_only"|"add"|"follow"|"update"|"watch");
    if !user.1 && !mobile_action && op != "progress" && !(user.2 && matches!(op.as_str(), "download" | "cancel")) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if op == "sync" {
        tokio::spawn(sync(d.app.clone()));
        return Json(json!({"ok":true})).into_response();
    }
    let _permit = d.app.limit.acquire().await;
    reply(handle(&user, &d.app, &op, Q::new(), v).await)
}
async fn events(State(d): State<Shared>) -> impl IntoResponse {
    use axum::response::sse::{Event, Sse};
    Sse::new(futures_util::stream::unfold(d, |d| async move {
        sleep(Duration::from_secs(10)).await;
        let seq = rev(&d.app.lock());
        Some((
            Ok::<_, std::convert::Infallible>(Event::default().data(seq.to_string())),
            d,
        ))
    }))
}
fn router(d: Shared) -> Router {
    Router::new()
.route("/",get(||async{axum::response::Html(include_str!("../web/index.html"))}))
.route("/app.js",get(||async{([("content-type","application/javascript")],include_str!("../web/app.js"))}))
.route("/style.css",get(||async{([("content-type","text/css")],include_str!("../web/style.css"))}))
.route("/favicon.ico",get(||async{([("content-type","image/png")],include_bytes!("../web/icon.png").as_slice())}))
.route("/health",get(|State(d):State<Shared>|async move{let db=d.app.lock();Json(json!({"busy":d.app.busy.load(std::sync::atomic::Ordering::SeqCst),"low_space":space().map(|s|s["warning"].clone()),"database":db.execute_batch("SELECT 1").is_ok(),"engines":rows(&db,"SELECT name,at,status LIKE 'Unavailable%' AS failed FROM health WHERE name!='Capabilities'",[]).unwrap_or_default()}))}))
.route("/api/v1/session",post(login)).route("/api/v1/logout",post(||async{Json(json!({}))})).route("/api/v1/action",post(act)).route("/api/v1/image/{id}/{n}",get(image)).route("/api/v1/events",get(events)).route("/api/v1/{op}",get(read)).layer(DefaultBodyLimit::max(32000)).with_state(d.clone()).layer(middleware::from_fn_with_state(d,guard))
}

// Backend reconciliation is manual. Never write a stale or unapproved position.
async fn reconcile(a: &App, user: &User, id: &str, v: &V) -> Result<V> {
    ensure!(user.1 && id.len() > 1);
    let known = data(&a.lock(), "SELECT pages FROM chapters WHERE id=?", id)?;
    let k = id.starts_with('K');
    let key = &id[1..];
    let (page, done) = if k {
        let (_, b) = bytes(req(a, true, &format!("v1/books/{key}"))?, 1 << 20).await?;
        let o: V = serde_json::from_slice(&b)?;
        ensure!(o["id"] == key);
        let x = &o["readProgress"];
        (x["page"].as_i64().unwrap_or(0), x["completed"] == true)
    } else {
        let r = gql(
            a,
            &format!(
                "{{chapter(id:{}){{lastPageRead isRead}}}}",
                key.parse::<i64>()?
            ),
        )
        .await?;
        let c = &r["chapter"];
        ensure!(c.is_object());
        let p = c["lastPageRead"].as_i64().context("missing page")?;
        (if p > 0 { p + 1 } else { 0 }, c["isRead"] == true)
    };
    let remote = json!({"page":page,"done":done});
    if v["op"] == "compare" {
        return Ok(remote);
    }
    ensure!(v["confirm"] == true && v["remote"] == remote);
    let p = data(
        &a.lock(),
        "SELECT * FROM progress WHERE profile='owner' AND id=?",
        id,
    )?;
    ensure!(p["rev"] == v["rev"]);
    let local = p["page"].as_i64().context("page")?;
    let complete = p["done"] == 1;
    ensure!(
        local >= page
            && (!done || complete)
            && (complete || local > 0)
            && local <= known["pages"].as_i64().unwrap_or(0)
    );
    if k {
        let mut r = req(a, true, &format!("v1/books/{key}/read-progress"))?
            .json(&json!({"page":local,"completed":complete}))
            .build()?;
        *r.method_mut() = reqwest::Method::PATCH;
        ensure!(
            a.http
                .execute(r)
                .await
                .map_err(|_| anyhow::anyhow!("Komga unavailable"))?
                .status()
                .is_success()
        );
    } else {
        let q = format!(
            "mutation {{updateChapter(input:{{id:{key},patch:{{isRead:{complete},lastPageRead:{}}}}}){{chapter{{id}}}}}}",
            (local - 1).max(0)
        );
        ensure!(gql(a, &q).await?["updateChapter"]["chapter"]["id"] == key.parse::<i64>()?);
    }
    a.lock().execute(
        "INSERT INTO audit VALUES(?,?)",
        params![now(), format!("publish progress {id}")],
    )?;
    Ok(json!({"ok":true}))
}

async fn warm(a: Arc<App>, interval: u64) {
    loop {
        sleep(Duration::from_secs(interval.clamp(10, 3600))).await;
        let next=rows(&a.lock(),"SELECT s.id FROM series s LEFT JOIN tasks t ON s.id=t.id WHERE substr(s.id,1,1) IN ('K','S') AND coalesce(t.at,0)<unixepoch()-3600 ORDER BY coalesce(t.at,0),s.id LIMIT 1",[]).unwrap_or_default();
        let Some(row) = next.first() else { continue };
        let Ok(_guard) = a.limit.try_acquire() else {
            continue;
        };
        let key = txt(&row["id"]);
        if key.starts_with('S') && java_asleep() { continue; }
        let outcome = if BACKGROUND.scope((), refresh(&a, key, false)).await.is_ok() {
            "Indexed"
        } else {
            "Unavailable"
        };
        let _ = a.lock().execute(
            "INSERT OR REPLACE INTO tasks VALUES(?,?,?)",
            params![key, outcome, now()],
        );
    }
}
