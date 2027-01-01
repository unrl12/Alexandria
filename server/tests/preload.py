"""Run against bundled assets with simulated chapter pages, no live origin required."""
from pathlib import Path
import os
from playwright.sync_api import sync_playwright
with sync_playwright() as pw:
 b=pw.chromium.launch(executable_path=os.getenv("CHROME","/tmp/chromium"))
 for assets in (Path("web"),):
  for mode in ("vertical","paged"):
   w=b.new_page(viewport={"width":390,"height":820})
   w.set_default_timeout(4000)
   w.add_init_script('window.Pairing={load:()=>"",save:s=>true};sessionStorage.alex="x";localStorage.mode="'+mode+'"')
   seen=[]
   def response(r):
    path=r.request.url.split(".test")[1]
    if path.startswith('/api/v1/read'):r.fulfill(json={'pages':80,'id':'F1','via':'F1','progress':{'rev':0,'page':1}})
    elif path.startswith('/api/v1/image'):
     seen.append(int(path.split('/')[-1]));r.fulfill(path="web/icon.png")
    elif path.startswith('/api/v1/action'): r.fulfill(json={'ok':True})
    elif path in ['/','/app.js','/style.css']:r.fulfill(path=str(assets/(path[1:] or 'index.html')))
    else:r.abort()
   w.route('https://reader.test/**',response)
   w.goto('https://reader.test/#Read/F1')
   w.wait_for_function("document.querySelector('.sheet')?.naturalWidth>0")
   w.wait_for_timeout(450)
   assert seen[0]==1 and 5 in seen and len(seen)<10,seen
   w.select_option('#jump','30')
   w.wait_for_function('document.querySelectorAll(".sheet")[29].naturalWidth>0')
   w.wait_for_timeout(250)
   assert 30 in seen and 33 in seen and len(seen)<20,seen
   print(assets,mode,seen)
   w.close()
