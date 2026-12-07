use axum::{Router,extract::{State,ws::{Message,WebSocket,WebSocketUpgrade}},http::{HeaderMap,StatusCode},response::{Html,IntoResponse,Response},routing::get};
use serde::Deserialize;
use std::{collections::HashSet, sync::{Arc,atomic::{AtomicBool,Ordering}}, time::Duration};
use subtle::ConstantTimeEq;
use tokio::{io::{AsyncRead,AsyncReadExt}, process::Command, time::timeout};

mod pairing;
mod rtc;
const UI:&str=include_str!("../web/index.html");
type AnyError=Box<dyn std::error::Error+Send+Sync>;

#[derive(Clone)]
struct App { pin:String, pairings:Option<std::path::PathBuf>, origins:Vec<String>, control:bool, demo:bool, crop:bool, fps:u32, size:(i32,i32), busy:Arc<AtomicBool>, stopping:tokio::sync::watch::Receiver<bool> }
struct Busy(Arc<AtomicBool>);
impl Drop for Busy { fn drop(&mut self){self.0.store(false,Ordering::Release)} }

fn allowed_origin(origin:&str)->bool{
 let (scheme,host)=if let Some(s)=origin.strip_prefix("https://"){("https",s)}else if let Some(s)=origin.strip_prefix("http://"){("http",s)}else{return false};
 if host.is_empty() || host.split(':').count()>2 {return false}
 let name=host.split(':').next().unwrap_or_default();
 if scheme=="http"&&!name.ends_with(".ts.net"){ let Ok(a)=name.parse::<std::net::Ipv4Addr>() else {return false}; let [x,y,_,_]=a.octets(); if x!=100||!(64..=127).contains(&y){return false} }
 host.bytes().all(|b|b.is_ascii_alphanumeric()||b".-:".contains(&b))
}

#[tokio::main]
async fn main() -> Result<(),AnyError>{
 let args:Vec<_>=std::env::args().skip(1).collect();
 if args.iter().any(|a|a=="--help"){
  println!("GlassDesk [--demo] [--control] [--crop] [--fps=30|60] [--port=8878] [--origin=https://private-host]");return Ok(())
 }
 if args.iter().any(|a|!matches!(a.as_str(),"--demo"|"--control"|"--crop")&&!["--fps=","--port=","--origin="].iter().any(|p|a.starts_with(p))){return Err("Unknown option; use --help".into())}
 let arg=|k:&str|args.iter().find_map(|a|a.strip_prefix(k));
 let has=|k:&str|args.iter().any(|a|a==k);
 let port=arg("--port=").unwrap_or("8878").parse::<u16>()?;
 let fps=arg("--fps=").unwrap_or("60").parse::<u32>()?;
 if ![30,60].contains(&fps)||port==0{return Err("Invalid port or fps".into())}
 let default_origin=format!("http://127.0.0.1:{port}");
 let mut origins=vec![default_origin.clone()]; for origin in args.iter().filter_map(|x|x.strip_prefix("--origin=")){ if !allowed_origin(origin){return Err("Use HTTPS, or an explicit Tailscale-only HTTP hostname.".into())} if !origins.iter().any(|x|x==origin){origins.push(origin.to_owned());} }
 let mut seed=[0u8;16];getrandom::fill(&mut seed).map_err(|_|"System randomness unavailable")?;
 let pin=seed.iter().map(|b|format!("{b:02x}")).collect::<String>();
 let demo=has("--demo"); let control=has("--control")&&!demo;
 let pairings=std::env::var_os("GLASSDESK_PAIRINGS").map(std::path::PathBuf::from);
 let (stop,stopping)=tokio::sync::watch::channel(false); let app=App{pin,pairings,origins:origins.clone(),control,demo,crop:has("--crop"),fps,size:host_size(),busy:Arc::new(AtomicBool::new(false)),stopping};
 let listener=tokio::net::TcpListener::bind(("127.0.0.1",port)).await?;
 println!("\nGLASSDESK · {} · {} FPS target\nBrowser: {browser}\nSession key: {}\nCapture starts only when paired. Ctrl+C stops sharing.",if demo{"synthetic demo"}else if control{"desktop + control"}else{"desktop view only"},fps,app.pin,browser=origins.join(", "));
 let router=Router::new().route("/",get(||async{link_headers(Html(UI))})).route("/stream",get(stream)).with_state(app);
 axum::serve(listener,router).with_graceful_shutdown(async move{let _=tokio::signal::ctrl_c().await;let _=stop.send(true);}).await?;
 Ok(())
}
fn link_headers(r:impl IntoResponse)->Response{
 let mut r=r.into_response();let h=r.headers_mut();
 h.insert("cache-control","no-store".parse().unwrap());
 h.insert("referrer-policy","no-referrer".parse().unwrap());
 h.insert("x-frame-options","DENY".parse().unwrap());
 h.insert("content-security-policy","default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self' ws: wss:; media-src blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'".parse().unwrap());
 r
}
async fn stream(State(app):State<App>,h:HeaderMap,ws:WebSocketUpgrade)->Response{
 let origin=h.get("origin").and_then(|x|x.to_str().ok());
 let offered=h.get("sec-websocket-protocol").and_then(|x|x.to_str().ok()).unwrap_or("");
 let has=|p:&str|offered.split(',').any(|x|x.trim().as_bytes().ct_eq(p.as_bytes()).into());
 let Some(origin)=origin.filter(|o|app.origins.iter().any(|a|a==o)) else{return StatusCode::FORBIDDEN.into_response()};
 if !has("glassdesk.v1"){return StatusCode::FORBIDDEN.into_response()}
 let mut credentials=offered.split(',').map(str::trim).filter_map(|p|p.strip_prefix("glassdesk.device.").filter(|v|pairing::is_token(v)));
 let device=credentials.next();
 if credentials.next().is_some(){return StatusCode::FORBIDDEN.into_response()}
 let pin_ok=has(&app.pin);
 let device_ok=app.pairings.as_deref().zip(device).is_some_and(|(dir,t)|pairing::valid(dir,origin,t));
 if has("glassdesk.forget"){
  let forgotten=device_ok&&app.pairings.as_deref().zip(device).is_some_and(|(dir,t)|pairing::revoke(dir,origin,t));
  if !forgotten{return StatusCode::FORBIDDEN.into_response()}
  return ws.protocols(["glassdesk.v1"]).on_upgrade(|mut socket|async move{let _=socket.send(Message::Text("{\"forgotten\":true}".into())).await;let _=socket.send(Message::Close(None)).await;});
 }
 if !pin_ok&&!device_ok{return StatusCode::FORBIDDEN.into_response()}
 let remember=pin_ok&&has("glassdesk.remember");let origin=origin.to_owned();
 if app.busy.swap(true,Ordering::AcqRel){return StatusCode::CONFLICT.into_response()}
 let lease=Busy(app.busy.clone());
 let quality=if app.demo{Quality::Standard}else if has("glassdesk.original"){Quality::Original}else if has("glassdesk.wide"){Quality::Wide}else{Quality::Standard};
 let mobile=h.get("user-agent").and_then(|x|x.to_str().ok()).is_some_and(|ua|["iPhone","iPad","Android","Mobile/"].iter().any(|x|ua.contains(x)));
 let rtc=has("glassdesk.rtc");
 let msg_limit=if rtc{24*1024}else{1024};
 ws.protocols(["glassdesk.v1"]).max_message_size(msg_limit).max_frame_size(msg_limit).write_buffer_size(0).max_write_buffer_size(16*1024*1024)
  .on_upgrade(move|sock|async move{let _lease=lease;let result=if rtc{rtc::session(sock,app,mobile,quality,remember,origin).await}else{session(sock,app,mobile,quality,remember,origin).await};if let Err(e)=result{eprintln!("GlassDesk stream error: {e}");}})
}

fn capture_box(app:&App)->(i32,i32,i32,i32){
 let (w,h)=app.size;
 if app.crop&&w>3840 {let cw=w.min(2560);((w-cw)/2,0,cw,h)}else{(0,0,w,h)}
}
#[derive(Clone,Copy,Debug,PartialEq)]
enum Quality{Original,Wide,Standard}
impl Quality{
 fn fps(self,app:&App,mobile:bool)->u32{
  if self==Self::Standard&&mobile{30}else{app.fps}
 }
}
fn make_encoder(app:&App,mobile:bool,quality:Quality,rtp_port:Option<u16>)->Command{
 let fps=quality.fps(app,mobile);
 let native=quality==Quality::Original;
 let bitrate=match quality{Quality::Original=>"10M",Quality::Wide=>"8M",Quality::Standard if mobile=>"2500k",Quality::Standard=>"10M"};
 let mut c=Command::new(std::env::var_os("GLASSDESK_FFMPEG").unwrap_or_else(||"ffmpeg".into()));
 c.kill_on_drop(true).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::inherit());
 c.args(["-hide_banner","-loglevel","error","-nostdin"]);
 if app.demo{
   c.args(["-re","-f","lavfi","-i",&format!("testsrc2=size=1280x720:rate={}",fps),"-c:v","libx264","-preset","ultrafast","-tune","zerolatency","-pix_fmt","yuv420p"]);
 }else{
   let(x,y,w,h)=capture_box(app);
   let rect=if app.crop&&x>0{format!(":offset_x={x}:offset_y={y}:video_size={w}x{h}")}else{String::new()};
   let mut filter=format!("ddagrab=output_idx=0:framerate={}{rect}",fps);
   if !native {
    let limit=if quality==Quality::Wide{3200}else if mobile{1600}else{3840};
    if w>limit{
     let out=if quality==Quality::Wide{3200}else if mobile{1600}else{2560};
     filter.push_str(&format!(",hwdownload,format=bgra,scale={out}:-2:flags=bilinear,format=nv12"));
    }
   }
   c.args(["-f","lavfi","-i",&filter,"-c:v",if native{"hevc_nvenc"}else{"h264_nvenc"},"-preset","p2","-tune","ull","-rc","cbr","-zerolatency","1","-rc-lookahead","0","-forced-idr","1"]);
   if native{c.args(["-profile:v","main","-tag:v","hvc1","-color_range","tv","-colorspace","bt709","-color_primaries","bt709","-color_trc","bt709"]);}
 }
 if rtp_port.is_some() && !native {c.args(["-profile:v","baseline"]);}
 c.args(["-an","-fps_mode","cfr","-r",&fps.to_string(),"-bf","0","-g",&(fps/2).to_string(),"-b:v",bitrate,"-maxrate",bitrate,"-bufsize",if mobile{"500k"}else{"1M"}]);
 if let Some(port)=rtp_port {
  c.args(["-bsf:v",if native {"hevc_mp4toannexb"}else{"h264_mp4toannexb"},"-rtpflags","skip_rtcp","-flush_packets","1","-f","rtp",&format!("rtp://127.0.0.1:{port}?pkt_size=1120")]);
  return c;
 }
 c.args(["-movflags","empty_moov+default_base_moof","-frag_duration",if quality!=Quality::Standard{"16667"}else if mobile{"66667"}else{"33333"},"-flush_packets","1","-f","mp4","pipe:1"]);c
}
async fn session(mut sock:WebSocket,app:App,mobile:bool,quality:Quality,remember:bool,origin:String)->Result<(),AnyError>{
 let mut child=match make_encoder(&app,mobile,quality,None).spawn(){Ok(c)=>c,Err(_)=>{let _=sock.send(Message::Text("Could not launch FFmpeg. Check the host terminal.".into())).await;return Ok(())}};
 let mut src=child.stdout.take().ok_or("No encoder output")?;
 let (tx,mut rx)=tokio::sync::mpsc::channel(3);
 let reader=tokio::spawn(async move{while let Ok(box_bytes)=read_box(&mut src).await{if tx.send(box_bytes).await.is_err(){break;}}});
 let mut input=InputState{keys:HashSet::new(),buttons:HashSet::new(),rect:capture_box(&app),enabled:app.control};
 let device=if remember {app.pairings.as_deref().and_then(|d|pairing::issue(d,&origin).ok())} else {None};
 let cfg=serde_json::json!({"control":app.control,"demo":app.demo,"fps":quality.fps(&app,mobile),"device":device,"remember_failed":remember&&device.is_none()});
 sock.send(Message::Text(cfg.to_string().into())).await?;
 let started=std::time::Instant::now();let mut sent_media=false; let mut stopping=app.stopping.clone();
 let reason=loop{
  tokio::select! {
   _=async { let _=stopping.wait_for(|s|*s).await; }=>break "host stopped", msg=sock.recv()=> match msg{
    Some(Ok(Message::Text(s))) if app.control => {if let Ok(e)=serde_json::from_str::<Event>(&s){
     match e{Event::Tap{x,y,id,b}=>{let applied=input.tap(x,y,b);let ack=serde_json::json!({"tap":id,"applied":applied});if !matches!(timeout(Duration::from_secs(2),sock.send(Message::Text(ack.to_string().into()))).await,Ok(Ok(()))){break "input reply stalled";}},_=>input.apply(e)}
    }},
    Some(Ok(Message::Close(_)))=>break "viewer closed", Some(Err(_))|None=>break "network ended",
    _=>{}
   },
   next=timeout(Duration::from_secs(10),rx.recv())=>match next{
    Ok(Some(b))=>{if !matches!(timeout(Duration::from_secs(4),sock.send(Message::Binary(b.into()))).await,Ok(Ok(()))){break "network send stalled";} sent_media=true;},
    _=>{if !sent_media{let _=sock.send(Message::Text("No video from FFmpeg. Check the host terminal.".into())).await;}break "encoder output stopped";}
   },
  }
 };
 eprintln!("GlassDesk stream ({}, {quality:?}) ended after {} ms: {}",if mobile{"mobile"}else{"desktop"},started.elapsed().as_millis(),reason);
 reader.abort();let _=child.kill().await;
 Ok(())
}
async fn read_box<R:AsyncRead+Unpin>(src:&mut R)->Result<Vec<u8>,AnyError>{
 let mut h=[0u8;8];src.read_exact(&mut h).await?;
 let sz=u32::from_be_bytes(h[..4].try_into()?) as usize;
 if !(8..=12*1024*1024).contains(&sz){return Err("Invalid MP4 box size".into())}
 let mut b=vec![0;sz];b[..8].copy_from_slice(&h);
 src.read_exact(&mut b[8..]).await?;Ok(b)
}

#[derive(Deserialize)]
#[serde(tag="t",rename_all="snake_case")]
enum Event{Move{x:f64,y:f64},Tap{x:f64,y:f64,id:u32,#[serde(default)] b:u8},Drag{x:f64,y:f64,down:bool},Button{b:u8,down:bool},Wheel{d:i32},Key{code:String,down:bool},Release}
struct InputState{keys:HashSet<u16>,buttons:HashSet<u8>,rect:(i32,i32,i32,i32),enabled:bool}
fn code_to_vk(code:&str)->Option<u16>{
 let b=code.as_bytes();
 if b.len()==4&&code.starts_with("Key")&&b[3].is_ascii_uppercase(){return Some(b[3] as u16)}
 if b.len()==6&&code.starts_with("Digit")&&b[5].is_ascii_digit(){return Some(b[5] as u16)}
 Some(match code{
 "Backspace"=>8,"Tab"=>9,"Enter"=>13,"ShiftLeft"=>0xa0,"ShiftRight"=>0xa1,"ControlLeft"=>0xa2,"ControlRight"=>0xa3,"AltLeft"=>0xa4,
 "AltRight"=>0xa5,"Escape"=>27,"Space"=>32,"PageUp"=>33,"PageDown"=>34,"End"=>35,"Home"=>36,"ArrowLeft"=>37,"ArrowUp"=>38,
 "ArrowRight"=>39,"ArrowDown"=>40,"Insert"=>45,"Delete"=>46,"Minus"=>0xbd,"Equal"=>0xbb,"BracketLeft"=>0xdb,"BracketRight"=>0xdd,
 "Backslash"=>0xdc,"Semicolon"=>0xba,"Quote"=>0xde,"Backquote"=>0xc0,"Comma"=>0xbc,"Period"=>0xbe,"Slash"=>0xbf,_=>return None})
}
impl InputState{
 fn target(&self,x:f64,y:f64)->Option<(i32,i32)>{let(a,b,w,h)=self.rect;
  if w<1||h<1||!(0.0..=1.0).contains(&x)||!(0.0..=1.0).contains(&y){return None}
  Some((a+(x*(w-1) as f64).round() as i32,b+(y*(h-1) as f64).round() as i32))
 }
 fn tap(&mut self,x:f64,y:f64,b:u8)->bool{
  if !self.enabled||!matches!(b,0|2)||!self.buttons.is_empty(){return false}
  self.target(x,y).is_some_and(|(px,py)|click_at(px,py,b))
 }
 fn apply(&mut self,e:Event){if !self.enabled{return} match e{
  Event::Move{x,y} if (0.0..=1.0).contains(&x)&&(0.0..=1.0).contains(&y)=>{let(a,b,w,h)=self.rect; set_mouse(a+(x*(w-1) as f64).round() as i32,b+(y*(h-1) as f64).round() as i32);},
  Event::Drag{x,y,down}=>{
   let moved=self.target(x,y).is_some_and(|(px,py)|set_mouse(px,py));
   if down&&moved&&!self.buttons.contains(&0)&&mouse_edge(0,true){self.buttons.insert(0);}
   if !down&&self.buttons.remove(&0){mouse_edge(0,false);}
  },
  Event::Button{b,down} if b<=2=> {let changed=if down{self.buttons.insert(b)}else{self.buttons.remove(&b)};if changed{mouse_edge(b,down);}},
  Event::Wheel{d}=>wheel(d.clamp(-480,480)),
  Event::Key{code,down}=> {if let Some(v)=code_to_vk(&code){let changed=if down{self.keys.insert(v)}else{self.keys.remove(&v)};if changed{key(v,down)}}},
  Event::Release=>self.release(),
  _=>{}
 }}
 fn release(&mut self){for v in self.keys.drain(){key(v,false)}for b in self.buttons.drain(){mouse_edge(b,false);}}
}
impl Drop for InputState{fn drop(&mut self){self.release()}}
#[cfg(windows)]
use windows_sys::Win32::UI::{Input::KeyboardAndMouse::*,WindowsAndMessaging::*};
#[cfg(windows)]
fn host_size()->(i32,i32){unsafe{
 windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
 (GetSystemMetrics(SM_CXSCREEN),GetSystemMetrics(SM_CYSCREEN))
}}
#[cfg(windows)]
fn set_mouse(x:i32,y:i32)->bool{unsafe{SetCursorPos(x,y)!=0}}
#[cfg(windows)]
fn mouse(flag:u32,data:u32)->bool{unsafe{
 let entry=INPUT{r#type:INPUT_MOUSE,Anonymous:INPUT_0{mi:MOUSEINPUT{dwFlags:flag,mouseData:data,..std::mem::zeroed()}}};
 SendInput(1,&entry,std::mem::size_of::<INPUT>() as i32)==1
}}
#[cfg(windows)]
fn mouse_edge(b:u8,down:bool)->bool{mouse(match(b,down){(0,true)=>MOUSEEVENTF_LEFTDOWN,(0,false)=>MOUSEEVENTF_LEFTUP,(1,true)=>MOUSEEVENTF_MIDDLEDOWN,(1,false)=>MOUSEEVENTF_MIDDLEUP,(2,true)=>MOUSEEVENTF_RIGHTDOWN,_=>MOUSEEVENTF_RIGHTUP},0)}
#[cfg(windows)]
fn click_at(x:i32,y:i32,b:u8)->bool{unsafe{
 if SetCursorPos(x,y)==0{return false}
 let event=|flag|INPUT{r#type:INPUT_MOUSE,Anonymous:INPUT_0{mi:MOUSEINPUT{dwFlags:flag,..std::mem::zeroed()}}};
 let (down,up)=if b==2{(MOUSEEVENTF_RIGHTDOWN,MOUSEEVENTF_RIGHTUP)}else{(MOUSEEVENTF_LEFTDOWN,MOUSEEVENTF_LEFTUP)};
 let entries=[event(down),event(up)];
 let sent=SendInput(2,entries.as_ptr(),std::mem::size_of::<INPUT>() as i32);
 if sent==1{mouse_edge(b,false);}
 sent==2
}}
#[cfg(not(windows))]
fn click_at(_:i32,_:i32,_:u8)->bool{false}
#[cfg(windows)]
fn wheel(d:i32){mouse(MOUSEEVENTF_WHEEL,d as u32);}
#[cfg(windows)]
fn key(v:u16,down:bool){unsafe{
 let ext=if matches!(v,33..=40|45|46|0xa3|0xa5){KEYEVENTF_EXTENDEDKEY}else{0};
 let entry=INPUT{r#type:INPUT_KEYBOARD,Anonymous:INPUT_0{ki:KEYBDINPUT{wVk:v,dwFlags:ext|if down{0}else{KEYEVENTF_KEYUP},..std::mem::zeroed()}}};
 SendInput(1,&entry,std::mem::size_of::<INPUT>() as i32);
}}
#[cfg(not(windows))]fn host_size()->(i32,i32){(1280,720)}
#[cfg(not(windows))]fn set_mouse(_:i32,_:i32)->bool{false}
#[cfg(not(windows))]fn mouse_edge(_:u8,_:bool)->bool{false}
#[cfg(not(windows))]fn wheel(_:i32){}
#[cfg(not(windows))]fn key(_:u16,_:bool){}

#[cfg(test)]
mod tests{
 use super::*;
 #[tokio::test]async fn framed_mp4(){
 let mut good=&b"\0\0\0\x0cmoovtest"[..];assert_eq!(&read_box(&mut good).await.unwrap()[8..],b"test");
 let mut bad=&b"\xff\xff\xff\xffmdat"[..];assert!(read_box(&mut bad).await.is_err());
 let mut truncated=&b"\0\0\0\x0cmdat~~"[..];assert!(read_box(&mut truncated).await.is_err());
 }
 #[test]fn input_allowlist(){assert_eq!(code_to_vk("KeyA"),Some(65));assert_eq!(code_to_vk("MetaLeft"),None);assert_eq!(code_to_vk("Digit5"),Some(53));}
}
