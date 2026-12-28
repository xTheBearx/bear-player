// ISO 14496-12 movie fragments. Store only per-sample offsets, times and
// random-access boundaries. Separate DASH representations may restart IDs.
use super::*;
#[derive(Default)]
struct Description {
    video: bool,
    scale: usize,
    duration: usize,
    size: usize,
    flags: usize,
    clock: u64,
}
fn word(data: &[u8], cursor: &mut usize) -> Option<usize> {
    let value = be(data, *cursor)?;
    *cursor += 4;
    Some(value)
}
fn long(data: &[u8], cursor: &mut usize) -> Option<u64> {
    Some((word(data, cursor)? as u64) << 32 | word(data, cursor)? as u64)
}
impl Movie {
    pub(super) fn fragments<R: Read + Seek>(
        m: &mut Media,
        r: &mut R,
        selected: usize,
    ) -> Option<Self> {
        let end = r.seek(SeekFrom::End(0)).ok()?;
        let mut pos = 0u64;
        let mut movie = Self::default();
        let mut tracks = std::collections::HashMap::new();
        let mut pts = vec![];
        let mut tail = 0.;
        while pos < end {
            index::active()?;
            let header = read(r, (pos, 8))?;
            let mut size = be(&header, 0)? as u64;
            let mut head = 8;
            if size == 1 {
                size = u64::from_be_bytes(read(r, (pos + 8, 8))?.try_into().ok()?);
                head = 16
            }
            if size == 0 {
                size = end - pos
            }
            if size < head || size > end - pos {
                return None;
            }
            match &header[4..] {
                b"moov" => {
                    let init = read(r, (pos + head, (size - head) as usize))?;
                    let ext = atom(&init, b"mvex")?;
                    tracks.clear();
                    for (_, tr) in atoms(&init).filter(|v| v.0 == b"trak") {
                        let tk = atom(tr, b"tkhd")?;
                        let id = be(tk, if tk[0] == 1 { 20 } else { 12 })?;
                        let mdia = atom(tr, b"mdia")?;
                        let mdhd = atom(mdia, b"mdhd")?;
                        let scale = be(mdhd, if mdhd[0] == 1 { 20 } else { 12 })?;
                        if scale == 0 {
                            return None;
                        }
                        let stbl = atom(atom(mdia, b"minf")?, b"stbl")?;
                        let (codec, s) = atoms(atom(stbl, b"stsd")?.get(8..)?).next()?;
                        let video = match codec {
                            b"avc1" | b"avc3" | b"hvc1" | b"hev1" => {
                                if !movie.video.is_empty() {
                                    return None;
                                }
                                let dims = be(s, 24)?;
                                m.dimensions(dims >> 16, dims & 65535, 25.)?;
                                let hevc = matches!(codec, b"hvc1" | b"hev1");
                                movie.config =
                                    atom(s.get(78..)?, if hevc { b"hvcC" } else { b"avcC" })?
                                        .to_vec();
                                movie.configure(m, hevc)?;
                                true
                            }
                            b"mp4a" => {
                                movie.tracks += 1;
                                if movie.tracks != selected + 1 {
                                    continue;
                                }
                                let es = descriptor(atom(s.get(28..)?, b"esds")?.get(4..)?, 3)?;
                                let dec = descriptor(es.get(3..)?, 4)?;
                                if !matches!(dec.first()?, 64 | 103) {
                                    return None;
                                }
                                (movie.index, movie.channels) =
                                    aac::config(descriptor(dec.get(13..)?, 5)?)?;
                                m.rate = aac::RATES[movie.index] as u32;
                                movie.timescale = scale;
                                if let Some(edit) = atom(tr, b"edts").and_then(|e| atom(e, b"elst"))
                                {
                                    if be(edit, 4)? == 1 && edit[0] == 0 {
                                        let v = be(edit, 12)?;
                                        if v < scale * 10 {
                                            movie.trim = v
                                        }
                                    }
                                }
                                false
                            }
                            _ => continue,
                        };
                        let defaults = atoms(ext)
                            .find(|(k, d)| *k == b"trex" && be(d, 4) == Some(id))?
                            .1;
                        tracks.insert(
                            id,
                            Description {
                                video,
                                scale,
                                duration: be(defaults, 12)?,
                                size: be(defaults, 16)?,
                                flags: be(defaults, 20)?,
                                clock: 0,
                            },
                        );
                    }
                }
                b"moof" => {
                    let data = read(r, (pos + head, (size - head) as usize))?;
                    let mut implicit = pos;
                    for (_, traf) in atoms(&data).filter(|v| v.0 == b"traf") {
                        let tf = atom(traf, b"tfhd")?;
                        let flags = be(tf, 0)? & 0xffffff;
                        let Some(t) = tracks.get_mut(&be(tf, 4)?) else {
                            continue;
                        };
                        let mut i = 8;
                        let base = if flags & 1 != 0 {
                            long(tf, &mut i)?
                        } else if flags & 0x20000 != 0 {
                            pos
                        } else {
                            implicit
                        };
                        if flags & 2 != 0 {
                            i += 4
                        }
                        let duration = if flags & 8 != 0 {
                            word(tf, &mut i)?
                        } else {
                            t.duration
                        };
                        let bytes = if flags & 16 != 0 {
                            word(tf, &mut i)?
                        } else {
                            t.size
                        };
                        let default_flags = if flags & 32 != 0 {
                            word(tf, &mut i)?
                        } else {
                            t.flags
                        };
                        if let Some(dt) = atom(traf, b"tfdt") {
                            t.clock = if *dt.first()? == 1 {
                                long(dt, &mut 4)?
                            } else {
                                be(dt, 4)? as u64
                            }
                        }
                        let mut offset = base;
                        for (_, run) in atoms(traf).filter(|v| v.0 == b"trun") {
                            let flags = be(run, 0)? & 0xffffff;
                            let count = be(run, 4)?;
                            if count + movie.video.len() + movie.audio.len() > 4_000_000 {
                                return None;
                            }
                            let mut k = 8;
                            if flags & 1 != 0 {
                                offset = base.checked_add_signed(word(run, &mut k)? as i32 as i64)?
                            }
                            let first = if flags & 4 != 0 {
                                word(run, &mut k)?
                            } else {
                                default_flags
                            };
                            for j in 0..count {
                                let d = if flags & 256 != 0 {
                                    word(run, &mut k)?
                                } else {
                                    duration
                                };
                                let n = if flags & 512 != 0 {
                                    word(run, &mut k)?
                                } else {
                                    bytes
                                };
                                let f = if flags & 1024 != 0 {
                                    word(run, &mut k)?
                                } else if j == 0 {
                                    first
                                } else {
                                    default_flags
                                };
                                let cts = if flags & 2048 != 0 {
                                    let v = word(run, &mut k)?;
                                    if run[0] == 1 {
                                        v as i32 as f64
                                    } else {
                                        v as f64
                                    }
                                } else {
                                    0.
                                };
                                if n == 0
                                    || n > 64 << 20
                                    || d == 0
                                    || offset.checked_add(n as u64)? > end
                                {
                                    return None;
                                }
                                if t.video {
                                    if f & 0x10000 == 0 {
                                        movie.keys.push(movie.video.len())
                                    }
                                    movie.video.push((offset, n));
                                    pts.push((t.clock as f64 + cts) / t.scale as f64);
                                    tail = d as f64 / t.scale as f64;
                                } else {
                                    movie.audio.push((offset, n));
                                    movie.samples = movie.samples.checked_add(d)?;
                                }
                                offset += n as u64;
                                t.clock = t.clock.checked_add(d as u64)?;
                            }
                        }
                        implicit = offset;
                    }
                }
                _ => (),
            }
            pos += size;
        }
        if !pts.is_empty() {
            if movie.keys.first() != Some(&0) {
                return None;
            }
            (m.timeline, movie.display) = Timeline::ordered(pts, tail)?;
            m.fps = movie.video.len() as f64 / m.timeline.duration(movie.video.len(), m.fps);
            if !(0.001..=1000.).contains(&m.fps) {
                return None;
            }
        }
        (!movie.audio.is_empty() || !movie.video.is_empty()).then_some(movie)
    }
}
