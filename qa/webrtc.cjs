const {chromium,devices}=require('playwright-core'),{spawn}=require('node:child_process'),path=require('node:path'),assert=require('node:assert/strict');
const port=8894;
const url='http://127.0.0.1:'+port;
const host=spawn(path.resolve(process.env.GLASSDESK_TEST_EXE||'target/release/glassdesk.exe'),['--port='+port,'--demo'],{windowsHide:true,stdio:['ignore','pipe','inherit'],env:{...process.env,GLASSDESK_RTC_PORT:'8895'}});
(async()=>{
 const key=await new Promise((r,j)=>{let b='';const t=setTimeout(()=>j(Error('host timed out')),8000);host.stdout.on('data',d=>{b+=d;const m=b.match(/Session key: ([a-f0-9]{32})/);if(m){clearTimeout(t);r(m[1]);}});});
 const browser=await chromium.launch({channel:'chrome',headless:true,args:['--enable-gpu']});
 try{
 const page=await browser.newPage({...devices['iPhone 13']});
 await page.addInitScript(()=>{
  const Native=RTCPeerConnection;
  window.RTCPeerConnection=class extends Native{constructor(...args){super(...args);window.probePC=this;}};
 });
 page.on('pageerror',e=>console.log('Page error:',e.message));
 await page.goto(url);
 console.log('RTC codecs:',(await page.evaluate(()=>RTCRtpReceiver.getCapabilities('video').codecs.map(c=>c.mimeType))).filter((v,i,a)=>a.indexOf(v)===i));
 const pairs=[['rtc','standard',1280,720],['socket','standard',1280,720]];
 const btn=id=>page.locator('#'+id);
 for(const [transport,quality,w,h] of pairs){
  await btn('powerButton').tap();await btn('transport').selectOption(transport);await btn('quality').selectOption(quality);await btn('pin').fill(key);await btn('connect').tap();
  try{await page.waitForFunction(()=>document.querySelector('#state').textContent==='LIVE',null,{timeout:17000});}
  catch(e){console.log(await page.evaluate(async()=>({stats:[...(await window.probePC?.getStats()||new Map()).values()].filter(x=>x.type==="inbound-rtp").map(x=>({bytes:x.bytesReceived,frames:x.framesDecoded,packets:x.packetsReceived,received:x.framesReceived,key:x.keyFramesDecoded})),track:document.querySelector("video").srcObject?.getVideoTracks().map(t=>[t.readyState,t.muted]),state:document.querySelector('#state').textContent,ice:window.probePC?.iceConnectionState,peer:window.probePC?.connectionState,answer:window.probePC?.remoteDescription?.sdp.split(/\r?\n/).filter(x=>x.startsWith('a=rtpmap')||x.startsWith('m='))})));throw e;}
  await page.waitForTimeout(1400);
  const metrics=await page.evaluate(async isRTC=>{
   const v=document.querySelector('video'),r={w:v.videoWidth,h:v.videoHeight,decoded:v.getVideoPlaybackQuality().totalVideoFrames,display:document.querySelector('#info').textContent};
   if(isRTC&&window.probePC){const q=await window.probePC.getStats(),v=[...q.values()].find(e=>e.type==='inbound-rtp'&&e.kind==='video'),t=[...q.values()].find(e=>e.type==='transport'),pair=q.get(t?.selectedCandidatePairId),local=q.get(pair?.localCandidateId),remote=q.get(pair?.remoteCandidateId);
    Object.assign(r,{codec:q.get(v?.codecId)?.mimeType,fps:v?.framesPerSecond,ice:pair?.state,local:local?.protocol,remote:remote?.protocol,frames:v?.framesDecoded,dropped:v?.framesDropped});}
   return r;
  },transport==='rtc');
  console.log(transport,quality,metrics);
  assert.deepEqual([metrics.w,metrics.h],[w,h]);assert.ok(metrics.decoded>=20);
  if(transport==='rtc'){assert.equal(metrics.codec,'video/H264');assert.equal(metrics.remote,'udp');assert.equal(metrics.ice,'succeeded');}
  await btn('powerButton').tap();await btn('disconnect').tap();await page.waitForTimeout(650);
 }
 }finally{await browser.close();}
})().catch(e=>{console.error(e.message);process.exitCode=1;}).finally(()=>host?.kill());
