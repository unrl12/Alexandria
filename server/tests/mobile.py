exec(open('tests/check.py').read().split('\ntry:\n    start()')[0])
from playwright.sync_api import sync_playwright
(root/'engines.json').write_text('{"native_only":true}')
(root/'sources.json').write_text(json.dumps([dict(api=1,id="repo-local",name="Test titles",hosts=["example.org"],series=[dict(id=str(n),title="Example "+str(n),description="A test book",chapters=[dict(number=1,pages=['https://example.org/page.png'])]) for n in range(3)])]))
start()
try:
 token=call("session",dict(key=owner))["token"]
 def pair(name,catalog):return call("action",dict(op="device",id=name,profile="owner",queue=True,catalog=catalog))["token"]
 phone=pair('phone',True)
 plain=pair('plain',False)
 call('sources?native=1',code=403,auth=plain)
 call('preview?id=F1',code=403,auth=plain)
 call('action',dict(op='device',id='denied'),403,auth=phone)
 call('action',dict(op='add',id='S2'),403,auth=phone)
 call('search?source=77',code=403,auth=phone)
 assert call('status',auth=phone)['catalog_control']
 assert len(call('sources?native=1',auth=phone)['sources']['nodes'])==3
 with sync_playwright() as pw:
    browser=pw.chromium.launch(executable_path=os.environ.get('CHROME','/tmp/chromium'))
    for i,width in enumerate([1366,390]):
        w=browser.new_page(ignore_https_errors=True,viewport=dict(width=width,height=820))
        w.set_default_timeout(4000)
        w.on('pageerror',lambda e: print('ERROR',e))
        w.goto('https://localhost:18792')
        w.fill('input',owner)
        w.click('button')
        w.wait_for_selector('.stats')
        w.click('a[href="#Browse"]')
        w.wait_for_selector('input[value="100"]')
        w.click('button[data-id="repo-local"]')
        w.click('.book:nth-child('+str(1+i)+')')
        w.wait_for_selector('a[href^="#Sample/"]')
        assert len(call('library')['items'])==i
        assert not call('native_queue')
        w.click('a[href^="#Sample/"]')
        w.wait_for_selector('.sheet')
        w.click('.bar a')
        w.wait_for_selector('[data-cmd=save_only]')
        assert not call('history')['items']
        w.click('[data-cmd=save_only]')
        w.wait_for_selector('[data-cmd=enableWatch]')
        assert not call('native_queue')
        w.click('[data-cmd=enableWatch]')
        w.wait_for_selector('[data-cmd=disableWatch]')
        w.click('a[href="#Settings"]')
        w.wait_for_selector('[data-cmd=logout]')
        print('Passed',width)
        w.close()
 assert len(call('library')['items'])==2
 assert not call('native_queue')
 r=call('search?source=repo-local',auth=phone)['fetchSourceManga']['mangas'][2]
 assert call('action',dict(op='add',id=r['id']),auth=phone)['queued']==1
 assert len(call('native_queue'))==1
 print('queue passed')
finally:stop()
