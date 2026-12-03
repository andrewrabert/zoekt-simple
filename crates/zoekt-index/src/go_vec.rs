//! A vector whose emptiness stands for Go's nil slice.
//!
//! Go code that builds a slice by appending to nil distinguishes "no
//! elements" from "empty" only on the wire (JSON `null` versus `[]`). The
//! shard JSON edge reads that distinction from this wrapper: an empty
//! `GoVec` is written as Go's nil.

/// A `Vec` built the way Go builds a slice by appending to nil.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoVec<T>(pub Vec<T>);

impl<'a, T> IntoIterator for &'a GoVec<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<T> Default for GoVec<T> {
    fn default() -> GoVec<T> {
        GoVec(Vec::new())
    }
}

impl<T> std::ops::Deref for GoVec<T> {
    type Target = Vec<T>;

    fn deref(&self) -> &Vec<T> {
        &self.0
    }
}

impl<T> std::ops::DerefMut for GoVec<T> {
    fn deref_mut(&mut self) -> &mut Vec<T> {
        &mut self.0
    }
}

impl<T> From<Vec<T>> for GoVec<T> {
    fn from(items: Vec<T>) -> GoVec<T> {
        GoVec(items)
    }
}

impl<T> FromIterator<T> for GoVec<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> GoVec<T> {
        GoVec(iter.into_iter().collect())
    }
}

impl<T> IntoIterator for GoVec<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> std::vec::IntoIter<T> {
        self.0.into_iter()
    }
}
