//! The pixels of a picture: memory of their own, or some that another process sees as well.
use crate::apart::shared::Piece;
use std::fmt;
use std::mem::ManuallyDrop;
use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;
use std::sync::Arc;

/// Behaves like a slice. It knows its place directly, as nothing may come between drawing and pixels.
pub struct Px {
    at: NonNull<u32>,
    len: usize,
    /// That of the vector they were, unless they are shared.
    cap: usize,
    shared: Option<Arc<Piece>>,
}
// SAFETY: owns its pixels like a vector.
unsafe impl Send for Px {}
unsafe impl Sync for Px {}

impl Px {
    /// # Safety
    /// There is room for `len` pixels, and nobody else writes there while this exists.
    pub unsafe fn shared(p: Arc<Piece>, len: usize) -> Px {
        Px { at: NonNull::new(p.map.place()).unwrap(), len, cap: 0, shared: Some(p) }
    }
    pub fn piece(&self) -> Option<&Arc<Piece>> {
        self.shared.as_ref()
    }
    pub fn into_vec(self) -> Vec<u32> {
        if self.shared.is_some() {
            return self.to_vec();
        }
        let me = ManuallyDrop::new(self);
        // SAFETY: these are the parts of a vector, and `me` does not free them.
        unsafe { Vec::from_raw_parts(me.at.as_ptr(), me.len, me.cap) }
    }
}
impl From<Vec<u32>> for Px {
    fn from(v: Vec<u32>) -> Px {
        let mut v = ManuallyDrop::new(v);
        Px { at: NonNull::new(v.as_mut_ptr()).unwrap(), len: v.len(), cap: v.capacity(), shared: None }
    }
}
impl FromIterator<u32> for Px {
    fn from_iter<I: IntoIterator<Item = u32>>(i: I) -> Px {
        Vec::from_iter(i).into()
    }
}
impl Drop for Px {
    fn drop(&mut self) {
        if self.shared.is_none() {
            // SAFETY: the parts of a vector that nothing else frees.
            unsafe { drop(Vec::from_raw_parts(self.at.as_ptr(), self.len, self.cap)) };
        }
    }
}
impl Deref for Px {
    type Target = [u32];
    #[inline(always)]
    fn deref(&self) -> &[u32] {
        // SAFETY: valid for as long as this lives.
        unsafe { std::slice::from_raw_parts(self.at.as_ptr(), self.len) }
    }
}
impl DerefMut for Px {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [u32] {
        // SAFETY: the same, and borrowed only here.
        unsafe { std::slice::from_raw_parts_mut(self.at.as_ptr(), self.len) }
    }
}
impl<'a> IntoIterator for &'a Px {
    type Item = &'a u32;
    type IntoIter = std::slice::Iter<'a, u32>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<'a> IntoIterator for &'a mut Px {
    type Item = &'a mut u32;
    type IntoIter = std::slice::IterMut<'a, u32>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}
impl Clone for Px {
    fn clone(&self) -> Px {
        self.to_vec().into()
    }
}
impl Default for Px {
    fn default() -> Px {
        vec![].into()
    }
}
impl PartialEq for Px {
    fn eq(&self, o: &Px) -> bool {
        **self == **o
    }
}
impl fmt::Debug for Px {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Px({})", self.len)
    }
}
