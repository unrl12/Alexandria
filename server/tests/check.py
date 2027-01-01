#!/usr/bin/env python3
"""Local-only fixture suite. Run from the archive root. Pass --browser for Chromium."""
import os, ssl, threading, json, tempfile, subprocess, time, sys, pathlib, sqlite3, http.client
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
import urllib.parse as url
D=tempfile.TemporaryDirectory()
root=pathlib.Path(D.name)
icon=pathlib.Path('web/icon.png').read_bytes()
owner='a'*64
handoffs=[]
class Fixture(BaseHTTPRequestHandler):
    def log_message(self,*a): pass
    def send(self,data):
        if self.headers.get('Authorization')!='Basic dTpw':return self.send_error(401)
        self.send_response(200)
        self.send_header('Content-Type','image/png' if data is icon else 'application/json')
        self.end_headers()
        self.wfile.write(data if data is icon else json.dumps(data).encode())
    def do_PATCH(self):
        assert self.path=='/api/v1/books/b/read-progress'
        assert json.loads(self.rfile.read(int(self.headers['content-length'])))==dict(page=1,completed=False)
        self.send({})
    def do_GET(self):
        if self.path=='/api/v1/books/b':return self.send(dict(id='b',readProgress=dict(page=1,completed=False)))
        if 'thumbnail' in self.path or '/page' in self.path:return self.send(icon)
        if '/books?' in self.path:return self.send(dict(last=True,content=[dict(id='b',metadata=dict(numberSort=1,title='Chapter one'),media=dict(pagesCount=2,status='READY'),readProgress=dict(page=1,completed=False))]))
        page=int(url.parse_qs(url.urlparse(self.path).query)['page'][0])
        self.send(dict(last=page==20,content=[dict(id=str(n),booksCount=1,metadata=dict(title='Alpha' if n==0 else 'Beta '+str(n),language='en')) for n in range(page*100,page*100+100)]))
    def do_POST(self):
        q=json.loads(self.rfile.read(int(self.headers['content-length'])))['query']
        if 'chapter(id:' in q:r=dict(chapter=dict(isRead=False,lastPageRead=0))
        elif 'updateChapter(input:' in q:r=dict(updateChapter=dict(chapter=dict(id=22)))
        elif '__schema' in q:r={'aboutServer':{'version':'fixture'},'__schema':{'queryType':{'fields':[{'name':'mangas'}]}}}
        elif 'sources {' in q:r=dict(sources=dict(nodes=[dict(id=77,name='Example',lang='en')]))
        elif 'fetchSourceManga' in q:r=dict(fetchSourceManga=dict(mangas=[dict(id=i,title='Alpha' if i==11 else 'A longer title for the cover preview '+str(i)) for i in (range(11,20) if "page:1," in q else range(19,25))],hasNextPage="page:1," in q))
        elif 'updateManga(' in q:r=dict(updateManga=dict(manga=dict(id=11,title='Alpha',source=dict(name='Example',lang='cs'),chapters=dict(totalCount=1))))
        elif 'fetchChapters(' in q:r=dict(fetchChapters=dict(chapters=[dict(id=22,name='Chapter 1',pageCount=2,chapterNumber=1)]))
        elif 'c22:enqueueChapterDownload' in q:
            handoffs.append(22)
            r=dict(c22=dict(downloadStatus=dict(state='STARTED')))
        elif 'mangas(' in q:r=dict(mangas=dict(totalCount=1,nodes=[dict(id=11,title='Alpha',source=dict(name='Example',lang='cs'),chapters=dict(totalCount=1))]))
        elif 'saved:isBookmarked' in q:r=dict(manga=dict(chapters=dict(nodes=[dict(id=22,saved=True)])))
        elif 'manga(id' in q:r=dict(manga=dict(chapters=dict(nodes=[dict(id=22,name='Chapter 1',pageCount=2,chapterNumber=1)])))
        elif 'fetchChapterPages' in q:r=dict(fetchChapterPages=dict(pages=['/api/v1/manga/11/chapter/1/page/0','/api/v1/manga/11/chapter/1/page/1']))
        elif 'enqueueChapterDownload' in q:r={'enqueueChapterDownload':{'downloadStatus':{'state':'STARTED'}}}
        elif 'downloadStatus' in q:r=dict(downloadStatus=dict(state='STOPPED',queue=[]))
        else:return self.send_error(400)
        self.send(dict(data=r))
engine=ThreadingHTTPServer(('127.0.0.1',0),Fixture)
threading.Thread(target=engine.serve_forever,daemon=True).start()
port=18792
site=dict(bind='127.0.0.1:'+str(port),host='localhost',interval=600,origins=[])
eng=dict(url='http://127.0.0.1:'+str(engine.server_port),username='u',password='p')
for f,v in [('engines',dict(komga=eng,suwayomi=eng)),('site',site)]:
    (root/(f+'.json')).write_text(json.dumps(v))
(root/'owner').write_text(owner)
subprocess.run(['openssl','req','-x509','-newkey','rsa:2048','-nodes','-subj','/CN=localhost','-days','1','-out',root/'alexandria.crt','-keyout',root/'alexandria.key'],stderr=subprocess.DEVNULL,check=True)
def start():
    global p
    p=subprocess.Popen(['bin/alexandria'],env=dict(os.environ,ALEX_HOME=str(root),CREDENTIALS_DIRECTORY=str(root)))
    time.sleep(.45)
    assert p.poll() is None
token=''
def call(path,body=None,code=200,auth=None,origin=None):
    c=http.client.HTTPSConnection('localhost',port,timeout=8,context=ssl._create_unverified_context())
    headers={'Authorization':'Bearer '+(token if auth is None else auth),'Content-type':'application/json'}
    if origin:headers['Origin']=origin
    c.request('POST' if body else 'GET','/api/v1/'+path if path!='health' else '/health',json.dumps(body) if body else None,headers)
    resp=c.getresponse()
    d=resp.read()
    c.close()
    assert resp.status==code,(path,resp.status,d[:160])
    if code==200:return d if path.startswith('image/') else json.loads(d)
def stop():
    p.terminate()
    p.wait(6)
try:
    start()
    assert call('health')['database']
    call('status',code=401)
    call('session',dict(key=owner),403,origin='https://invalid.example')
    token=call('session',dict(key=owner))['token']

    assert [s["id"] for s in call("sources?native=1")["sources"]["nodes"]]==["flame","asura"]
    assert call("native_queue")==[]
    for i in range(50):
        if not call('status')['busy']:break
        time.sleep(.15)
    assert call('library')['items'][0]['matches']==2101,call('status')
    assert len(call('library?page=43')['items'])==37
    assert len(call('library?q=Alpha')['items'])==2
    assert call('series?id=K0')['chapters'][0]['page']==1
    assert call('series?id=S11')['chapters'][0]['rev']==0
    for id in ['Kb','S22']:
        assert call('read?id='+id)['pages']==2
        assert call('image/'+id+'/1')==icon
    call('action',dict(op='merge',id='K0',other='S11'),400)
    call('action',dict(op='merge',id='K0',other='S11',confirm=True))
    call('action',dict(op='pair',id='Kb',other='S22',confirm=True))
    assert call('read?id=S22')['via']=='Kb'
    call('action',dict(op='split',id='S11'))
    assert call('read?id=S22')['via']=='S22'
    assert call("summary")["queue"]==0
    call("action",dict(op="shelf",id="sample",filters=dict(min="100")))
    assert call("library?min=100")["shelves"][0]["name"]=="sample"
    assert len(call("library?filter=duplicates")["items"])==2
    body=dict(op='progress',id='S22',page=2,rev=0,mark=True)
    assert call('action',body)['ok']
    assert call('action',body)['conflict']['page']==2
    for target in ['S22','Kb']:
        remote=call('action',dict(op='compare',id=target))
        call('action',dict(op='publish',id=target,rev=1,confirm=True,remote=dict(page=99,done=False)),400)
        call('action',dict(op='publish',id=target,rev=1,confirm=True,remote=remote))
    assert call('changes?after=0')
    assert call('library?min=2')['items']==[]
    device=call('action',dict(op='device',id='test',profile='second'))['token']
    assert not call('history',auth=device)['items']
    call('action',dict(op='remove_series',id='K0',confirm=True),403,auth=device)
    call('action',dict(op='remove_series',id='K0'),400)
    call('action',dict(op='sync'),403,auth=device)
    assert call('action',dict(body,page=1),auth=device)['ok']
    call('action',dict(op='download',id='S22'),403,auth=device)
    other=call('action',dict(op='device',id='tablet',profile='second',queue=True))['token']
    call('action',dict(op='download',id='S22'),auth=other)
    call('action',dict(op='pause',confirm=True),403,auth=other)
    assert not call('status',auth=device)['devices']
    assert call('read?id=S22')['progress']['page']==2
    call('action',dict(op='revoke',id=next(d['id'] for d in call('status')['devices'] if d['label']=='test')))
    call('status',code=401,auth=device)
    call('action',dict(op='download',id='S22'))
    if '--browser' in sys.argv:
        from playwright.sync_api import sync_playwright
        with sync_playwright() as pw:
            browser=pw.chromium.launch(executable_path=os.getenv('CHROME'))
            for width in [1366,390]:
                w=browser.new_page(ignore_https_errors=True,viewport=dict(width=width,height=820))
                w.set_default_timeout(7000)
                w.on('pageerror',lambda e: print('ERROR',e))
                w.goto('https://localhost:18792')
                w.fill('input',owner)
                w.click('button')
                w.wait_for_selector('.stats')
                w.click('a[href="#Browse"]')
                w.select_option('select[name=source]',"asura")
                w.wait_for_selector('input[name=min_chapters]')
                w.click('[data-cmd=extra]')
                w.wait_for_selector('option[value="77"]',state='attached')
                w.select_option('select[name=source]',"77")
                w.wait_for_selector('form:not(:has(select[name=sort]))')
                w.click('form button.primary')
                w.wait_for_selector('.book img[src]')
                assert w.evaluate('''() => {let [a,b]=document.querySelectorAll(".book");return a.offsetTop===b.offsetTop && a.innerText==="Alpha" && getComputedStyle(a.querySelector("b")).position==="absolute" && document.documentElement.scrollWidth<=innerWidth}''')
                w.evaluate("scrollTo(0,document.body.scrollHeight)")
                w.wait_for_selector('.book[data-id=S24]')
                assert w.locator('.book').count()==14
                assert not w.locator('.scrollTail').count()
                before=len(handoffs)
                w.once('dialog',lambda dialog:dialog.dismiss())
                w.click('.book[data-id=S11]')
                assert len(handoffs)==before
                w.once('dialog',lambda dialog:dialog.accept())
                w.click('.book[data-id=S11]')
                w.wait_for_selector('.poster')
                assert len(handoffs)==before+1
                w.click('.toCollection')
                w.wait_for_selector('.book[data-id=S24]')
                assert w.locator('.book').count()==14
                w.click('a[href="#Queue"]')
                w.wait_for_selector('[data-cmd=showLegacy]')
                w.click('a[href="#Library"]')
                w.wait_for_selector('.book')
                assert w.evaluate('document.documentElement.scrollWidth<=innerWidth')
                w.evaluate("scrollTo(0,document.body.scrollHeight)")
                w.wait_for_selector(".book:nth-child(96)")
                assert w.evaluate("new Set([...document.querySelectorAll('.book')].map(e=>e.href)).size===96")
                for back in ("browser", "link"):
                    tile=w.locator(".book:nth-child(76)")
                    tile.evaluate("el=>el.scrollIntoView({block:'center'})")
                    y=w.evaluate('scrollY')
                    assert y>1000
                    key=tile.get_attribute('href')
                    tile.click()
                    w.wait_for_selector('.poster')
                    if back=="browser": w.go_back()
                    else: w.click('.toCollection')
                    w.wait_for_selector('.book:nth-child(96)')
                    assert tile.get_attribute('href')==key
                    assert abs(w.evaluate('scrollY')-y)<3,(width,back,y,w.evaluate('scrollY'))
                w.evaluate("scrollTo(0,document.body.scrollHeight)")
                w.wait_for_selector(".book:nth-child(144)")
                assert w.evaluate("new Set([...document.querySelectorAll('.book')].map(e=>e.href)).size===144")
                w.fill('input[name=q]',"Alpha")
                w.click('form .primary')
                w.wait_for_selector(".grid:has(.book:nth-child(2)):not(:has(.book:nth-child(3)))")
                assert not w.locator('.scrollTail').count()
                w.click('a[href="#Series/S11"]')
                assert w.evaluate('document.documentElement.scrollWidth<=innerWidth')
                w.click('a.primary')
                w.wait_for_selector('.sheet[src]')
                w.click('[data-cmd=mode]')
                w.wait_for_selector('.paged .sheet[src]')
                w.click('[data-cmd=bookmark]')
                w.wait_for_selector('output:visible')
                w.click('.bar a')
                w.wait_for_selector('.poster')
                w.click('a[href="#History"]')
                w.wait_for_selector('.visit a[href="#Read/S22"]')
                assert w.evaluate('document.documentElement.scrollWidth<=innerWidth')
                w.click('.visit a[href="#Read/S22"]')
                w.wait_for_selector('.sheet[src]')
                w.click('.bar a')
                w.wait_for_selector('[data-cmd=remove_series]')
                w.once('dialog',lambda dialog:dialog.accept())
                w.click('[data-cmd=remove_series]')
                w.click('a[href="#Removed"]')
                w.click('[data-cmd=restore_series]')
                w.wait_for_selector('[data-cmd=restore_series]',state='detached')
                w.click('a[href="#Settings"]')
                w.wait_for_selector('[data-cmd=device]')
                w.close()
                print('browser',width,'OK')
            browser.close()
    time.sleep(.5)
    print([x for x in open('/proc/%d/status'%p.pid) if x.startswith(('VmRSS','VmHWM'))])
    stop()
    start()
    token=call('session',dict(key=owner))['token']
    env=dict(os.environ,ALEX_HOME=str(root),CREDENTIALS_DIRECTORY=str(root))
    for sid in ['K0','S11','S11']:
        subprocess.run(['bin/alexandria','migrate','--apply','--include-online',sid],check=True,env=env,timeout=12)
    assert call('independence')['copies']==2
    call('action',dict(op='interval',hours=0),400)
    call('action',dict(op='interval',hours=12))
    call('action',dict(op='remove_series',id='K0',confirm=True))
    assert call('library?q=Alpha')['items'][0]['matches']==1
    call('action',dict(op='forget_history',id='S22',confirm=True))
    assert not any(x['id']=='S22' for x in call('history')['items'])
    call('action',dict(op='clear_history',confirm=True))
    stop()
    engine.shutdown()
    engine.server_close()
    start()
    call('status',code=401)
    token=call('session',dict(key=owner))['token']

    assert [s["id"] for s in call("sources?native=1")["sources"]["nodes"]]==["flame","asura"]
    assert call("native_queue")==[]
    assert call('removed')['items'][0]['id']=='K0'
    assert call('history')['items']==[]
    assert call('history',auth=other)['items'][0]['page']==1
    call('action',dict(op='restore_series',id='K0',confirm=True))
    assert call('library?q=Alpha')['items'][0]['matches']==2
    assert call('series?id=S11')['stale']==['S11']
    assert call('library?filter=saved')['items'][0]['id']=='S11'
    db=sqlite3.connect(root/'library.db')
    backup=sqlite3.connect(root/'backup.db')
    db.backup(backup)
    assert backup.execute('pragma integrity_check').fetchone()==('ok',)
    assert backup.execute('select count(*) from series').fetchone()==(2101,)
    backup.close(); db.close(); stop()
    import runpy
    ops=runpy.run_path("deploy/backup")
    ops["snapshot"](root,root,root/"saved")
    (root/"owner").write_text("b"*64)
    ops["restore"](root,root,root/"saved",root/"rollback")
    assert (root/"owner").read_text()==owner
    start()
    token=call("session",dict(key=owner))["token"]

    assert [s["id"] for s in call("sources?native=1")["sources"]["nodes"]]==["flame","asura"]
    assert call("native_queue")==[]
    assert call("library?filter=saved")["items"][0]["id"]=="S11"
    stop()
    import zipfile
    shelf=root/'Shelf'/'TestBook'
    shelf.mkdir(parents=True)
    with zipfile.ZipFile(shelf/'chapter-1.cbz','w',zipfile.ZIP_DEFLATED) as z:
        z.writestr('10.png',icon+b'10')
        z.writestr('2.png',icon+b'2')
    for _ in range(2):subprocess.run(['deploy/import-cbz',str(root/'Shelf'),'--apply'],check=True,env=env)
    with sqlite3.connect(root/'library.db') as testdb:
        testdb.execute("INSERT OR IGNORE INTO removed SELECT id,0 FROM series WHERE id LIKE 'K%' AND id!='K0'")
    subprocess.run(['deploy/verify'],check=True,env=env)
    (root/'sources.json').write_text(json.dumps([dict(api=1,id="repo-test",name="Test",hosts=["example.org"],series=[dict(id="work",title="Test Work",chapters=[dict(number=1,pages=["https://example.org/page.png"])])])]))
    (root/'engines.json').write_text('{"native_only":true}')
    start()
    token=call('session',dict(key=owner))['token']
    report=call('independence')
    assert report['copies']==3 and report['hours']==12 and report['standalone']
    for cid in ['S22','Kb']:
        assert call('read?id='+cid)['pages']==2
        assert call('image/'+cid+'/1')==icon
    assert call('read?id=S22')['progress']['mark']==1
    sid=call('library?engine=L')['items'][0]['id']
    cid=call('series?id='+sid)['chapters'][0]['id']
    assert call('read?id='+cid)['pages']==2
    assert call('image/'+cid+'/1')==icon+b'2'
    # Thumbnails now use bounded dimensions. The full page above must remain byte-identical.
    cover=call('image/'+sid+'/0')
    import struct
    assert cover.startswith(bytes.fromhex('89504e470d0a1a0a'))
    assert struct.unpack('>II',cover[16:24])==(320,320) and len(cover)<len(icon)
    assert call('image/'+sid+'/0')==cover
    assert call('queue')['downloadStatus']['state']=='Native'
    assert call('sources?native=1')['sources']['nodes'][-1]['id']=='repo-test'
    rid=call('search?source=repo-test')['fetchSourceManga']['mangas'][0]['id']
    assert call('action',dict(op='follow',id=rid))['queued']==0
    assert len(call('series?id='+rid)['chapters'])==1
    assert call('action',dict(op='watch',id=rid,enabled=False))['ok']
    assert call('series?id='+rid)['series']['watching']==0
    assert call('image/S22/1',auth=other)==icon
    print('PASS')
finally:
    stop()
