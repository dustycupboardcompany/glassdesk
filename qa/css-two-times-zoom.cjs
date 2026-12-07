const {chromium,devices}=require('playwright-core'), {spawn}=require('node:child_process'), assert=require('node:assert/strict'), path=require('node:path');
const h=spawn(path.resolve('target/release/glassdesk.exe'),['--port=8894','--control'],{windowsHide:true,stdio:['ignore','pipe','ignore']});
(async()=>{
 const pin=await new Promise((ok,err)=>{let value='';const t=setTimeout(()=>err(Error('Host did not start')),5000);h.stdout.on('data',d=>{value+=d;const m=value.match(/Session key: ([a-f0-9]{32})/);if(m){clearTimeout(t);ok(m[1]);}});});
 const b=await chromium.launch({channel:'chrome',headless:true,args:['--enable-gpu']});
 try{
  const p=await b.newPage({...devices['iPhone 13']});
  p.on('pageerror',e=>console.error('Browser error:',e.message));
  await p.goto('http://127.0.0.1:8894/');
  const btn=id=>p.locator('#'+id);
  const data=()=>p.evaluate(()=>{const v=document.querySelector('video'),m=v.getBoundingClientRect(),f=1;return {w:v.videoWidth,h:v.videoHeight,x:m.width*f,y:m.height*f,label:document.querySelector('#zoomLevel').value};});
  const check=async(mode,w)=>{
   let sawNative=false;
   for(let i=0;i<25&&await btn('zoomIn').isEnabled();i++){await btn('zoomIn').tap();const k=await data();if(k.label==='1:1'){sawNative=true;assert.ok(Math.abs(k.x-k.w)<1.5&&Math.abs(k.y-k.h)<1.5);}}
   assert.ok(await btn('zoomIn').isDisabled());
   const v=await data();assert.equal(v.w,w);assert.equal(v.label,'2:1');if(mode.endsWith('portrait'))assert.ok(sawNative,'Missing 1:1 zoom stop');
   assert.ok(Math.abs(2*v.w-v.x)<2&&Math.abs(2*v.h-v.y)<2,JSON.stringify(v));
   console.log(mode,v);
  };
  for(const [mode,w] of [['original',5120],['standard',1600]]){
   await p.setViewportSize({width:390,height:844});
   await btn('powerButton').tap();await btn('quality').selectOption(mode);await btn('pin').fill(pin);await btn('connect').tap();
   await p.waitForFunction(()=>document.querySelector('#state').textContent==='LIVE',null,{timeout:12000});
   if(await btn('zoomOut').isEnabled()){await btn('moreButton').tap();await btn('zoomReset').tap();}
   await check(mode+' portrait',w);
   await p.setViewportSize({width:844,height:390});
   await p.waitForTimeout(150);
   let v=await data();assert.ok(v.x<=2*v.w+2&&v.y<=2*v.h+2,'Upscaling on resize');
   await check(mode+' landscape',w);
   const c=await p.context().newCDPSession(p), send=(type,touchPoints)=>c.send('Input.dispatchTouchEvent',{type,touchPoints});
   const r=await btn('screen').boundingBox(),y=r.y+r.height/2,x=r.x+r.width/2;
   await send('touchStart',[{x:x-20,y,id:1},{x:x+20,y,id:2}]);
   await send('touchMove',[{x:x-110,y,id:1},{x:x+110,y,id:2}]);
   await send('touchEnd',[]);
   await check(mode+' after pinch',w);
   await btn('powerButton').tap();await btn('disconnect').tap();await p.waitForTimeout(750);
  }
 }finally{await b.close();}
})().catch(e=>{console.error(e);process.exitCode=1}).finally(()=>h.kill());
