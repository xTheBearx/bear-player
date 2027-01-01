//! Mux uncompressed 24-bit DIB pictures with interleaved 16-bit PCM.
use super::*;
use render::Reader;

struct Plan {
    width: u32,
    height: u32,
    stride: u32,
    fps: u32,
    frames: u32,
    rate: u32,
    samples: u32,
}

const SCALE: u32 = 1000;
type Done = ResultOf<()>;

fn words(numbers: &[u32]) -> Vec<u8> {
    numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
}

fn chunk(tag: &[u8; 4], contents: &[u8]) -> Vec<u8> {
    let size = (contents.len() as u32).to_le_bytes();
    [tag.as_slice(), &size, contents].concat()
}

fn stream(kind: &[u8; 8], fields: &[u32], format: &[u32]) -> Vec<u8> {
    let header = [kind.as_slice(), &words(fields)].concat();
    let stream = chunk(b"strh", &header);
    let data = chunk(b"strf", &words(format));
    chunk(b"LIST", &[b"strl".as_slice(), &stream, &data].concat())
}

impl Plan {
    fn new(reader: &Reader) -> ResultOf<Self> {
        let m = &reader.media;
        let duration = reader.clip.end - reader.clip.start;
        let fps = (m.source.fps * f64::from(SCALE)).round() as u32;
        let frames = (duration * f64::from(fps) / f64::from(SCALE)).ceil();
        if !(1.0..=120000.).contains(&frames) || fps > 1000 * SCALE {
            return Err(io::Error::other("Unsupported clip duration or rate"));
        }
        if m.source.w.min(m.source.h) == 0 || m.source.w.max(m.source.h) > 16888 {
            return Err(io::Error::other("Invalid video dimensions"));
        }
        let plan = Self {
            width: m.source.w as u32,
            height: m.source.h as u32,
            stride: (m.source.w as u32 * 3).next_multiple_of(4),
            fps,
            frames: frames as u32,
            rate: reader.rate,
            samples: reader.samples,
        };
        plan.check_size()?;
        Ok(plan)
    }

    fn check_size(&self) -> Done {
        let frame = u64::from(self.stride * self.height);
        let sound = u64::from(self.samples * 4);
        let total = (frame + 48) * u64::from(self.frames) + sound;
        if total + 4096 > LIMIT {
            return Err(io::Error::other(TOO_LARGE));
        }
        Ok(())
    }

    fn video(&self) -> Vec<u8> {
        let (w, h, len) = (self.width, self.height, self.stride * self.height);
        let fields = [
            0,
            0,
            0,
            SCALE,
            self.fps,
            0,
            self.frames,
            len,
            u32::MAX,
            0,
            0,
            w | h << 16,
        ];
        let format = [40, w, h, 1 | 24 << 16, 0, len, 0, 0, 0, 0];
        stream(b"vidsDIB ", &fields, &format)
    }

    fn audio(&self) -> Vec<u8> {
        if self.samples == 0 {
            return vec![];
        }
        let bytes = self.rate * 4;
        let n = self.samples;
        let fields = [0, 0, 0, 4, bytes, 0, n, bytes, u32::MAX, 4, 0, 0];
        let format = [1 | 2 << 16, self.rate, bytes, 4 | 16 << 16];
        stream(b"auds\0\0\0\0", &fields, &format)
    }

    fn header(&self) -> Vec<u8> {
        let streams = 1 + u32::from(self.samples > 0);
        let micros = 1_000_000 * SCALE / self.fps;
        let dimensions = [self.stride * self.height, self.width, self.height];
        let mut fields = vec![micros, 0, 0, 16, self.frames, 0, streams];
        fields.extend(dimensions);
        fields.extend([0; 4]);
        let mut hdrl = b"hdrl".to_vec();
        hdrl.extend(chunk(b"avih", &words(&fields)));
        hdrl.extend(self.video());
        hdrl.extend(self.audio());
        let list = chunk(b"LIST", &hdrl);
        let count = streams * self.frames;
        let video = self.stride * self.height * self.frames;
        let movi = 4 + video + self.samples * 4 + 8 * count;
        let size = 4 + list.len() as u32 + 8 + movi + 8 + 16 * count;
        let mut data = b"RIFF".to_vec();
        data.extend(size.to_le_bytes());
        data.extend(b"AVI ");
        data.extend(list);
        data.extend(b"LIST");
        data.extend(movi.to_le_bytes());
        data.extend(b"movi");
        data
    }

    fn picture(&self, output: &mut impl Write, media: &Playback) -> Done {
        let width = self.width as usize * 3;
        let length = width * self.height as usize;
        let frame = media.output.frames.first();
        let Some(rgb) = frame.filter(|v| v.len() == length) else {
            return Err(io::Error::other("Expected an RGB frame"));
        };
        let mut row = vec![0; self.stride as usize];
        for pixels in rgb.chunks_exact(width).rev() {
            row[..width].copy_from_slice(pixels);
            for bgr in row[..width].as_chunks_mut::<3>().0 {
                bgr.swap(0, 2);
            }
            output.write_all(&row)?;
        }
        Ok(())
    }
}

#[derive(Default)]
struct Index {
    bytes: u32,
    entries: Vec<u8>,
}

impl Index {
    fn begin(&mut self, out: &mut impl Write, id: &[u8; 4], n: u32) -> Done {
        self.entries.extend(id);
        self.entries.extend(words(&[16, 4 + self.bytes, n]));
        self.bytes += 8 + n;
        out.write_all(id)?;
        out.write_all(&n.to_le_bytes())
    }
}

pub(super) fn write(reader: &mut Reader, dest: &mut impl Write) -> Done {
    let plan = Plan::new(reader)?;
    dest.write_all(&plan.header())?;
    let mut index = Index::default();
    let mut sound = 0;
    for frame in 0..plan.frames {
        let elapsed = f64::from(frame * SCALE) / f64::from(plan.fps);
        reader.wait(reader.clip.start + elapsed)?;
        index.begin(dest, b"00db", plan.stride * plan.height)?;
        plan.picture(dest, &reader.media)?;
        if reader.samples != 0 {
            let scale = f64::from(SCALE) / f64::from(plan.fps);
            let t = f64::from(frame + 1) * scale;
            let end = (t * f64::from(reader.rate)).round() as u32;
            let last = frame + 1 == plan.frames;
            let limit = reader.samples;
            let until = if last { limit } else { end.min(limit) };
            index.begin(dest, b"01wb", (until - sound) * 4)?;
            reader.audio(dest, until)?;
            sound = until;
        }
    }
    dest.write_all(&chunk(b"idx1", &index.entries))
}
