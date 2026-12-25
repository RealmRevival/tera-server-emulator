// SPDX-License-Identifier: AGPL-3.0-only
//! Lists that are kept once however often the catalog names them. Most skills repeat the areas
//! and animations of other skills, so separate lists would take several times the memory.

use std::{
    any::{Any, TypeId},
    cell::RefCell,
    collections::HashMap,
    fmt,
    hash::{BuildHasher, Hasher, RandomState},
    io,
    ops::{Deref, DerefMut},
    sync::Arc,
};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A list without spare room that its clones share. Changing one of them leaves the others alone.
pub struct SharedList<T>(Arc<[T]>);

impl<T> Clone for SharedList<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Default for SharedList<T> {
    fn default() -> Self {
        Self(Arc::from([]))
    }
}

impl<T: fmt::Debug> fmt::Debug for SharedList<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<T: PartialEq> PartialEq for SharedList<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<T> Deref for SharedList<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<T: Clone> DerefMut for SharedList<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        Arc::make_mut(&mut self.0)
    }
}

impl<T> From<Vec<T>> for SharedList<T> {
    fn from(list: Vec<T>) -> Self {
        Self(list.into())
    }
}

impl<T> FromIterator<T> for SharedList<T> {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        Self(items.into_iter().collect())
    }
}

impl<'a, T> IntoIterator for &'a SharedList<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'a, T: Clone> IntoIterator for &'a mut SharedList<T> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl<T: Serialize> Serialize for SharedList<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de, T> Deserialize<'de> for SharedList<T>
where
    T: Deserialize<'de> + Serialize + PartialEq + 'static,
{
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::deserialize(deserializer).map(known_or_new)
    }
}

/// The lists of one type by the hash of their content.
type Known<T> = HashMap<u64, Vec<SharedList<T>>>;

#[derive(Default)]
struct Lists {
    hasher: RandomState,
    by_type: HashMap<TypeId, Box<dyn Any>>,
}

thread_local! {
    static LISTS: RefCell<Option<Lists>> = const { RefCell::new(None) };
}

/// While `read` runs, equal lists that this thread reads become one.
pub(crate) fn sharing<R>(read: impl FnOnce() -> R) -> R {
    struct Restore(Option<Lists>);
    impl Drop for Restore {
        fn drop(&mut self) {
            LISTS.replace(self.0.take());
        }
    }
    let _restore = Restore(LISTS.replace(Some(Lists::default())));
    read()
}

struct HashWriter<H>(H);

impl<H: Hasher> io::Write for HashWriter<H> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn known_or_new<T: Serialize + PartialEq + 'static>(list: Vec<T>) -> SharedList<T> {
    LISTS.with_borrow_mut(|lists| {
        let Some(lists) = lists else {
            return list.into();
        };
        // Numbers with a fraction have no hash of their own; their encoding has.
        let mut content = HashWriter(lists.hasher.build_hasher());
        if rmp_serde::encode::write(&mut content, &list).is_err() {
            return list.into();
        }
        let known = lists
            .by_type
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(Known::<T>::new()))
            .downcast_mut::<Known<T>>()
            .expect("the lists are kept by their type");
        let same = known.entry(content.0.finish()).or_default();
        if let Some(found) = same.iter().find(|known| known[..] == list[..]) {
            return found.clone();
        }
        let list = SharedList::from(list);
        same.push(list.clone());
        list
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_lists_are_kept_once_and_change_alone() {
        let read = || serde_json::from_str::<Vec<SharedList<f32>>>("[[1.5,2],[1.5,2],[3]]");
        let lists = sharing(read).unwrap();
        assert!(Arc::ptr_eq(&lists[0].0, &lists[1].0));
        assert_eq!(lists[2][..], [3.0]);
        let mut changed = lists[1].clone();
        changed[0] = 9.0;
        assert_eq!((lists[0][0], changed[0]), (1.5, 9.0));
        // Nothing is kept beyond the time it is asked for.
        let lists = read().unwrap();
        assert!(!Arc::ptr_eq(&lists[0].0, &lists[1].0));
    }
}
