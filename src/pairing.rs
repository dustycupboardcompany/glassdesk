use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs::{self, OpenOptions}, io::{self,Write}, path::{Path,PathBuf}};

const LIMIT:usize=32;
#[derive(Serialize,Deserialize)]
// Serde ignores the legacy expires field; existing pairings remain valid.
struct Pairing { origin:String }
fn hex(s:&[u8])->String{s.iter().map(|b|format!("{b:02x}")).collect()}
pub fn is_token(token:&str)->bool{token.len()==64&&token.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))}
fn record(dir:&Path,token:&str)->PathBuf{dir.join(format!("{}.json",hex(&Sha256::digest(token.as_bytes()))))}
fn read(path:&Path)->Option<Pairing>{
 if fs::metadata(path).ok()?.len()>1024{return None}
 serde_json::from_slice(&fs::read(path).ok()?).ok()
}
pub fn valid(dir:&Path,origin:&str,token:&str)->bool{
 if !is_token(token){return false}
 read(&record(dir,token)).is_some_and(|r|r.origin==origin)
}
pub fn issue(dir:&Path,origin:&str)->io::Result<String>{
 fs::create_dir_all(dir)?;
 let mut count=0;
 for entry in fs::read_dir(dir)?.flatten(){
  let p=entry.path();
  if p.extension().and_then(|v|v.to_str())!=Some("json")||!p.file_stem().and_then(|v|v.to_str()).is_some_and(is_token){continue}
  count+=1;
 }
 if count>=LIMIT{return Err(io::Error::other("Remembered browser limit reached"))}
 let mut b=[0u8;32];getrandom::fill(&mut b).map_err(|_|io::Error::other("System randomness unavailable"))?;
 let token=hex(&b);let file=record(dir,&token);
 let mut out=OpenOptions::new().write(true).create_new(true).open(&file)?;
 let bytes=serde_json::to_vec(&Pairing{origin:origin.to_owned()})?;
 if let Err(e)=out.write_all(&bytes).and_then(|_|out.sync_data()){drop(out);let _=fs::remove_file(file);return Err(e)}
 Ok(token)
}
pub fn revoke(dir:&Path,origin:&str,token:&str)->bool{
 valid(dir,origin,token)&&fs::remove_file(record(dir,token)).is_ok()
}

#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn scoped_persistent_revocable(){
  let mut b=[0u8;8];getrandom::fill(&mut b).unwrap();
  let dir=std::env::temp_dir().join(format!("glassdesk-pairing-{}",hex(&b)));
  let a="http://100.64.1.2:8878";let b="https://192.168.1.2:8879";
  let token=issue(&dir,a).unwrap();
  assert!(valid(&dir,a,&token));
  assert!(!valid(&dir,b,&token));
  assert!(!valid(&dir,a,"../secrets"));
  assert!(!revoke(&dir,b,&token));assert!(revoke(&dir,a,&token));assert!(!valid(&dir,a,&token));
  let old=issue(&dir,a).unwrap();
  fs::write(record(&dir,&old),serde_json::json!({"origin":a,"expires":1}).to_string()).unwrap();
  assert!(valid(&dir,a,&old));
  assert!(revoke(&dir,a,&old));fs::remove_dir(dir).unwrap();
 }
}
