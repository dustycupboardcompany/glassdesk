use super::{App, AnyError, Event, InputState, Quality, capture_box, make_encoder};
use axum::extract::ws::{Message, WebSocket};
use std::{collections::HashSet, net::{IpAddr, Ipv4Addr}, sync::Arc, time::Duration};
use tokio::{net::UdpSocket, time::timeout};
use webrtc::{
    api::{APIBuilder, interceptor_registry::register_default_interceptors, media_engine::MediaEngine, setting_engine::SettingEngine},
    ice::{mdns::MulticastDnsMode, network_type::NetworkType, udp_mux::{UDPMuxDefault, UDPMuxParams}, udp_network::UDPNetwork},
    interceptor::registry::Registry,
    peer_connection::{configuration::RTCConfiguration, peer_connection_state::RTCPeerConnectionState, sdp::session_description::RTCSessionDescription},
    rtp_transceiver::rtp_codec::{RTCRtpCodecCapability, RTCRtpCodecParameters, RTPCodecType},
    track::track_local::{TrackLocalWriter, track_local_static_rtp::TrackLocalStaticRTP},
};

fn private_origin_ip(origin: &str) -> Option<Ipv4Addr> {
    let h = origin.split_once("://")?.1.split(':').next()?;
    let ip: Ipv4Addr = h.parse().ok()?;
    let [a, b, _, _] = ip.octets();
    (ip == Ipv4Addr::LOCALHOST || ip.is_private() || a == 100 && (64..=127).contains(&b)).then_some(ip)
}

pub async fn session(mut sock: WebSocket, app: App, mobile: bool, quality: Quality, remember: bool, origin: String) -> Result<(), AnyError> {
    if let Err(e) = run(&mut sock, app, mobile, quality, remember, &origin).await {
        eprintln!("GlassDesk WebRTC ended: {e}");
        let _ = timeout(Duration::from_secs(1), sock.send(Message::Text(serde_json::json!({"rtcError":e.to_string()}).to_string().into()))).await;
    }
    Ok(())
}

async fn run(sock: &mut WebSocket, app: App, mobile: bool, quality: Quality, remember: bool, origin: &str) -> Result<(), AnyError> {
    let ip = private_origin_ip(origin).ok_or("WebRTC requires the numeric LAN or Tailscale address")?;
    let text = match timeout(Duration::from_secs(8), sock.recv()).await? {
        Some(Ok(Message::Text(t))) => t,
        _ => return Err("WebRTC offer not received".into()),
    };
    #[derive(serde::Deserialize)]
    struct Offer { offer: String }
    let Offer {offer} = serde_json::from_str(&text)?;
    if offer.lines().filter(|l| l.starts_with("m=")).count()!=1 || !offer.lines().any(|l|l.trim()=="a=recvonly") {return Err("Expected one receive-only WebRTC video track".into());}
    let mime = if quality == Quality::Original { "video/H265" } else { "video/H264" };
    let encoding = mime.split_once('/').unwrap().1;
    // Use the fmtp offered by the selected browser for H.265. For H.264, require
    // packetization mode 1 and the constrained-baseline profile used by NVENC.
    let caps = offered_codec(&offer, encoding).ok_or_else(||format!("This browser did not offer {encoding} over WebRTC. Choose another stream quality or WebSocket."))?;
    let cap = RTCRtpCodecCapability {
        mime_type: mime.into(), clock_rate: 90000,
        sdp_fmtp_line: caps.1,
        rtcp_feedback: vec![webrtc::rtp_transceiver::RTCPFeedback{typ:"nack".into(),parameter:String::new()}],
        ..Default::default()
    };
    let mut media = MediaEngine::default();
    media.register_codec(RTCRtpCodecParameters { capability: cap.clone(), payload_type: caps.0, ..Default::default() }, RTPCodecType::Video)?;
    let registry = register_default_interceptors(Registry::new(), &mut media)?;
    let mut settings = SettingEngine::default();
    settings.set_network_types(vec![NetworkType::Udp4]);
    settings.set_ice_multicast_dns_mode(MulticastDnsMode::Disabled);
    settings.set_lite(true);
    settings.set_include_loopback_candidate(ip.is_loopback());
    settings.set_ip_filter(Box::new(move |a| a == IpAddr::V4(ip)));
    let rtc_port = std::env::var("GLASSDESK_RTC_PORT").ok().and_then(|p|p.parse::<u16>().ok()).unwrap_or(8896);
    let ice = UdpSocket::bind((ip, rtc_port)).await.map_err(|_|"WebRTC UDP port is unavailable")?;
    let mux = UDPMuxDefault::new(UDPMuxParams::new(ice));
    settings.set_udp_network(UDPNetwork::Muxed(mux.clone()));
    let api = APIBuilder::new().with_setting_engine(settings).with_media_engine(media).with_interceptor_registry(registry).build();
    let pc = api.new_peer_connection(RTCConfiguration::default()).await?;
    let result = async {
        let track = Arc::new(TrackLocalStaticRTP::new(cap, "desktop".into(), "glassdesk".into()));
        let sender = pc.add_track(track.clone()).await?;
        pc.set_remote_description(RTCSessionDescription::offer(offer)?).await?;
        let mut gathered = pc.gathering_complete_promise().await;
        pc.set_local_description(pc.create_answer(None).await?).await?;
        timeout(Duration::from_secs(3), gathered.recv()).await?;
        let answer = pc.local_description().await.ok_or("No WebRTC answer")?;
        if !answer.sdp.contains("a=candidate:") { return Err("No private WebRTC UDP candidate".into()); }
        let device = if remember {app.pairings.as_deref().and_then(|d|super::pairing::issue(d,origin).ok())} else {None};
        let cfg = serde_json::json!({"answer":answer.sdp,"control":app.control,"demo":app.demo,"fps":quality.fps(&app,mobile),"device":device,"remember_failed":remember&&device.is_none()});
        timeout(Duration::from_secs(2), sock.send(Message::Text(cfg.to_string().into()))).await??;
        // Begin capture only once the authenticated media peer is connected.
        timeout(Duration::from_secs(10), async {
            loop {
                match pc.connection_state() {
                    RTCPeerConnectionState::Connected => return Ok(()),
                    RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed => return Err("WebRTC ICE or DTLS failed"),
                    _ => tokio::time::sleep(Duration::from_millis(30)).await,
                }
            }
        }).await.map_err(|_|"WebRTC UDP could not connect. Switch to WebSocket.")??;
        let rtp = UdpSocket::bind((Ipv4Addr::LOCALHOST,0)).await?;
        let mut child = make_encoder(&app,mobile,quality,Some(rtp.local_addr()?.port())).spawn()?;
        let mut input = InputState{keys:HashSet::new(),buttons:HashSet::new(),rect:capture_box(&app),enabled:app.control};
        let mut stopping = app.stopping.clone();
        let mut buf = [0;1500];
        let mut last_frame = tokio::time::Instant::now();
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        let mut rtcp_buffer = [0u8;1500];
        loop {
            tokio::select! {
                _=async {let _=stopping.wait_for(|v|*v).await;}=>break,
                msg=sock.recv()=>match msg {
                    Some(Ok(Message::Text(s))) if app.control=>if let Ok(e)=serde_json::from_str::<Event>(&s) {
                        match e {
                            Event::Tap{x,y,id,b}=>{
                                let applied=input.tap(x,y,b);
                                let ack=serde_json::json!({"tap":id,"applied":applied});
                                timeout(Duration::from_secs(2),sock.send(Message::Text(ack.to_string().into()))).await??;
                            },
                            _=>input.apply(e),
                        }
                    },
                    Some(Ok(Message::Close(_)))|Some(Err(_))|None=>break,
                    _=>{},
                },
                got=rtp.recv_from(&mut buf)=>{
                    let (n,from)=got?;
                    if from.ip().is_loopback() && n>=12 {
                        track.write(&buf[..n]).await?;
                        last_frame=tokio::time::Instant::now();
                    }
                },
                _=sender.read(&mut rtcp_buffer)=>{},
                _=tick.tick()=>{
                    if last_frame.elapsed()>Duration::from_secs(6) || child.try_wait()?.is_some(){return Err("WebRTC encoder stopped sending video".into());}
                    if matches!(pc.connection_state(),RTCPeerConnectionState::Failed|RTCPeerConnectionState::Closed){break;}
                },
            }
        }
        let _=child.kill().await;
        Ok(())
    }.await;
    let _=pc.close().await;
    use webrtc::ice::udp_mux::UDPMux;
    let _=mux.close().await;
    result
}

fn offered_codec(sdp:&str,name:&str)->Option<(u8,String)>{
    let mut in_video=false;
    let mut ids=vec![];
    let mut fmtps=std::collections::HashMap::new();
    for line in sdp.lines(){
        let line=line.trim();
        if line.starts_with("m="){in_video=line.starts_with("m=video ");continue;}
        if !in_video{continue;}
        if let Some((id,enc))=line.strip_prefix("a=rtpmap:").and_then(|v|v.split_once(' ')){
            if enc.eq_ignore_ascii_case(&format!("{name}/90000")) {
                if let Ok(id)=id.parse::<u8>(){ids.push(id);}
            }
        }
        if let Some((id,fmtp))=line.strip_prefix("a=fmtp:").and_then(|v|v.split_once(' ')){
            if let Ok(id)=id.parse::<u8>(){fmtps.insert(id,fmtp);}
        }
    }
    ids.into_iter().find_map(|id|{
        let fmt=*fmtps.get(&id).unwrap_or(&"");
        if name=="H264" && (!fmt.contains("packetization-mode=1") || !fmt.contains("profile-level-id=42e0")){return None;}
        if name=="H265" && fmt.split(';').map(str::trim).any(|v|v.starts_with("profile-id=")&&v!="profile-id=1"){return None;}
        Some((id,fmt.to_owned()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_rtc_origin(){
        for good in ["http://127.0.0.1:8894","http://100.64.1.2:8878","https://192.168.2.4:8879"]{assert!(private_origin_ip(good).is_some());}
        for bad in ["https://x.example","https://8.8.8.8","http://0.0.0.0"]{assert!(private_origin_ip(bad).is_none());}
    }
    #[test]
    fn picks_main_hevc_or_browser_baseline(){
        let s="m=video 9 UDP/TLS/RTP/SAVPF 102 105 109\r\na=rtpmap:102 H264/90000\r\na=fmtp:102 profile-level-id=42e01f;packetization-mode=1\r\na=rtpmap:105 H265/90000\r\na=fmtp:105 profile-id=2\r\na=rtpmap:109 H265/90000\r\na=fmtp:109 profile-id=1;level-id=153\r\n";
        assert_eq!(offered_codec(s,"H264").unwrap().0,102);
        assert_eq!(offered_codec(s,"H265").unwrap().0,109);
    }
}
