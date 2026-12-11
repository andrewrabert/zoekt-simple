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

impl<T: serde::Serialize> serde::Serialize for GoVec<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.0.is_empty() {
            serializer.serialize_none()
        } else {
            serializer.collect_seq(&self.0)
        }
    }
}

impl<'de, T: serde::Deserialize<'de>> serde::Deserialize<'de> for GoVec<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<GoVec<T>, D::Error> {
        let elements = <Option<Vec<T>> as serde::Deserialize>::deserialize(deserializer)?;
        Ok(GoVec(elements.unwrap_or_default()))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_empty() {
        let items: GoVec<u8> = GoVec::default();
        assert!(items.is_empty());
        assert_eq!(items, GoVec(Vec::new()));
    }

    #[test]
    fn derefs_to_the_inner_vec_for_reading_and_appending() {
        let mut items = GoVec::from(vec![1, 2]);
        items.push(3);
        assert_eq!(items.len(), 3);
        assert_eq!(items.0, vec![1, 2, 3]);
    }

    #[test]
    fn collects_and_iterates_in_order() {
        let items: GoVec<u32> = (1..=3).collect();
        assert_eq!(
            (&items).into_iter().copied().collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert_eq!(items.into_iter().collect::<Vec<_>>(), vec![1, 2, 3]);
    }
}
