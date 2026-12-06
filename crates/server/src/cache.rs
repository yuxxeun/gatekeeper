//! Cache jawaban upstream yang menghormati TTL.
//!
//! Kunci: nama (huruf kecil), tipe, dan kelas query. Saat dipakai ulang,
//! ID diganti dengan ID query baru dan semua TTL dikurangi umur entri,
//! jadi klien tidak pernah menerima TTL yang sudah kedaluwarsa.

use hickory_proto::op::{Message, Query, ResponseCode};
use hickory_proto::rr::{RData, Record};
use hickory_proto::serialize::binary::BinDecodable;
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Batas atas TTL yang disimpan, supaya perubahan DNS tetap cepat terasa.
const MAX_TTL: u32 = 3_600;
/// TTL untuk jawaban negatif tanpa SOA.
const NEGATIVE_TTL: u32 = 60;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key {
    name: String,
    qtype: u16,
    qclass: u16,
}

impl Key {
    pub fn of(query: &Query) -> Self {
        Key {
            name: query.name().to_ascii().to_ascii_lowercase(),
            qtype: query.query_type().into(),
            qclass: query.query_class().into(),
        }
    }
}

struct Slot {
    message: Message,
    stored: Instant,
    ttl: Duration,
}

pub struct Cache {
    capacity: usize,
    slots: Mutex<HashMap<Key, Slot>>,
}

impl Cache {
    pub fn new(capacity: usize) -> Self {
        Cache {
            capacity,
            slots: Mutex::default(),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn enabled(&self) -> bool {
        self.capacity > 0
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<Key, Slot>> {
        self.slots.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn clear(&self) {
        self.lock().clear();
    }

    /// Jawaban tersimpan untuk `key`, siap dikirim sebagai balasan `id`.
    pub fn get(&self, key: &Key, id: u16) -> Option<Vec<u8>> {
        self.get_at(key, id, Instant::now())
    }

    fn get_at(&self, key: &Key, id: u16, now: Instant) -> Option<Vec<u8>> {
        let mut slots = self.lock();
        let slot = slots.get(key)?;
        let age = now.saturating_duration_since(slot.stored);
        if age >= slot.ttl {
            slots.remove(key);
            return None;
        }
        let elapsed = age.as_secs() as u32;
        let mut msg = slot.message.clone();
        drop(slots);

        msg.set_id(id);
        let age = |records: &mut Vec<Record>| {
            for r in records {
                let ttl = r.ttl().saturating_sub(elapsed);
                r.set_ttl(ttl);
            }
        };
        age(msg.answers_mut());
        age(msg.name_servers_mut());
        age(msg.additionals_mut());
        msg.to_vec().ok()
    }

    /// Simpan jawaban upstream kalau layak di-cache.
    pub fn put(&self, key: Key, reply: &[u8]) {
        self.put_at(key, reply, Instant::now());
    }

    fn put_at(&self, key: Key, reply: &[u8], now: Instant) {
        if !self.enabled() {
            return;
        }
        let Ok(message) = Message::from_bytes(reply) else {
            return;
        };
        let Some(ttl) = cacheable_ttl(&message) else {
            return;
        };

        let mut slots = self.lock();
        if slots.len() >= self.capacity && !slots.contains_key(&key) {
            slots.retain(|_, s| now.saturating_duration_since(s.stored) < s.ttl);
            if slots.len() >= self.capacity {
                // Masih penuh: buang entri yang paling cepat kedaluwarsa.
                let victim = slots
                    .iter()
                    .min_by_key(|(_, s)| s.stored + s.ttl)
                    .map(|(k, _)| k.clone());
                if let Some(k) = victim {
                    slots.remove(&k);
                }
            }
        }
        slots.insert(
            key,
            Slot {
                message,
                stored: now,
                ttl: Duration::from_secs(ttl.into()),
            },
        );
    }
}

/// TTL efektif sebuah jawaban, atau `None` kalau tidak boleh di-cache.
fn cacheable_ttl(msg: &Message) -> Option<u32> {
    if msg.truncated() {
        return None;
    }
    let ttl = match msg.response_code() {
        ResponseCode::NoError if !msg.answers().is_empty() => {
            msg.answers().iter().map(Record::ttl).min()?
        }
        ResponseCode::NoError | ResponseCode::NXDomain => negative_ttl(msg),
        _ => return None,
    };
    (ttl > 0).then_some(ttl.min(MAX_TTL))
}

/// RFC 2308: jawaban negatif berlaku min(TTL SOA, SOA.minimum).
fn negative_ttl(msg: &Message) -> u32 {
    msg.name_servers()
        .iter()
        .find_map(|r| match r.data() {
            Some(RData::SOA(soa)) => Some(r.ttl().min(soa.minimum())),
            _ => None,
        })
        .unwrap_or(NEGATIVE_TTL)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hickory_proto::op::MessageType;
    use hickory_proto::rr::rdata::SOA;
    use hickory_proto::rr::{Name, RecordType};
    use std::net::Ipv4Addr;
    use std::str::FromStr;

    fn query(name: &str) -> Query {
        Query::query(Name::from_str(name).unwrap(), RecordType::A)
    }

    fn answer(name: &str, ttl: u32, code: ResponseCode) -> Vec<u8> {
        let mut m = Message::new();
        m.set_id(1)
            .set_message_type(MessageType::Response)
            .set_response_code(code);
        m.add_query(query(name));
        if code == ResponseCode::NoError && ttl > 0 {
            m.add_answer(Record::from_rdata(
                Name::from_str(name).unwrap(),
                ttl,
                RData::A(Ipv4Addr::new(10, 0, 0, 1).into()),
            ));
        }
        m.to_vec().unwrap()
    }

    fn ttl_of(bytes: &[u8]) -> u32 {
        Message::from_bytes(bytes).unwrap().answers()[0].ttl()
    }

    #[test]
    fn hit_rewrites_id_and_ttl() {
        let cache = Cache::new(10);
        let key = Key::of(&query("Example.COM."));
        let t0 = Instant::now();
        cache.put_at(
            key.clone(),
            &answer("example.com.", 300, ResponseCode::NoError),
            t0,
        );

        let hit = cache
            .get_at(&key, 4242, t0 + Duration::from_secs(100))
            .unwrap();
        let msg = Message::from_bytes(&hit).unwrap();
        assert_eq!(msg.id(), 4242);
        assert_eq!(ttl_of(&hit), 200);
    }

    #[test]
    fn keys_ignore_case() {
        assert_eq!(
            Key::of(&query("ADS.Example.com.")),
            Key::of(&query("ads.example.com."))
        );
    }

    #[test]
    fn expires() {
        let cache = Cache::new(10);
        let key = Key::of(&query("a.test."));
        let t0 = Instant::now();
        cache.put_at(
            key.clone(),
            &answer("a.test.", 5, ResponseCode::NoError),
            t0,
        );
        assert!(cache.get_at(&key, 1, t0 + Duration::from_secs(4)).is_some());
        assert!(cache.get_at(&key, 1, t0 + Duration::from_secs(5)).is_none());
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn clamps_long_ttl() {
        let m = Message::from_bytes(&answer("a.test.", 86_400, ResponseCode::NoError)).unwrap();
        assert_eq!(cacheable_ttl(&m), Some(MAX_TTL));
    }

    #[test]
    fn negative_answers_use_soa() {
        let mut m = Message::new();
        m.set_response_code(ResponseCode::NXDomain);
        let zone = Name::from_str("test.").unwrap();
        let soa = SOA::new(zone.clone(), zone.clone(), 1, 3600, 600, 86400, 30);
        m.add_name_server(Record::from_rdata(zone, 900, RData::SOA(soa)));
        assert_eq!(cacheable_ttl(&m), Some(30));

        let mut bare = Message::new();
        bare.set_response_code(ResponseCode::NXDomain);
        assert_eq!(cacheable_ttl(&bare), Some(NEGATIVE_TTL));
    }

    #[test]
    fn refuses_errors_truncation_and_zero_ttl() {
        let mut m = Message::new();
        m.set_response_code(ResponseCode::ServFail);
        assert_eq!(cacheable_ttl(&m), None);

        let mut t = Message::from_bytes(&answer("a.test.", 60, ResponseCode::NoError)).unwrap();
        t.set_truncated(true);
        assert_eq!(cacheable_ttl(&t), None);

        let z = Message::from_bytes(&answer("a.test.", 0, ResponseCode::NoError)).unwrap();
        assert_eq!(
            cacheable_ttl(&z),
            Some(NEGATIVE_TTL),
            "NOERROR tanpa jawaban = NODATA"
        );
    }

    #[test]
    fn evicts_when_full() {
        let cache = Cache::new(2);
        let t0 = Instant::now();
        for (i, name) in ["a.test.", "b.test.", "c.test."].iter().enumerate() {
            let ttl = 100 + i as u32;
            cache.put_at(
                Key::of(&query(name)),
                &answer(name, ttl, ResponseCode::NoError),
                t0,
            );
        }
        assert_eq!(cache.len(), 2);
        assert!(cache.get_at(&Key::of(&query("a.test.")), 1, t0).is_none());
        assert!(cache.get_at(&Key::of(&query("c.test.")), 1, t0).is_some());
    }

    #[test]
    fn disabled_cache_stores_nothing() {
        let cache = Cache::new(0);
        let key = Key::of(&query("a.test."));
        cache.put(key.clone(), &answer("a.test.", 60, ResponseCode::NoError));
        assert!(cache.get(&key, 1).is_none());
    }
}
