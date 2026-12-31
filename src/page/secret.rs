//! Answers that a page may pass on but not read: those of other sites that have not agreed. Scripts only have a number for
//! each, also when they put it into a cache (`js/cache.js`), which is why none of its bytes are ever where a script could be.
use super::bind;
use super::host::Host;
use super::js::prims;
use crate::apart::wire::Wire;
use crate::net::Response;
use rquickjs::{qjs, Ctx, Object, Result};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Those that the scripts of a document have, by their numbers.
#[derive(Default)]
pub struct Secrets {
    all: RefCell<HashMap<u32, Arc<Response>>>,
    last: Cell<u32>,
}
impl Secrets {
    /// Never 0, which stands for none.
    pub fn keep(&self, r: Arc<Response>) -> u32 {
        let mut l = self.all.borrow_mut();
        let mut n = self.last.get();
        loop {
            n = n.wrapping_add(1).max(1);
            if !l.contains_key(&n) {
                break;
            }
        }
        self.last.set(n);
        l.insert(n, r);
        n
    }
    pub fn get(&self, no: u32) -> Option<Arc<Response>> {
        self.all.borrow().get(&no).cloned()
    }
}

/// One as bytes for the disk, and back. They always have one of a few lengths: a page could find out how long they are by
/// filling the disk until there is no room for them.
pub fn pack(r: &Response) -> Vec<u8> {
    let mut o = vec![];
    r.put(&mut o);
    (r.body.len() as u64).put(&mut o);
    o.extend_from_slice(&r.body);
    o.resize(o.len().next_power_of_two().max(64 << 10), 0);
    o
}
pub fn unpack(mut b: &[u8]) -> Option<Response> {
    let r = Response::get(&mut b)?;
    let n = usize::try_from(u64::get(&mut b)?).ok()?;
    Some(Response { body: Arc::new(b.get(..n)?.to_vec()), ..r })
}

pub fn install<'js>(cx: &Ctx<'js>, h: &Rc<Host>, o: &Object<'js>) -> Result<()> {
    prims! { o, cx, h;
        secretDrop |no: u32| drop(h.secrets.all.borrow_mut().remove(&no));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::url::Url;

    #[test]
    fn secrets_come_back_whole() {
        let r = Response { url: Url::parse("https://b.test/x").unwrap(), status: 203, status_text: "Fine".into(), headers: vec![("a".into(), "b".into())], body: Arc::new(vec![0, 1, 2]), redirected: true, times: Default::default() };
        let b = pack(&r);
        assert_eq!(format!("{:?}", unpack(&b).unwrap()), format!("{r:?}"));
        assert!(b.len() == 64 << 10 && unpack(&b[..8]).is_none());
        let l = Secrets::default();
        let (x, y) = (l.keep(Arc::new(r.clone())), l.keep(Arc::new(r)));
        assert!(x != 0 && x != y && l.get(x).is_some() && l.get(77).is_none());
        l.last.set(u32::MAX);
        assert_eq!(l.keep(l.get(x).unwrap()), 3);
    }
}
