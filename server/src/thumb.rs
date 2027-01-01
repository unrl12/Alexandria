//! Small server-side cover cache. Never used for chapter pages.
use super::*;
use ::image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use std::collections::VecDeque;
use std::io::Cursor;
use std::sync::{LazyLock, Weak};
use std::time::Instant;

type Key = [u8;32];
type Cover = (String, Vec<u8>);
type Flight = tokio::sync::OnceCell<Option<Cover>>;
const MAX_BYTES:usize = 12 << 20;
const MAX_ENTRIES:usize = 512;
static DECODE: tokio::sync::Semaphore=tokio::sync::Semaphore::const_new(1);
static CACHE:LazyLock<Mutex<Cache>>=LazyLock::new(Default::default);

#[derive(Default)]
struct Cache {
    recent:VecDeque<(Key,Instant,Cover)>,
    flights: Map<Key,Weak<Flight>>,
    bytes:usize
}

impl Cache {
    fn get(&mut self, k:&Key)->Option<Cover>{
        let i=self.recent.iter().position(|v| &v.0==k)?;
        let item=self.recent.remove(i)?;
        if item.1.elapsed()>=Duration::from_secs(3600){
            self.bytes-=item.2.1.len();
            return None;
        }
        let result=item.2.clone();
        self.recent.push_back(item);
        Some(result)
    }
    fn put(&mut self, k:Key, data:&Cover){
        let size=data.1.len();
        if size>MAX_BYTES{return}
        while self.bytes+size>MAX_BYTES || self.recent.len()>=MAX_ENTRIES {
            if let Some((_,_,old))=self.recent.pop_front(){ self.bytes-=old.1.len() }else{break}
        }
        self.recent.push_back((k,Instant::now(),data.clone()));
        self.bytes+=size;
    }
    fn flight(&mut self,k:Key)->Arc<Flight>{
        self.flights.retain(|_,f|f.strong_count()>0);
        if let Some(active)=self.flights.get(&k).and_then(Weak::upgrade){return active}
        let active=Arc::new(Flight::new());
        self.flights.insert(k,Arc::downgrade(&active));
        active
    }
}

fn resize(buf:&[u8])->Option<Cover>{
    let mut reader=ImageReader::new(Cursor::new(buf)).with_guessed_format().ok()?;
    let mut limits=Limits::default();
    limits.max_image_width=Some(4800);
    limits.max_image_height=Some(6400);
    limits.max_alloc=Some(32<<20);
    reader.limits(limits);
    let decoder=reader.into_decoder().ok()?;
    let (w,h)=decoder.dimensions();
    if (w<=320 && h<=480) || decoder.total_bytes()>(24<<20) || w==0 || h==0{return None}
    let thumb=DynamicImage::from_decoder(decoder).ok()?.thumbnail(320,480);
    let mut dst=Vec::new();
    if thumb.color().has_alpha() && thumb.to_rgba8().pixels().any(|p|p[3]!=255){
        thumb.write_to(&mut Cursor::new(&mut dst),::image::ImageFormat::Png).ok()?;
        return (dst.len()<buf.len()).then(||("image/png".into(),dst))
    }
    ::image::codecs::jpeg::JpegEncoder::new_with_quality(&mut dst,82).encode_image(&thumb.to_rgb8()).ok()?;
    (dst.len()<buf.len()).then(||("image/jpeg".into(),dst))
}
fn key(a:&App,id:&str)->Result<Key>{
    let sql=if native::is(id){"SELECT path FROM paths WHERE id=? AND n=0"}else{
        "SELECT p.folder FROM chapters c JOIN copies p ON p.id=c.id WHERE c.sid=? ORDER BY c.n,c.id LIMIT 1"
    };
    let path:String=a.lock().query_row(sql,[id],|r|r.get(0))?;
    Ok(Sha256::new().chain_update(id.as_bytes()).chain_update([0]).chain_update(path.as_bytes()).finalize().into())
}
pub async fn image(a:&App,id:&str)->Result<Cover>{
    let k=key(a,id)?;
    let flight={
        let mut cache=CACHE.lock().unwrap_or_else(|e|e.into_inner());
        if let Some(hit)=cache.get(&k){return Ok(hit)}
        cache.flight(k)
    };
    let value=flight.get_or_init(||async {
        let hit=a.lock().query_row("SELECT mime,body FROM cover_cache WHERE k=?1 AND stamp>?2",params![k.as_slice(),now()-86400],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Vec<u8>>(1)?))).ok();
        if let Some(data)=hit{
            CACHE.lock().unwrap_or_else(|e|e.into_inner()).put(k,&data);
            return Some(data)
        }
        let data=if native::is(id){native::image(a,id,0).await.ok()?}else{archive::image(a,id,0).ok()?};
        let optimized=if matches!(data.0.as_str(),"image/jpeg"|"image/png"|"image/webp") && data.1.len()>16384 {
            let slot=DECODE.acquire().await.ok()?;
            tokio::task::spawn_blocking(move||{
                let _slot=slot;
                resize(&data.1).unwrap_or(data)
            }).await.ok()?
        }else{data};
        if key(a,id).ok()==Some(k){
            CACHE.lock().unwrap_or_else(|e|e.into_inner()).put(k,&optimized);
            if optimized.1.len()<=256*1024{
                // 256 slots of at most 256 KiB. Cache writes are best effort.
                let db=a.lock();
                let _=db.execute("INSERT OR REPLACE INTO cover_cache VALUES(?,?,?,?)",params![k.as_slice(),optimized.0,optimized.1,now()]);
                let _=db.execute("DELETE FROM cover_cache WHERE rowid IN (SELECT rowid FROM cover_cache ORDER BY rowid DESC LIMIT -1 OFFSET 256)",[]);
            }
        }
        Some(optimized)
    }).await;
    value.clone().context("cover unavailable")
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn shrink_and_bound(){
        let src=::image::RgbImage::from_fn(800,1200,|x,y|::image::Rgb([x as u8,y as u8,(x^y) as u8]));
        let mut data=Vec::new();
        ::image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data,95).encode_image(&src).unwrap();
        let (_,small)=resize(&data).unwrap();
        let img=::image::load_from_memory(&small).unwrap();
        assert_eq!((img.width(),img.height()),(320,480));
        assert!(small.len()<data.len());
        assert!(resize(b"invalid").is_none());
        let mut cache=Cache::default();
        let flight=cache.flight([0;32]);
        assert!(Arc::ptr_eq(&flight,&cache.flight([0;32])));
        let payload=("image/jpeg".into(),vec![1;1024*1024]);
        for i in 0..15{cache.put([i;32],&payload);}
        assert!(cache.bytes<=MAX_BYTES);
        assert!(cache.get(&[0;32]).is_none());
        assert!(cache.get(&[14;32]).is_some());
    }
}
