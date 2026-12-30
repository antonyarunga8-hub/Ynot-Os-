//! Per-process handle tables. A handle is the only way for a program to name a
//! kernel object, so a program can use only what it was given or created.

use alloc::vec::Vec;

#[derive(Debug)]
pub struct HandleTable<T> {
    slots: Vec<Option<T>>,
    limit: usize,
}

impl<T> HandleTable<T> {
    pub const fn new(limit: usize) -> Self {
        Self {
            slots: Vec::new(),
            limit,
        }
    }

    /// Number of handles that can still be added.
    pub fn room(&self) -> usize {
        self.limit - self.slots.iter().flatten().count()
    }

    /// Gives the object back if the table is full.
    pub fn insert(&mut self, object: T) -> Result<u32, T> {
        let index = match self.slots.iter().position(Option::is_none) {
            Some(index) => index,
            None if self.slots.len() < self.limit => {
                self.slots.push(None);
                self.slots.len() - 1
            }
            None => return Err(object),
        };
        self.slots[index] = Some(object);
        Ok(index as u32)
    }

    pub fn get(&self, handle: u32) -> Option<&T> {
        self.slots.get(handle as usize)?.as_ref()
    }

    pub fn remove(&mut self, handle: u32) -> Option<T> {
        self.slots.get_mut(handle as usize)?.take()
    }

    /// Empties the table, so that the objects can be dropped elsewhere.
    pub fn take_all(&mut self) -> Vec<Option<T>> {
        core::mem::take(&mut self.slots)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_are_limited_reused_and_checked() {
        let mut table = HandleTable::new(2);
        assert_eq!(table.insert('a'), Ok(0));
        assert_eq!(table.insert('b'), Ok(1));
        assert_eq!((table.insert('c'), table.room()), (Err('c'), 0));
        assert_eq!(table.remove(0), Some('a'));
        assert_eq!((table.remove(0), table.get(0)), (None, None));
        assert_eq!(table.insert('c'), Ok(0));
        assert_eq!(table.get(0), Some(&'c'));
        assert_eq!(table.get(2), None);
        assert_eq!(table.get(u32::MAX), None);
        assert_eq!(table.take_all().len(), 2);
        assert_eq!(table.room(), 2);
    }
}
