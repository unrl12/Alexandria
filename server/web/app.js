const $ = (s) => document.querySelector(s),
  main = $("main"),
  side = $("aside"),
  out = $("output"),
  E = (s) =>
    String(s ?? "").replace(/[&<>"']/g, (c) => "&#" + c.charCodeAt(0) + ";"),
  opts = (items, v) =>
    items
      .map(
        ([id, n]) =>
          `<option value="${E(id)}" ${id == v ? "selected" : ""}>${E(n)}</option>`,
      )
      .join(""),
  btn = (cmd, label, id = "", cls = "") =>
    `<button class="${cls}" data-cmd="${cmd}" data-id="${E(id)}">${E(label)}</button>`,
  empty = (s) => `<div class="panel muted">${E(s)}</div>`,
  stamp = (n) => (n ? new Date(n * 1000).toLocaleString() : "—"),
  nav = ["Home", "Library", "Browse", "History", "Queue", "Settings"];
let timer,
  gen = 0,
  controller,
  observer,
  tailObserver,
  urls = [],
  detail,
  book,
  serial = Promise.resolve(),
  filters = {},
  browse = {},
  watch;
function toast(s) {
  out.textContent = s;
  out.hidden = false;
  clearTimeout(timer);
  timer = setTimeout(() => (out.hidden = true), 4500);
}
function prefs() {
  for (let k of ["theme", "size", "tone"])
    document.body.dataset[k] = localStorage[k] || "";
}
if (localStorage.size === "List") localStorage.size = "Standard";
prefs();
async function api(path, body, signal) {
  let r = await fetch("/api/v1/" + path, {
    method: body ? "POST" : "GET",
    headers: {
      Authorization: "Bearer " + sessionStorage.alex,
      "Content-Type": "application/json",
    },
    body: body ? JSON.stringify(body) : undefined,
    signal,
  });
  if (r.status === 401) {
    delete sessionStorage.alex;
    login();
    throw Error("Unlock with your owner key.");
  }
  if (r.status === 502 && !path.startsWith("image/"))
    throw Error(
      "Source refused access. Open its official site to check availability.",
    );
  if (!r.ok)
    throw Error(
      r.status === 429
        ? "Slow down and retry in a minute."
        : "Request failed. Check engine access and server status.",
    );
  return path.startsWith("image/") ? r.blob() : r.json();
}
const act = (op, id, x) => api("action", { op, id, ...x });
function reset() {
  stopPreload();
  gen++;
  controller?.abort();
  controller = new AbortController();
  observer?.disconnect();
  tailObserver?.disconnect();
  clearInterval(watch);
  urls.forEach((u) => URL.revokeObjectURL(u));
  urls = [];
  main.className = "";
  book = null;
  window.scrollTo(0, 0);
}
function login() {clearThumbs();
  collection = chapterSpot = feed = null;
  reset();
  side.hidden = true;
  main.innerHTML = `<form class="login"><center><img width="96" src="/favicon.ico"></center><h1>Alexandria</h1><input aria-label="Owner key" type="password" placeholder="Owner key" required autocomplete="current-password"><button class="primary">Unlock library</button></form>`;
  $("form").onsubmit = async (e) => {
    e.preventDefault();
    try {
      sessionStorage.alex = (
        await api("session", { key: $("input").value })
      ).token;
      route();
    } catch (err) {
      toast(err.message);
    }
  };
}
let shelves = [];
// Compressed covers only. Each route owns the object URLs it displays.
const thumbCache = new Map(), thumbLinks = new Map();
let thumbBytes = 0, thumbEpoch = 0;
function releaseThumb(img) {
  const u = thumbLinks.get(img);
  if (!u) return;
  thumbLinks.delete(img);
  img.removeAttribute("src");
  URL.revokeObjectURL(u);
}
function clearThumbs() {
  ++thumbEpoch;
  thumbCache.clear();
  thumbBytes = 0;
  thumbLinks.forEach((_, img) => releaseThumb(img));
}
function rememberThumb(key, blob) {
  if (!blob.size || blob.size > 2 * 1024 * 1024) return;
  thumbBytes -= thumbCache.get(key)?.blob.size || 0;
  thumbCache.delete(key);
  thumbCache.set(key, {blob, until: Date.now() + 15 * 60 * 1000});
  thumbBytes += blob.size;
  while (thumbCache.size > 180 || thumbBytes > 16 * 1024 * 1024) {
    const k = thumbCache.keys().next().value;
    thumbBytes -= thumbCache.get(k).blob.size;
    thumbCache.delete(k);
  }
}
function pictures() {
  const g = gen, epoch = thumbEpoch, signal = controller.signal;
  const waiting = new Map(), active = new Map();
  const valid = () => g === gen && epoch === thumbEpoch && !signal.aborted;
  signal.addEventListener("abort", () => {
    waiting.clear();
    active.forEach(task => task.abort());
    thumbLinks.forEach((_, img) => releaseThumb(img));
  }, {once:true});
  function paint(img, blob) {
    if (!valid() || !img.isConnected || thumbLinks.has(img)) return;
    const u = URL.createObjectURL(blob);
    thumbLinks.set(img, u);
    img.decoding = "async";
    img.src = u;
  }
  function queue(img) {
    const k = img.dataset.pic, hit = thumbCache.get(k);
    if (hit && hit.until > Date.now()) {
      thumbCache.delete(k);
      thumbCache.set(k, hit);
      paint(img, hit.blob);
      return;
    }
    if (!waiting.has(k)) waiting.set(k, new Set());
    waiting.get(k).add(img);
  }
  async function fetchCover(key) {
    const request = new AbortController();
    active.set(key, request);
    try {
      const blob = await api("image/" + key, null, request.signal);
      if (!valid() || request.signal.aborted) return;
      rememberThumb(key, blob);
      waiting.get(key)?.forEach(img => paint(img, blob));
    } catch {
      if (!valid() || request.signal.aborted) return;
      waiting.get(key)?.forEach(img => {
        if (img.closest(".book")) return;
        img.alt = "Cover unavailable · tap to retry";
        img.onclick = () => {
          if (!valid() || !img.isConnected) return;
          img.onclick = null;
          queue(img);
          pump();
        };
      });
    } finally {
      if (!request.signal.aborted) waiting.delete(key);
      active.delete(key);
      pump();
    }
  }
  function pump() {
    if (!valid() || active.size >= 4) return;
    const ranked = [];
    waiting.forEach((nodes, key) => {
      if (active.has(key)) return;
      let gap = Infinity;
      for (const img of nodes) {
        const r = img.getBoundingClientRect();
        gap = Math.min(gap, Math.max(0, -r.bottom, r.top - innerHeight));
      }
      ranked.push({key, gap});
    });
    ranked.sort((a,b) => a.gap - b.gap);
    for (const {key,gap} of ranked) {
      // Keep at least one request slot free when only off-screen covers remain.
      if (active.size >= (gap > 0 ? 3 : 4)) break;
      fetchCover(key);
    }
  }
  observer = new IntersectionObserver(entries => {
    if (!valid()) return;
    for (const {target:img,isIntersecting} of entries) {
      if (isIntersecting) {
        if (!thumbLinks.has(img)) queue(img);
      } else {
        releaseThumb(img);
        const k = img.dataset.pic, nodes = waiting.get(k);
        if (nodes && nodes.delete(img) && !nodes.size) {
          waiting.delete(k);
          active.get(k)?.abort();
        }
      }
    }
    pump();
  }, {rootMargin:"450px 0px"});
  main.querySelectorAll("[data-pic]").forEach(img => observer.observe(img));
}

// Fetch ahead into memory only. Decode nearby pages, keeping far-ahead images compressed.
let releaseReader = null;
function stopPreload() {
  releaseReader?.();
  releaseReader = null;
}
function preloadReader() {
  stopPreload();
  const g = gen, strip = main.querySelector(".strip");
  const pages = Array.from(strip.querySelectorAll(".sheet"));
  if (!pages.length) return;
  const paged = main.classList.contains("paged");
  const memory = (navigator.deviceMemory || 4) <= 2 ? 18 : 32;
  const budget = memory * 1048576;
  const slots = new Map(), pending = new Map(), failed = new Set();
  let focus = Math.max(0, Math.min(pages.length - 1, book.p - 1));
  let wanted = [], frame = 0, closed = false, size = 0;
  let previous = -1, maxReach = 4;
  function detach(n, item) {
    const img = pages[n];
    if (item.url) {
      img.onload = img.onerror = null;
      img.removeAttribute("src");
      URL.revokeObjectURL(item.url);
      item.url = null;
    }
  }
  function evict(n) {
    const item = slots.get(n);
    if (!item) return;
    detach(n, item);
    size -= item.blob.size;
    slots.delete(n);
  }
  function unavailable(n) {
    const img = pages[n];
    failed.add(n);
    img.alt = "Image unavailable · tap to retry";
    img.onclick = e => {
      e.stopPropagation();
      img.onclick = null;
      img.alt = "Page " + (n+1);
      failed.delete(n);
      pump();
    };
  }
  function attach(n, item) {
    if (item.url) return;
    const img = pages[n];
    if (!paged && !img.style.aspectRatio) img.style.minHeight = "80vh";
    img.decoding = "async";
    img.onload = () => {
      if (closed || slots.get(n) !== item) return;
      if (!paged && img.naturalWidth && img.naturalHeight) {
        img.style.aspectRatio = img.naturalWidth + " / " + img.naturalHeight;
        img.style.minHeight = "0";
      }
      schedule();
    };
    img.onerror = () => {
      if (closed || slots.get(n) !== item) return;
      evict(n);
      unavailable(n);
    };
    img.src = item.url = URL.createObjectURL(item.blob);
  }
  function paint() {
    for (const [n,item] of slots) {
      const near = paged ? Math.abs(n-focus)<=1 :
        n===focus || n===focus+1 || (pages[n].getBoundingClientRect().top < innerHeight+150 &&
        pages[n].getBoundingClientRect().bottom > -150);
      if (near) attach(n,item);
      else detach(n,item);
    }
  }
  function trim() {
    // Drop the farthest speculative page first. Don't refetch until the reader advances.
    for (let d=4; d>=1 && size>budget; --d) {
      if (d===1 && slots.has(focus-1)) {
        evict(focus-1);
        previous = -1;
        wanted = wanted.filter(n=>n!==focus-1);
      }
      if (size>budget && slots.has(focus+d)) {
        evict(focus+d);
        maxReach = d-1;
        wanted = wanted.filter(n=>n<=focus+maxReach);
      }
    }
  }
  async function load(n) {
    const ac = new AbortController();
    pending.set(n, ac);
    try {
      const blob = await api("image/"+pages[n].dataset.pic, null, ac.signal);
      if (closed || g!==gen || ac.signal.aborted || !wanted.includes(n)) return;
      if (!blob.size) throw Error("Empty image");
      slots.set(n,{blob,url:null});
      size += blob.size;
      trim();
      paint();
    } catch (e) {
      if (!closed && g===gen && !ac.signal.aborted) unavailable(n);
    } finally {
      if (pending.get(n)===ac) pending.delete(n);
      pump();
    }
  }
  function pump() {
    if (closed || g!==gen || document.hidden) return;
    for (const n of wanted) {
      if (pending.size >= 3) break;
      if (!slots.has(n) && !pending.has(n) && !failed.has(n)) load(n);
    }
  }
  function update(n) {
    if (closed || gen!==g) return;
    n = Math.min(pages.length-1, Math.max(0,n));
    if (n!==focus || !wanted.length) {
      focus=n;
      maxReach=4;
      previous=n-1;
      wanted=[n,n+1,n+2,previous,n+3,n+4].filter(i=>pages[i]);
      for (const [i,ac] of pending) {
        if (!wanted.includes(i)) {pending.delete(i);ac.abort();}
      }
      for (const i of slots.keys()) if (!wanted.includes(i)) evict(i);
    }
    paint();
    pump();
  }
  function measure() {
    frame=0;
    if (closed || g!==gen || document.hidden) return;
    if (paged) return update(Math.round(strip.scrollLeft / Math.max(strip.clientWidth,1)));
    let low=0, high=pages.length-1;
    while (low<high) {
      const mid=(low+high)>>1;
      if (pages[mid].getBoundingClientRect().bottom <= innerHeight*.45) low=mid+1;
      else high=mid;
    }
    update(low);
  }
  function schedule() {
    if (!frame && !closed) frame=requestAnimationFrame(measure);
  }
  function visible() {
    if (!document.hidden) return schedule();
    for (const ac of pending.values()) ac.abort();
    pending.clear();
  }
  const scroller = paged ? strip : window;
  scroller.addEventListener("scroll",schedule,{passive:true});
  window.addEventListener("resize",schedule);
  document.addEventListener("visibilitychange",visible);
  releaseReader=()=>{
    closed=true;
    cancelAnimationFrame(frame);
    scroller.removeEventListener("scroll",schedule);
    window.removeEventListener("resize",schedule);
    document.removeEventListener("visibilitychange",visible);
    for (const ac of pending.values()) ac.abort();
    pending.clear();
    for (const n of slots.keys()) evict(n);
  };
  update(focus);
}

const cover = (id) => `<img alt="" data-pic="${E(id)}/0">`,
  grid = (items, discover = false) =>
    `<section class="grid">${tiles(items,discover)}</section>`,
  tiles = (items, discover) => items.map((x) => {
      const title = E(x.title), id = E(x.id);
      const art = (x.preview === false ? '<span class="noart"></span>' : cover(x.id)) + `<b>${title}${Number.isInteger(x.count)?'<br><small>'+x.count+' chapters</small>':''}</b>`;
      return discover
        ? `<button type="button" class="book" data-cmd="${/^[FAR]/.test(id)?"preview":"add"}" data-id="${id}" title="${title}" aria-label="Preview ${title}">${art}</button>`
        : `<a class="book" href="#Series/${id}" title="${title}">${art}</a>`;
    }).join("");
function status(s) {
  return (
    s.engines
      .filter((x) => x.name != "Capabilities")
      .map(
        (x) =>
          `<div class="line row"><b class="grow">${E(x.name)}</b>${E(x.status)} <span class="muted">${stamp(x.at)}</span></div>`,
      )
      .join("") || empty("Waiting for the first catalog sync.")
  );
}
// Keep only the active collection in this tab. Images are still released on exit.
let collection, chapterSpot, feed;
window.history.scrollRestoration = "manual";
function remember(link) {
  const page = location.hash.slice(1) || "Home";
  const spot = { page, key: link.getAttribute("href") || link.dataset.id,
    y: scrollY, top: link.getBoundingClientRect().top };
  if (page.startsWith("Series/")) chapterSpot = spot;
  else if (["Home","Library","Browse","History","Removed"].includes(page)) {
    collection = {...spot, feed, filters: {...filters}, browse: {...browse}};
    chapterSpot = null;
  }
}
function returnTo(spot) {
  if (!spot) return;
  const item = [...main.querySelectorAll("a[href], .book[data-id]")].find(el =>
    (el.getAttribute("href") || el.dataset.id) === spot.key);
  const target = item ? scrollY + item.getBoundingClientRect().top - spot.top : spot.y;
  window.scrollTo(0, Math.max(0,target));
  if (item) item.focus({preventScroll:true});
}
function compact(items) {
  return items.map(({id,title,preview,matches,count}) => ({id,title,preview,matches,count}));
}
function infinite(first, more, fetchBatch, render, generation, previous, visits=false) {
  const state = feed = {items: visits ? first : compact(first), more, next: previous?.next || 1};
  const seen = new Set(first.map(x => String(x.id)));
  return () => {
    if (!more || !first.length || generation !== gen) return;
    const container = main.querySelector(".grid, .visits");
    const tail = document.createElement("div");
    tail.setAttribute("role", "status");
    tail.className = "scrollTail";
    container.after(tail);
    let next = state.next, busy = false;
    const watchTail = new IntersectionObserver(entries => {
      if (entries.some(e => e.isIntersecting)) load();
    }, {rootMargin:"550px 0px"});
    tailObserver = watchTail;
    async function load() {
      if (busy || generation !== gen || !tail.isConnected) return;
      busy = true;
      watchTail.disconnect();
      tail.textContent = "Loading…";
      try {
        const batch = await fetchBatch(next);
        if (generation !== gen) return;
        const fresh = batch.items.filter(x => {
          const key = String(x.id);
          if (seen.has(key)) return false;
          seen.add(key);
          return true;
        });
        state.more = batch.more && fresh.length > 0;
        state.next = next + 1;
        state.items.push(...(visits ? fresh : compact(fresh)));
        if (fresh.length) {
          const fragment = document.createElement("template");
          fragment.innerHTML = render(fresh);
          const images = fragment.content.querySelectorAll("[data-pic]");
          container.append(fragment.content);
          images.forEach(img => observer.observe(img));
        }
        if (!batch.more || !fresh.length) {
          tail.remove();
          return;
        }
        next++;
        tail.textContent = "";
        watchTail.observe(tail);
      } catch (error) {
        if (generation !== gen) return;
        tail.textContent = "Couldn’t load more. ";
        const retry = document.createElement("button");
        retry.textContent = "Retry";
        retry.onclick = load;
        tail.append(retry);
      } finally { busy = false; }
    }
    watchTail.observe(tail);
  };
}
async function route() {
  if (!sessionStorage.alex) return login();
  reset();
  feed = null;
  let startFeed;
  let [page, id, key] = location.hash.slice(1).split("/"),
    g = gen;
  if (!page) page = "Home";
  const restoring = collection?.page === page ? collection : null;
  const resume = restoring?.feed;
  if (restoring) {
    if (page === "Library") filters = restoring.filters;
    if (page === "Browse") browse = restoring.browse;
  }
  if (!["Series","Read","Preview","Sample"].includes(page)) {
    collection = null;
    chapterSpot = null;
  }
  const get = async (path) => {
    let v = await api(path, null, controller.signal);
    if (g !== gen) throw Error("stale");
    return v;
  };
  side.hidden = page === "Read";
  $("nav").innerHTML = nav
    .map(
      (n, i) =>
        `<a href="#${n}" class="${page === n || (page === "Series" && i === 1) ? "on" : ""}"><span>${["⌂", "▥", "⌕", "◷", "⇣", "⚙"][i]}</span>${n}</a>`,
    )
    .join("");
  let html = `<small>ALEXANDRIA</small><h1>${page === "Home" ? "Reading room" : page === "Series" ? "" : E(page)}</h1>`;
  main.innerHTML = html + "<p>Opening collection…</p>";
  try {
    if (page === "Home" || page === "Settings") {
      let s = await get("status"),
        t = s.stats[0];
      if (page === "Home") {
        const [recent,newest]=(await Promise.all([get("library?sort=continue&filter=continue"),get("library?sort=recent")])).map(x=>x.items);
        html +=
          `<div class="stats">${[
            ["Series", t.titles],
            ["Read chapters", t.completed],
            ["Bookmarks", t.bookmarks],
            ["Reading minutes", Math.floor(t.seconds / 60)],
          ]
            .map(([n, v]) => `<div class="panel"><h3>${v || 0}</h3>${n}</div>`)
            .join("")}</div><h2>Continue reading</h2>` +
          (recent.length
            ? grid(recent.slice(0, 6))
            : empty("Open a chapter to start your reading history.")) +
          "<h2>Recently indexed</h2>" +
          grid(newest.slice(0, 12)) +
          (s.suggestions.length
            ? "<h2>Long reads for you</h2><p>100+ chapters, longest first, with no recorded reading progress.</p>" +
              grid(s.suggestions)
            : "");
      } else {
        const report = await get("independence");
        html += `<section class="panel"><h3>${report.standalone?"Standalone":"Migration overview"}</h3>
        <p>${report.copies} local chapter copies · ${report.remaining.length} legacy series need attention</p>
        ${report.remaining.length?`<details><summary>Review dependencies</summary>${report.remaining.map(t=>`<div class="line"><a href="#Series/${E(t.id)}">${E(t.title)}</a> · ${E(t.id)} · ${t.missing||"Unindexed"}</div>`).join("")}</details>`:""}
        <h3>New chapters</h3><div class="row"><label>Check every <input id="hours" type="number" min="1" max="168" value="${report.hours}"> hours</label>${btn("interval","Save interval")}</div>
        <details><summary>Subscriptions (${report.watches.length})</summary>${report.watches.map(w=>`<div class="row line"><div class="grow">${E(w.title)} · ${E(w.result)} ${w.checked?stamp(w.checked):""}</div>${btn(w.enabled?"disableWatch":"enableWatch",w.enabled?"Pause":"Enable",w.id)}</div>`).join("")}</details></section>`;
        html +=
          `<div class="row">${[
            ["theme", "Graphite", "Ink", "Paper"],
            ["tone", "Gold", "Rose", "Sage"],
            ["size", "Standard", "Gallery", "Dense"],
          ]
            .map(
              ([k, ...vs]) =>
                `<label>${k} <select data-pref="${k}">${opts(
                  vs.map((v) => [v, v]),
                  localStorage[k],
                )}</select></label>`,
            )
            .join(
              "",
            )}${btn("logout", "Lock library")}</div><h2>Reading activity</h2>${s.activity.map((d) => `<div class="line">${E(d.day)} UTC · ${Math.round(d.seconds / 60)} min · ${d.finished} completions</div>`).join("") || empty("No activity yet.")}<h2>Chapter indexing</h2>${s.indexing.map((t) => `<div class="line">${E(t.id)} · ${E(t.status)} · ${stamp(t.at)}</div>`).join("") || empty("No scheduled checks recorded.")}<h2>Storage</h2>${s.space ? `${(s.space.free / 1073741824).toFixed(1)} GiB free on the Alexandria data partition ${s.space.warning ? "· Low space" : ""}` : "Unknown"}<h2>Reader access</h2><p>Use profile owner for your own progress, or enter a new name for a separate reader.</p>${btn("device", "Pair reader")}${s.devices.map((d) => `<div class="line row"><b class="grow">${E(d.label)} · ${E(d.profile)}${d.catalog ? " · catalog + queue" : d.queue ? " · queue access" : ""}</b>${btn("revoke", "Revoke", d.id)}</div>`).join("")}<h2>Recent activity</h2>` +
          s.log
            .map(
              (l) => `<div class="line">${stamp(l.at)} · ${E(l.action)}</div>`,
            )
            .join("");
      }
      html += `<h2>Library engines</h2>${status(s)}<p>${s.busy ? "Indexing…" : s.standalone ? "" : btn("sync", "Sync catalogs")}</p>`;
      if (s.busy) watch = setInterval(() => route(), 4500);
    } else if (page === "History" || page === "Removed") {
      const p = 0, history = page === "History";
      const r = await get(page.toLowerCase()+"?page="+p);
      let batches = 1;
      while (r.more && batches < (resume?.next || 1)) {
        const batch = await get(page.toLowerCase()+"?page="+batches++);
        r.items.push(...batch.items);
        r.more = batch.more;
      }
      html += history ? (r.items.length ? btn("clear_history","Clear history") : "") : '<a href="#Library">← Library</a>';
      const visits = items => items.map(x => `<div class="line row visit"><a class="visitArt" href="#Series/${E(x.sid || x.id)}" aria-label="View series">${cover(x.sid || x.id)}</a><div class="grow"><b>${E(x.title)}</b><div>${history ? E(x.name)+" · Page "+x.page+" / "+(x.pages||"?") : E(x.origin)}</div><small>${stamp(x.at)}</small></div>${history ? `<a href="#Read/${E(x.id)}">Resume</a>`+btn("forget_history","Forget",x.id) : btn("restore_series","Restore",x.id)}</div>`).join("");
      startFeed = infinite(r.items, r.more, n => get(page.toLowerCase()+"?page="+n), visits, g, {next:batches}, true);
      html += '<section class="visits">'+visits(r.items)+'</section>';
      if (!r.items.length) html += empty(history ? "No reading history here." : "No removed titles here.");
    } else if (page === "Library") {
      let f = {...filters,page:0},
        r = resume ? {items:resume.items, shelves} : await get("library?" + new URLSearchParams(f));
      shelves = r.shelves;
      html += `<div class="row"><a href="#Removed">Removed</a>${btn("long", "100+ chapters", "100")}${btn("long", "200+ chapters", "200")}${r.shelves.map((x) => btn("shelfOpen", x.name, x.name) + btn("forget", "×", x.name)).join("")}</div>`;
      html +=
        `<form><input type="search" name="q" value="${E(f.q)}" placeholder="Title, author, language, category…"><select name="engine">${opts(
          [
            ["", "All engines"],
            ["F", "Flame Comics"],
            ["A", "Asura Scans"],
            ["S", "Suwayomi"],
            ["K", "Komga"],
            ["L", "Local CBZ"],["R","Repositories"],
          ],
          f.engine,
        )}</select><select name="filter">${opts(
          [
            ["", "All books"],
            ["saved", "Bookmarked"],
            ["continue", "History"],
            ["unread", "None finished"],
            ["downloaded", "Fully stored"],
            ["finished", "All read"],
            ["ongoing", "Currently reading"],
            ["missing", "Possible gaps"],
            ["duplicates", "Matching titles"],
          ],
          f.filter,
        )}</select><select name="sort">${opts(
          [
            ["", "A–Z"],
            ["length", "Longest"],
            ["recent", "Recent"],
            ["continue", "Last read"],
          ],
          f.sort,
        )}</select><input name="min" type="number" min="0" placeholder="Min ch." style="width:105px" value="${E(f.min)}">${["max", "local", "unread", "author", "lang", "genre"].map((k, i) => `<input type="${i < 3 ? "number" : "text"}" name="${k}" placeholder="${["Max ch.", "Min stored", "Min unread", "Author", "Language", "Genre"][i]}" value="${E(f[k])}" style="width:118px">`).join("")}<button class="primary">Apply</button>${btn("shelf", "Save view")}${btn("reset", "Clear")}</form><small>${r.items[0]?.matches || 0} RESULTS</small>` +
        grid(r.items);
      startFeed = infinite(r.items, r.items.length < r.items[0]?.matches, async n => {
        const {items} = await get("library?" + new URLSearchParams({...f,page:n}));
        return {items, more: n*48 + items.length < items[0]?.matches};
      }, items => tiles(items,false),g,resume);
    } else if(page==="Preview"){
      const p=await get("preview?id="+encodeURIComponent(id));
      const ch=p.chapters.sort((a,b)=>Number(b.number)-Number(a.number));
      html='<a href="#Browse">← Browse</a><section class="row preview"><div class="poster">'+cover(id)+'</div><div class="grow"><small>'+E(p.author)+'</small><h1>'+E(p.title)+'</h1>'+ch.length+' available chapters</div></section><p style="white-space:pre-line">'+E(p.description)+'</p><div class="row">'+
        (p.saved?'<a class="primary" href="#Series/'+E(id)+'">Open in library</a>':btn("save_only","Save only",id,"primary")+btn("follow","Follow future releases",id)+btn("add","Download all",id))+
        '</div><p class="muted">Preview chapters stream without saving your progress or adding a download.</p>'+
        ch.map(c=>'<div class="line"><a href="#Sample/'+E(id)+'/'+E(c.key)+'">Read · Chapter '+E(c.number)+' '+E(c.title)+'</a></div>').join("");
    } else if(page==="Sample"){
      return reader(await get("preview?id="+encodeURIComponent(id)+"&chapter="+encodeURIComponent(key)));
    } else if (page === "Browse") {
      const [sourceData,account]=await Promise.all([get("sources?native=1"),get("status")]);
      let sources=sourceData.sources.nodes;const standalone=account.standalone;
      html+='<h2>Sources</h2><div class="row">'+sources.map(x=>btn("pick",x.name,x.id,x.id===(browse.source||"flame")?"primary":"")).join("")+'</div>';
      const javaEnabled = account.admin && !standalone;
      browse.extra = javaEnabled && !!browse.extra;
      if (browse.extra) {
        main.innerHTML = html + empty("Connecting to Java sources…");
        let all = await get("sources");
        sources = all.sources.nodes;
        if (all.offline)
          html += empty(
            "Suwayomi unavailable. Native sources remain available.",
          );
      }
      const asura = browse.source === "asura",
        native = !browse.source || browse.source.startsWith("repo-") || asura || browse.source === "flame";
      if (javaEnabled) {
        html += '<div class="row">' + (browse.extra ? btn("nativeBrowse","Native sources only") : btn("extra","Load Java sources")) +
          '<a href="#Extensions">Manage Java repositories and extensions</a></div>';
      }
      html += `<form><select name="source" required>${opts(
        sources.map((x) => [x.id, x.name + " · " + x.lang]),
        browse.source,
      )}</select><input name="q" type="search" placeholder="Title or series link" value="${E(browse.q)}">${
        native
          ? `<select name="sort">${opts(
              [
                ["popular", "Popular"],
                ["latest", "Latest"],
                ...(asura
                  ? [
                      ["rating", "Rating"],
                      ["title", "A–Z"],
                      ["update", "Newest"],
                    ]
                  : []),
              ],
              browse.sort,
            )}</select>`
          : ""
      }${
        asura
          ? `<select name="order">${opts(
              [
                ["desc", "Descending"],
                ["asc", "Ascending"],
              ],
              browse.order,
            )}</select><select name="status">${opts([["", "All statuses"], ...["ongoing", "completed", "hiatus", "dropped", "axed"].map((v) => [v, v])], browse.status)}</select><select name="type">${opts([["", "All types"], ...["manhwa", "manhua", "manga"].map((v) => [v, v])], browse.type)}</select>${["genres", "author", "artist", "min_chapters"].map((k) => `<input name="${k}" value="${E(browse[k])}" placeholder="${k === "genres" ? "Genre slugs, comma separated" : k}">`).join("")}`
          : ""
      }${!browse.source||browse.source==="flame"?'<label class="hundred"><input type="checkbox" name="min_chapters" value="100" '+(browse.min_chapters==="100"?"checked":"")+'> 100+ chapters</label>':""}<button class="primary">Explore</button></form>${native && !browse.source?.startsWith("repo-") ? `<p>Public chapters only · <a target="_blank" rel="noopener noreferrer" href="https://${asura ? "asurascans.com" : "flamecomics.xyz"}/">Visit source</a></p>` : ""}`;

      if (browse.source && browse.run) {
        const query = {...browse};
        const results = async n => {
          const r = (await get("search?" + new URLSearchParams({...query,page:n+1}))).fetchSourceManga;
          const items = r.mangas.map(x => ({...x, id: native ? x.id : "S" + x.id, preview: !native || !!x.preview}));
          return {items, ts:r.catalog_at, pending:r.pending, failed:r.failed, more:r.hasNextPage && n+1 < 500};
        };
        const first = resume || await results(0);
        if(first.ts)html+='<p class="muted">Flame index · '+stamp(first.ts)+'</p>';
        if(first.pending || first.failed) html+='<div class="panel">'+(first.pending?first.pending+' chapter counts pending. ':'')+(first.failed?first.failed+' unavailable. ':'')+btn("counts","Refresh results")+'</div>';
        html += first.items.length ? grid(first.items,true) : empty(first.pending?"Checking chapter counts on the server…":"No matches.");
        startFeed = infinite(first.items,first.more,results,items => tiles(items,true),g,resume);
        feed.ts=first.ts;feed.pending=first.pending;feed.failed=first.failed;
        if(first.pending && !first.items.length && !resume){
          watch=setTimeout(()=>{if(g===gen && !document.hidden && document.activeElement===document.body)route()},15000);
        }
      }
    } else if (page === "Extensions") {
      main.innerHTML = empty("Connecting to Java extensions…");
      const data = await get("extensions");
      const stores = data.extensionStores.nodes;
      html += `<a href="#Browse">← Browse</a><h2>Java repositories</h2>
        <p>Use a trusted Mihon or Tachiyomi extension index. Installed extensions execute in Suwayomi.</p>
        <div class="row"><input type="url" id="storeURL" placeholder="https://example.org/repo/index.pb" aria-label="Repository HTTPS URL">
        ${btn("addStore","Add repository","","primary")}${btn("refreshStores","Refresh lists")}</div>`;
      for (const store of stores) {
        html += `<div class="line row"><div class="grow">${E(store.name)}<br><small>${E(store.indexUrl)}</small></div>
          ${btn("removeStore","Remove",store.indexUrl)}</div>`;
      }
      html += '<h2>Extensions</h2><input id="extensionFilter" placeholder="Filter by name or language" aria-label="Filter extensions">';
      const entries = data.extensions.nodes;
      if (!entries.length) html += empty("Add a repository or refresh the lists to find extensions.");
      for (const x of entries) {
        const action = !x.isInstalled ? btn("install","Install","S"+x.pkgName) :
            x.hasUpdate ? btn("upgrade","Update","S"+x.pkgName) : "Installed";
        html += `<div class="line row extensionEntry"><div class="grow">${E(x.name)} · ${E(x.lang)} · ${E(x.versionName)}
          <br><small>${E(x.storeIndexUrl)}</small></div>${action}</div>`;
      }
    } else if (page === "Queue") {
      const jobs = await get("native_queue");
      html +=
        `<h2>Native downloads</h2><small>16 chapter workers</small>${btn("refresh", "Refresh")}` +
        (jobs
          .map(
            (j) =>
              `<div class="row line"><div class="grow">${E(j.title)} · ${E(j.name)}</div>${E(j.state)} · ${j.current}/${j.total || "?"} ${["Pending", "Running"].includes(j.state) ? btn("cancel", "Cancel", j.id) : j.state === "Stored" ? "" : btn("download", "Retry", j.id)}</div>`,
          )
          .join("") || empty("No native downloads yet."));
      if (jobs.some((j) => ["Running", "Pending"].includes(j.state)))
        watch = setInterval(() => route(), 12000);
      if ((await get("status")).standalone) {
        main.innerHTML=html;
        return;
      }
      if (!localStorage.legacyQueue) {
        main.innerHTML = html + btn("showLegacy", "Show Suwayomi queue");
        return;
      }
      html += `<h2>Suwayomi</h2>${btn("hideLegacy", "Hide Suwayomi")}`;
      let d = (await get("queue")).downloadStatus;
      html +=
        `<div class="row"><small>SERVER · ${E(d.state)}</small>${btn("refresh", "Refresh")}${d.state === "STARTED" ? btn("pause", "Pause server queue") : btn("resume", "Start server queue")}</div>` +
        (d.queue
          .map(
            (x) =>
              `<div class="row line"><div class="grow">${E(x.manga.title)} · ${E(x.chapter.name)}</div>${E(x.state)} · ${Math.round(x.progress * 100)}% ${btn("cancel", "Cancel", "S" + x.chapter.id)}</div>`,
          )
          .join("") || empty("No pending server downloads."));
      if (
        d.queue.length &&
        !jobs.some((j) => ["Running", "Pending"].includes(j.state))
      )
        watch = setInterval(() => route(), 12000);
    } else if (page === "Series") {
      detail = await get("series?id=" + encodeURIComponent(id));
      if (collection) html += `<a class="toCollection" href="#${collection.page}">← ${collection.page}</a>`;
      let { series: s, chapters: c, stale, linked, similar } = detail,
        last =
          c.filter((x) => x.at && !x.done).sort((a, b) => b.at - a.at)[0] ||
          c.find((x) => !x.done);
      html +=
        `<section class="row"><div class="poster">${cover(s.id)}</div><div class="grow"><small>${E(s.origin)} · ${E(s.lang)}</small><h1>${E(s.title)}</h1>${E(s.author)}<p>${E(s.tags)}</p><div class="row">${last ? `<a class="primary" href="#Read/${last.id}">${last.page ? "Resume" : "Start reading"}</a>` : ""}${s.removed ? btn("restore_series","Restore to library",id) : btn("remove_series","Remove from library",id)}${/^[FAR]/.test(id)?btn(s.watching?"disableWatch":"enableWatch",s.watching?"Pause updates":"Enable updates",id):""}${btn("category", s.category || "Set category", id)}${!detail.standalone && id.startsWith("S") ? btn("update", "Fetch chapters", id) : /^[FAR]/.test(id) ? btn("update", "Refresh", id) + (id.startsWith("R")?"":btn("related", id.startsWith("A") ? "Recommended" : "Similar titles", id)) : ""}</div></div></section><p style="white-space:pre-line">${E(s.summary)}</p><details><summary>Manage editions</summary>${similar.map((x) => btn("merge", "Link " + x.origin + " " + x.lang + " " + x.id, x.id)).join("")}${linked.map((x) => btn("split", "Detach " + x.origin, x.id)).join("")}${btn("mergeCustom", "Link by series ID")}<p>Series ID ${E(id)}. Only pair identical translations with matching page layouts.</p></details><h2>${c.length} chapters</h2>` +
        (stale.length ? empty("Offline index · " + stale.join(", ")) : "");
      if (c.some((x) => x.available === 0))
        html +=
          btn("batch", "Queue unread") +
          btn("all", "Queue all remote chapters");
      html += c
        .map(
          (x) =>
            `<div class="line row"><div class="grow"><a style="border:0;background:none;padding:0" href="#Read/${x.id}"><b>${E(x.name)}</b></a><br><span class="muted">${E(x.edition)} · ${["Unavailable", "Online", "Downloaded", "Archive"][x.available + 1]} · ${x.page}/${x.pages || "?"} · ${x.id}</span></div>${x.available === 0 ? btn("download", "Queue", x.id) : ""}${!detail.standalone && /^[KS]/.test(x.id) ? btn("compare", "Sync", x.id) : ""}${btn("mark", x.mark ? "★" : "☆", x.id)}${btn("done", x.done ? "Read ✓" : "Mark read", x.id)}${linked.length ? btn(x.other ? "unpair" : "pair", x.other ? "Unpair" : "Pair", x.id) : ""}</div>`,
        )
        .join("");
    } else if (page === "Read") {
      let r = await get("read?id=" + encodeURIComponent(id));
      return reader(r);
    } else return (location.hash = "Home");
    main.innerHTML = html;
    if (page === "Extensions") {
      $("#extensionFilter").oninput = event => {
        const term = event.target.value.toLowerCase().trim();
        for (const item of main.querySelectorAll(".extensionEntry")) {
          item.hidden = !item.textContent.toLowerCase().includes(term);
        }
      };
    }
    pictures();
    startFeed?.();
    const chapter = page === "Series" && chapterSpot?.page === "Series/"+id ? chapterSpot : null;
    returnTo(restoring || chapter);
    if (chapter) chapterSpot = null;
    if (page === "Browse")
      $("select[name=source]").onchange = (e) => {
        browse = { source: e.target.value, extra: browse.extra };
        route();
      };
    if ($("form"))
      $("form").onsubmit = (e) => {
        e.preventDefault();
        let f = Object.fromEntries(new FormData(e.target));
        if (page === "Library") filters = f;
        else browse = { ...f, extra: browse.extra, run: true };
        route();
      };
  } catch (e) {
    if (gen === g) {
      main.innerHTML =
        html +
        empty(e.message) +
        btn("refresh", "Retry") +
        (page === "Browse" ? btn("nativeBrowse", "Reset search") : "");
      if (page === "Browse" && $("form")) {
        $("form").onsubmit = (e) => {
          e.preventDefault();
          browse = {
            ...Object.fromEntries(new FormData(e.target)),
            extra: browse.extra,
            run: true,
          };
          route();
        };
        $("select[name=source]").onchange = (e) => {
          browse = { source: e.target.value, extra: browse.extra };
          route();
        };
      }
    }
  }
}

async function save(id, rev, fields) {
  let v = await act("progress", id, { rev, ...fields });
  if (!v.conflict) return rev + 1;
  if (
    confirm(
      `Another device saved page ${v.conflict.page}. Apply your current change over that revision?`,
    )
  ) {
    let r = await act("progress", id, { rev: v.conflict.rev, ...fields });
    if (!r.conflict) return v.conflict.rev + 1;
  }
  throw Error("Kept server position. Reopen this chapter to refresh.");
}
function reader(r) {
  main.className = localStorage.mode === "paged" ? "reader paged" : "reader";
  let p = Math.max(1, Math.min(r.pages, r.progress.page || 1)),
    c = detail?.chapters || [],
    x = c.find((x) => x.id === r.id),
    next = x && c.slice(c.indexOf(x) + 1).find((y) => y.sid === x.sid);
  book = { ...r, rev: r.progress.rev, p, t: Date.now() };
  main.innerHTML = `<div class="bar row"><a href="#${x ? "Series/" + detail.series.id : "Library"}">← Back</a><span class="grow">${E(x?.name || r.id)} · ${E(r.via)}</span><select id="jump">${opts(
    Array.from({ length: r.pages }, (_, i) => [i + 1, `${i + 1} / ${r.pages}`]),
    p,
  )}</select>${btn("mode", localStorage.mode === "paged" ? "Vertical" : "Paged")}${btn("bookmark", "★")}</div><div class="strip">${Array.from({ length: r.pages }, (_, i) => `<img class="sheet" data-p="${i + 1}" data-pic="${r.via}/${i + 1}" alt="Page ${i + 1}">`).join("")}</div><div class="end">${btn("finish", next ? "Finish & continue →" : "Finish chapter", next?.id || "", "primary")}</div>`;
  if(r.sample){
    const back=$(".bar a");back.href="#Preview/"+r.id;back.textContent="← Preview";
    $(".bar .grow").textContent="Chapter "+r.number;
    $(".bar [data-cmd=bookmark]").remove();
    $(".end").innerHTML='<a href="#Preview/'+E(r.id)+'">Back to preview</a>';
  }
  preloadReader();
  let strip = $(".strip");
  let jump = (n) => {
    let i = document.querySelector(`[data-p="${n}"]`);
    if (!i) return;
    if (localStorage.mode === "paged") {
      strip.scrollLeft = i.offsetLeft;
      book.p = +n;
      $("#jump").value = n;
    } else i.scrollIntoView();
  };
  if (localStorage.mode === "paged") {
    strip.onscroll = () => {
      clearTimeout(delay);
      delay = setTimeout(() => {
        if (!book) return;
        let n = Math.round(strip.scrollLeft / strip.clientWidth) + 1;
        if (n !== book.p) {
          book.p = n;
          $("#jump").value = n;
          writePage();
        }
      }, 300);
    };
    strip.onclick = (e) => {
      if (e.target.alt?.includes("unavailable")) return;
      jump(book.p + (e.clientX > innerWidth / 2 ? 1 : -1));
      writePage();
    };
  }
  $("#jump").onchange = (e) => {
    jump(e.target.value);
    if (localStorage.mode === "paged") writePage();
  };
  jump(p);
}
function writePage(fields = {}) {
  let b = book;
  if (!b || b.sample) return Promise.resolve();
  let payload = {
    page: b.p,
    seconds:
      document.hidden || Date.now() - b.t > 90000
        ? 0
        : Math.floor((Date.now() - b.t) / 1000),
    ...fields,
  };
  b.t = Date.now();
  serial = serial
    .catch(() => {})
    .then(async () => {
      if (b.blocked) throw Error("Reopen to reload progress");
      try {
        b.rev = await save(b.id, b.rev, payload);
      } catch (e) {
        b.blocked = true;
        throw e;
      }
    });
  serial.catch((e) => toast(e.message));
  return serial;
}
let delay;
addEventListener("scroll", () => {
  clearTimeout(delay);
  delay = setTimeout(() => {
    if (!book) return;
    let i = document.elementFromPoint(innerWidth / 2, innerHeight * 0.45);
    if (i?.dataset.p && i.src && book.p != i.dataset.p) {
      book.p = +i.dataset.p;
      $("#jump").value = book.p;
      writePage();
    }
  }, 380);
});
document.onchange = (e) => {
  let k = e.target.dataset.pref;
  if (k) {
    localStorage[k] = e.target.value;
    prefs();
  }
};
document.onclick = async (e) => {
  const link = e.target.closest('main a[href^="#Series/"], main a[href^="#Read/"]');
  if (link && !e.ctrlKey && !e.metaKey && !e.shiftKey && !e.altKey) remember(link);
  let b = e.target.closest("[data-cmd]");
  if (!b) return;
  e.preventDefault();
  let { cmd, id } = b.dataset,
    s = detail?.series,
    x = detail?.chapters.find((y) => y.id === id);
  b.disabled = true;
  try {
    if (cmd === "addStore" || cmd === "removeStore") {
      const url = cmd === "addStore" ? $("#storeURL").value.trim() : id;
      if (!/^https:\/\//i.test(url)) throw Error("Enter an HTTPS repository index URL.");
      if (!confirm((cmd === "addStore" ? "Trust and add " : "Remove ") + url + "?")) return;
      await act(cmd, "", {url, confirm:true});
      if (cmd === "addStore") {
        try { await act("refreshStores", ""); }
        catch { toast("Repository added. Retry Refresh lists."); }
      }
      return route();
    }
    if(cmd==="pick"){collection=null;browse={source:id,run:true,sort:"popular",min_chapters:id==="flame"&&$(".hundred input")?.checked?"100":""};return route()}
    if(cmd==="counts"){collection=null;return route()}
    if(cmd==="preview"){remember(b);return location.hash="Preview/"+id}
    if(cmd==="save_only" || cmd==="follow"){
      if(cmd==="follow"&&!confirm("Download only future releases on the server?"))return;
      await act(cmd,id);return location.hash="Series/"+id
    }
    if (cmd==="interval") {
      const field=$("#hours");
      if(!field.reportValidity()||!field.value)return;
      await act("interval","",{hours:Number(field.value)});
      return toast("Update interval saved");
    }
    if (cmd==="disableWatch"||cmd==="enableWatch"){
      await act("watch",id,{enabled:cmd==="enableWatch"});
      return route();
    }
    if (["remove_series","restore_series","clear_history","forget_history"].includes(cmd)) {
      if (cmd==="remove_series" && !confirm("Remove this title and linked editions from Alexandria? Active native downloads will be cancelled. Files, progress and history stay intact.")) return;
      if (cmd.endsWith("_history") && !confirm(cmd==="clear_history" ? "Clear your entire reading history? Progress and bookmarks will stay." : "Forget this entry? Reading progress will stay.")) return;
      await act(cmd,id,{confirm:true});
      if (cmd==="remove_series") collection = null;
      if (cmd==="remove_series" || cmd==="clear_history") location.hash=cmd==="clear_history"?"History":"Library";
      if (cmd!=="remove_series") route();
      return;
    }
    if (["pause", "resume"].includes(cmd)) {
      if (confirm(cmd + " the entire Suwayomi queue?")) {
        await act(cmd, "", { confirm: true });
        route();
      }
      return;
    }
    if (cmd === "showLegacy" || cmd === "hideLegacy") {
      localStorage.legacyQueue = cmd === "showLegacy" ? "1" : "";
      return route();
    }
    if (cmd === "extra" || cmd === "nativeBrowse") {
      browse = { extra: cmd === "extra" };
      return route();
    }
    if (cmd === "related") {
      collection = null;
      browse = {
        run: true,
        source: id.startsWith("F") ? "flame" : "asura",
        q: id.startsWith("F") ? s.title.split(" ").slice(0, 2).join(" ") : "",
        related: id.startsWith("A") ? id : "",
      };
      location.hash = "Browse";
      return;
    }
    if (cmd === "device") {
      let id = prompt(
        "Device label (letters, digits, dot, underscore or dash)",
        "Reader",
      );
      if (!id) return;
      let profile = prompt("Reader profile", "owner");
      if (!profile) return;
      let queue=confirm("Allow this reader to queue and cancel downloads on the server?");
      let t = await act("device", id, {
        profile,
        queue, catalog: queue && confirm(
          "Allow browsing Rust sources, adding entire series, and managing shared subscriptions on the server?",
        ),
      });
      prompt("Copy this reader token now. It cannot be shown again.", t.token);
      return route();
    }
    if (cmd === "revoke" && !confirm("Revoke this reader token?")) return;
    if (cmd === "long") {
      filters = { min: id, sort: "length" };
      return route();
    }
    if (cmd === "shelfOpen") {
      filters = JSON.parse(shelves.find((x) => x.name === id).query);
      return route();
    }
    if (cmd === "forget") {
      if (confirm("Forget this shared view?")) {
        await act(cmd, id, { confirm: true });
        route();
      }
      return;
    }
    if (cmd === "shelf") {
      let name = prompt(
        "Shared view name (letters, digits, dot, underscore or dash)",
      );
      if (
        !name ||
        (shelves.some((x) => x.name === name) &&
          !confirm("Replace this saved view?"))
      )
        return;
      filters = Object.fromEntries(new FormData($("form")));
      await act(cmd, name, { filters });
      return route();
    }
    if (cmd === "mode") {
      localStorage.mode = localStorage.mode === "paged" ? "strip" : "paged";
      let p = book.p;
      await writePage();
      return route();
    }
    if (cmd === "logout") {
      await api("logout", {});
      delete sessionStorage.alex;
      return login();
    } else if (cmd === "reset") filters = {};
    else if (cmd === "bookmark") {
      await writePage({ mark: true });
      return toast("Bookmarked");
    } else if (cmd === "finish") {
      await writePage({ done: true, page: book.pages });
      return (location.hash = id
        ? "Read/" + id
        : s
          ? "Series/" + s.id
          : "Library");
    } else if (cmd === "category") {
      let category = prompt("Collection name", s.category);
      if (category === null) return;
      await act(cmd, id, { category });
    } else if (cmd === "compare") {
      const remote = await act("compare", id);
      const choice = prompt(
        "Alexandria page " +
          x.page +
          (x.done ? " (read)" : "") +
          " · Engine page " +
          remote.page +
          (remote.done ? " (read)" : "") +
          ". Type IMPORT to use engine progress or PUBLISH to advance engine progress. Cancel to leave both unchanged.",
      );
      if (choice === "IMPORT") await save(id, x.rev, remote);
      else if (
        choice === "PUBLISH" &&
        confirm("Write this position to the original engine account?")
      )
        await act("publish", id, { remote, rev: x.rev, confirm: true });
      else return;
    } else if (cmd === "done" || cmd === "mark") {
      await save(id, x.rev, { [cmd]: !x[cmd] });
    } else if (cmd === "merge" || cmd === "mergeCustom" || cmd === "pair") {
      let other =
        cmd === "merge"
          ? id
          : prompt(cmd === "pair" ? "Matching chapter ID" : "Series ID");
      if (!other || !confirm("Link this edition with " + other + "?")) return;
      await act(cmd === "pair" ? "pair" : "merge", cmd === "pair" ? id : s.id, {
        other,
        confirm: true,
      });
    } else if (cmd === "all" || cmd === "batch") {
      let q = detail.chapters.filter(
          (y) => y.available === 0 && (cmd === "all" || !y.done),
        ),
        pending = q.some((y) => y.sid.startsWith("S"))
          ? (await api("queue")).downloadStatus.queue
          : [];
      q = q.filter((y) => !pending.some((z) => "S" + z.chapter.id === y.id));
      if (!q.length) return toast("Nothing new to queue");
      if (!confirm(`Queue ${q.length} remote chapters on the server?`)) return;
      for (let [n, y] of q.entries()) {
        await act("download", y.id);
        toast(`Queued ${n + 1} / ${q.length}`);
        await new Promise((r) => setTimeout(r, 450));
      }
      return (location.hash = "Queue");
    } else if (cmd !== "refresh") {
      if (
        ["cancel", "install", "upgrade", "split", "unpair"].includes(cmd) &&
        !confirm(`${cmd} ${id}?`)
      )
        return;
      if (cmd==="add" && $("#future")?.checked) {
        if (!confirm("Follow this series and download future releases only?")) return;
        remember(b);
        await act("follow",id);
        return (location.hash="Series/"+id);
      }
      if (cmd === "add" && !confirm(`Add “${b.title||$("main h1")?.textContent}” and download all available chapters on the server?`)) return;
      if (cmd === "add" && b.classList.contains("book")) remember(b);
      const result = await act(cmd, id, { confirm: id });
      if (cmd === "add") {
        toast(result.warning || `Added · ${result.queued} new chapters queued`);
        return (location.hash = "Series/" + id);
      }
      if (cmd === "download") {
        if (id.startsWith("S")) localStorage.legacyQueue = "1";
        toast("Sent to server queue");
        if (location.hash === "#Queue") route();
        return;
      }
      if (cmd === "sync") await new Promise((r) => setTimeout(r, 350));
    }
    route();
  } catch (e) {
    toast(e.message);
  } finally {
    b.disabled = false;
  }
};
onhashchange = async () => {
  if (book && !book.blocked) await writePage().catch(() => {});
  route();
};
route();

document.addEventListener("visibilitychange", () => {
  if (book) {
    book.t = Date.now();
    if (document.hidden) writePage();
  }
});
