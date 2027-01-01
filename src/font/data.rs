//! Read checked font table records and variable-width Compact Font Format indices.
use std::collections::HashMap;

struct Table {
    at: usize,
    len: usize,
}

pub(super) struct Directory {
    data: Vec<u8>,
    tables: HashMap<[u8; 4], Table>,
}

impl Directory {
    pub(super) fn new(data: Vec<u8>) -> Option<Self> {
        let tables = directory(&data)?;
        Some(Self { data, tables })
    }
    pub(super) fn table(&self, name: &[u8; 4]) -> Option<&[u8]> {
        let t = self.tables.get(name)?;
        part(&self.data, t.at, t.len)
    }
}

fn directory(data: &[u8]) -> Option<HashMap<[u8; 4], Table>> {
    // A collection starts with the places of its fonts.
    let start = if data.starts_with(b"ttcf") {
        long(data, 12)?
    } else {
        0
    };
    let head = data.get(start..)?;
    if !head.starts_with(&[0, 1, 0, 0]) && !head.starts_with(b"OTTO") && !head.starts_with(b"true")
    {
        return None;
    }
    let mut tables = HashMap::new();
    for i in 0..short(head, 4)? {
        let row = part(head, 12 + 16 * i, 16)?;
        let (at, len) = (long(row, 8)?, long(row, 12)?);
        if part(data, at, len).is_some() {
            tables.insert(row[..4].try_into().ok()?, Table { at, len });
        }
    }
    Some(tables)
}

pub(super) fn short(b: &[u8], at: usize) -> Option<usize> {
    let v = b.get(at..at.checked_add(2)?)?;
    Some(u16::from_be_bytes(v.try_into().ok()?) as usize)
}
pub(super) fn signed(b: &[u8], at: usize) -> Option<f32> {
    Some(short(b, at)? as u16 as i16 as f32)
}
pub(super) fn long(b: &[u8], at: usize) -> Option<usize> {
    let v = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes(v.try_into().ok()?) as usize)
}
pub(super) fn part(b: &[u8], at: usize, len: usize) -> Option<&[u8]> {
    b.get(at..at.checked_add(len)?)
}

/// An entry of a list, and how many there are.
pub(super) fn entry(b: &[u8], at: usize, i: usize) -> Option<&[u8]> {
    let count = short(b, at)?;
    let size = *b.get(at + 2)? as usize;
    if i >= count || !(1..=4).contains(&size) {
        return None;
    }
    let offset = |k: usize| {
        let v = part(b, at + 3 + k * size, size)?;
        Some(v.iter().fold(0usize, |v, &x| v << 8 | x as usize))
    };
    let base = at + 2 + (count + 1) * size;
    b.get(base.checked_add(offset(i)?)?..base.checked_add(offset(i + 1)?)?)
}
