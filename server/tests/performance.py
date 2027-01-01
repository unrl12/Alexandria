"""Isolated generated library. Set BASELINE to also compare an older build."""
import statistics
exec(open('tests/check.py').read().split('\ntry:\n    start()')[0].replace("['bin/alexandria']","[binary]"))
(root/'engines.json').write_text('{"native_only":true}')
binary=os.getenv('BASELINE','bin/alexandria')
start()
stop()
db=sqlite3.connect(root/'library.db')
for n in range(300):
 db.execute("INSERT INTO series VALUES(?,?,?,?,?,?,?,?,?,?,NULL)",(f'L{n}',f'Book {n}','Author','en','','',120,'Local CBZ',n,''))
 db.executemany("INSERT INTO chapters VALUES(?,?,?,?,?,?,?,?,?,?)",[(f'L{n}_{j}',f'L{n}',str(j),j,1,2,'Local',0,None,n) for j in range(120)])
folder="L"+"f"*32
d=root/'native'/folder
d.mkdir(parents=True)
(d/'complete.json').write_text('["image/png"]')
(d/'1').write_bytes(icon)
db.execute('INSERT INTO copies VALUES(?,?,1)',('L0_0',folder))
db.commit()
db.close()
def bench(binary_name):
 global token,binary
 binary=binary_name
 start()
 try:
    token=call('session',dict(key=owner))['token']
    results=[]
    for path in ['library','library?sort=recent','library?page=6','image/L0/0']:
        samples=[]
        for _ in range(7):
            t=time.perf_counter()
            res=call(path)
            samples.append((time.perf_counter()-t)*1000)
        print(binary_name,path,round(statistics.median(samples),2),'ms',flush=True)
        if path.startswith('library'):results.append(res['items'])
    return results
 finally:stop()
if os.getenv('BASELINE'):
 old=bench(binary)
 assert old==bench('bin/alexandria')
else:bench(binary)
binary='bin/alexandria'
start()
try:
 token=call('session',dict(key=owner))['token']
 assert call('image/L0/0')
 assert sqlite3.connect(root/'library.db').execute('select count(*) from cover_cache').fetchone()[0]>=1
 print('Restart, index and cover cache passed')
finally:stop()
