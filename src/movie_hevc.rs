// H.265 byte streams without a container. Pictures are found by scanning
// start codes; their order comes from the picture order counts.
use super::*;
impl Movie {
    /// Look for parameter sets that only H.265 has near the start.
    pub(crate) fn is_hevc(b: &[u8]) -> bool {
        b.windows(5)
            .take(1 << 16)
            .any(|x| x[0..3] == [0, 0, 1] && matches!(x[3], 64 | 66 | 68) && x[4] == 1)
    }
    pub(super) fn hevc_stream<R: Read + Seek>(file: &mut R, starts: &[(u64, u64)]) -> Option<Self> {
        let mut movie = Self::default();
        let mut scan = hevc::Decoder::default();
        // A picture's packet begins at its first parameter set or message.
        let mut open: Option<u64> = None;
        let mut latest = std::collections::HashMap::new();
        let mut order: Vec<(usize, i32)> = vec![];
        let mut group = 0;
        let mut last: Option<bool> = None;
        for pair in starts.windows(2) {
            crate::index::active()?;
            let start = pair[0].1;
            let end = pair[1].0;
            let size = (end - start) as usize;
            if size < 2 {
                continue;
            }
            let head = read(file, (start, size.min(64)))?;
            let ty = head[0] >> 1 & 63;
            let base = head[0] & 1 == 0 && head[1] >> 3 == 0;
            let extend = |movie: &mut Self, last: Option<bool>| -> Option<()> {
                let packet = match last {
                    Some(true) => movie.video.last_mut(),
                    Some(false) => movie.hidden.last_mut().map(|v| &mut v.1),
                    None => None,
                }?;
                packet.1 = usize::try_from(end - packet.0).ok()?;
                Some(())
            };
            if !base {
                continue;
            }
            match ty {
                32..=34 => {
                    let data = read(file, (start, size.min(1 << 16)))?;
                    scan.scan(&data);
                    open.get_or_insert(pair[0].0);
                    // Remember changes, so that a jump can restore them.
                    let id = (ty, data.get(2..6).map(<[u8]>::to_vec));
                    if latest.get(&id) != Some(&data) {
                        latest.insert(id, data);
                        movie
                            .parameters
                            .push((movie.video.len(), (start, size.min(1 << 16))))
                    }
                }
                35 | 39 | 41..=44 | 48..=55 => {
                    open.get_or_insert(pair[0].0);
                }
                36 | 37 => {
                    scan.scan(&head);
                    extend(&mut movie, last);
                }
                0..=9 | 16..=21 => {
                    let Some(p) = scan.scan(&head) else {
                        extend(&mut movie, last);
                        continue;
                    };
                    if !p.start {
                        extend(&mut movie, last);
                        continue;
                    }
                    let from = open.take().unwrap_or(pair[0].0);
                    let packet = (from, usize::try_from(end - from).ok()?);
                    if p.fresh {
                        group += 1
                    }
                    if p.hidden {
                        movie.hidden.push((movie.video.len(), packet));
                        last = Some(false);
                        continue;
                    }
                    if p.key {
                        movie.keys.push(movie.video.len())
                    }
                    last = Some(true);
                    order.push((group, p.poc));
                    movie.video.push(packet)
                }
                _ => {
                    extend(&mut movie, last);
                }
            }
        }
        if movie.video.is_empty() {
            return None;
        }
        // Playback may begin before the first random access point.
        if movie.keys.first() != Some(&0) {
            movie.keys.insert(0, 0)
        }
        let mut ranks: Vec<usize> = (0..order.len()).collect();
        ranks.sort_by_key(|&i| order[i]);
        movie.display = vec![0; order.len()];
        for (rank, i) in ranks.into_iter().enumerate() {
            movie.display[i] = rank
        }
        movie.hevc = Some(Default::default());
        Some(movie)
    }
    /// Restore the parameter sets in force at a packet before decoding it.
    pub(super) fn hevc_restart<R: Read + Seek>(
        &mut self,
        r: &mut R,
        m: &mut Media,
        at: usize,
    ) -> Option<()> {
        let Some(dec) = &mut self.hevc else {
            return Some(());
        };
        dec.reset();
        for &(n, packet) in &self.parameters {
            if n > at {
                break;
            }
            dec.nal(m, &read(r, packet)?);
        }
        if self.size != 0 {
            dec.config(m, &self.config)?;
        }
        Some(())
    }
}
