const {chromium,devices}=require('playwright-core');
const fs=require('node:fs'),assert=require('node:assert/strict');
(async()=>{
 const b=await chromium.launch({channel:'chrome',headless:true});
 try{
  const p=await b.newPage({...devices['iPhone 13']});
  let count=0,socket;
  await p.route('http://127.0.0.1:8971/',r=>r.fulfill({contentType:'text/html',body:fs.readFileSync('web/index.html','utf8')}));
  await p.routeWebSocket('ws://127.0.0.1:8971/stream',r=>{count++;socket=r;r.send(JSON.stringify({control:true,fps:60}));});
  await p.goto('http://127.0.0.1:8971/');
  await p.locator('#powerButton').tap();await p.locator('#pin').fill('a'.repeat(32));await p.locator('#connect').tap();
  const ctrl=p.locator('#control');await ctrl.tap();
  const drag=p.locator('#dragMode'),right=p.locator('#rightTap');
  for(const button of [drag,right]){
   assert.equal(await button.getAttribute('aria-pressed'),'false');
   for(let i=0;i<12;i++){
    await button.tap();assert.equal(await button.getAttribute('aria-pressed'),String(i%2===0));
   }
   // A touch followed by a legacy click on the same button must not flip it twice.
   await button.tap();
   await button.dispatchEvent('click',{detail:1});
   assert.equal(await button.getAttribute('aria-pressed'),'true');
   await button.press('Space');assert.equal(await button.getAttribute('aria-pressed'),'false');
   await button.tap();assert.equal(await button.getAttribute('aria-pressed'),'true');
  }
  await socket.close();
  await p.locator('#dragMode[aria-pressed=true]').waitFor();
  assert.equal(count,2);assert.equal(await right.getAttribute('aria-pressed'),'true');
  await ctrl.tap();await ctrl.tap();
  assert.equal(await drag.getAttribute('aria-pressed'),'false');assert.equal(await right.getAttribute('aria-pressed'),'false');
  console.log('PASS repeated mobile toggles, duplicate compatibility click, keyboard, reconnect and explicit reset');
 }finally{await b.close();}
})().catch(e=>{console.error(e);process.exitCode=1});
