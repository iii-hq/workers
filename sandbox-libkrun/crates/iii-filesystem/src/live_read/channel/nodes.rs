//! One table per connected grant. Keeping the pin alive prevents (dev,ino)
//! reuse. Neither the pin nor either component of its identity is serialized.
use crate::live_read::{
    DirectReader, MAX_ENTRIES, NamespaceAuthority, View, eligible_name, hidden, id,
};
use std::{collections::HashMap, ffi::CString, fs::File, io};

#[derive(Default)]
pub(super) struct Nodes {
    by_name: HashMap<Vec<u8>, (u64, File)>,
    last: u64,
}

impl Nodes {
    fn intern(&mut self, view: &View<'_>, name: &[u8], pin: File) -> io::Result<(u64, u64)> {
        let meta = pin.metadata()?;
        if let Some((node, old)) = self.by_name.get(name) {
            if id(&old.metadata()?) == id(&meta) {
                return Ok((*node, meta.len()));
            }
        } else if self.by_name.len() == MAX_ENTRIES {
            // Only forget absent/replaced names, never evict a live generation
            // merely because a different child was looked up frequently.
            let mut stale = None;
            for (name, (_, old)) in &self.by_name {
                let c = CString::new(name.as_slice()).map_err(|_| hidden())?;
                match view.inspect(&c) {
                    Ok(current) if id(&current.metadata()?) == id(&old.metadata()?) => continue,
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                    _ => {
                        stale = Some(name.clone());
                        break;
                    }
                }
            }
            self.by_name
                .remove(&stale.ok_or(io::ErrorKind::OutOfMemory)?);
        }
        let node = self
            .last
            .max(1)
            .checked_add(1)
            .ok_or(io::ErrorKind::Other)?;
        self.last = node;
        self.by_name.insert(name.to_owned(), (node, pin));
        Ok((node, meta.len()))
    }

    pub(super) fn lookup<A: NamespaceAuthority>(
        &mut self,
        reader: &DirectReader<A>,
        name: &[u8],
    ) -> io::Result<(u64, u64)> {
        if !eligible_name(name) {
            return Err(hidden());
        }
        let c = CString::new(name).map_err(|_| hidden())?;
        reader.with_view(|v| self.intern(v, name, v.inspect(&c)?))
    }

    pub(super) fn list<A: NamespaceAuthority>(
        &mut self,
        reader: &DirectReader<A>,
    ) -> io::Result<Vec<(u64, Vec<u8>)>> {
        reader.with_view(|v| {
            let mut entries = Vec::new();
            v.visit(|name, pin| {
                entries.push((self.intern(v, name, pin)?.0, name.to_owned()));
                Ok(())
            })?;
            // Stable monotonic cookies even across removals and insertions.
            entries.sort_unstable_by_key(|e| e.0);
            Ok(entries)
        })
    }

    fn get(&self, node: u64) -> io::Result<(&[u8], &File)> {
        self.by_name
            .iter()
            .find(|(_, (n, _))| *n == node)
            .map(|(name, (_, pin))| (name.as_slice(), pin))
            .ok_or_else(hidden)
    }

    pub(super) fn size<A: NamespaceAuthority>(
        &self,
        reader: &DirectReader<A>,
        node: u64,
    ) -> io::Result<u64> {
        reader.with_view(|v| {
            if node == 1 {
                return Ok(0);
            }
            let (name, pin) = self.get(node)?;
            let c = CString::new(name).map_err(|_| hidden())?;
            let meta = v.inspect(&c)?.metadata()?;
            if id(&pin.metadata()?) != id(&meta) {
                return Err(hidden());
            }
            Ok(meta.len())
        })
    }

    pub(super) fn bytes<A: NamespaceAuthority>(
        &self,
        reader: &DirectReader<A>,
        node: u64,
        offset: u64,
        count: u32,
    ) -> io::Result<Vec<u8>> {
        let (name, pin) = self.get(node)?;
        let data = reader.read_checked(name, Some(pin))?;
        let start = offset.min(data.len() as u64) as usize;
        Ok(data[start..][..(count as usize).min(data.len() - start)].to_vec())
    }
}
