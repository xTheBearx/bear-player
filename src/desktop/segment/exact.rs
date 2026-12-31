//! Copy complete sample frames in PCM WAV or intact Y4M pictures.
use super::*;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};

type Format = ResultOf<Option<&'static str>>;

pub(super) fn copy(clip: &Clip, dest: &mut File) -> Format {
    let ext = extension(&clip.path);
    if !matches!(ext.as_str(), "wav" | "wave" | "y4m") {
        return Ok(None);
    }
    let input = crate::antivirus::checked_file(&clip.path, &clip.cancel);
    let mut file = input.map_err(io::Error::other)?;
    if ext == "y4m" {
        return y4m(clip, &mut file, dest);
    }
    wave(clip, file, dest)
}

fn wave(clip: &Clip, mut file: File, dest: &mut File) -> Format {
    let mut header = [0; 44];
    file.read_exact(&mut header)?;
    let Some((rate, align)) = pcm(&header) else {
        return Ok(None);
    };
    let first = (clip.start * rate).round() as u64;
    let after = (clip.end * rate).round() as u64;
    let count = after.saturating_sub(first).saturating_mul(align);
    let bytes = u32::from_le_bytes(header[40..44].try_into().unwrap());
    if count == 0 || count > LIMIT - 45 || after > u64::from(bytes) / align {
        return Err(io::Error::other("Invalid or oversized WAV clip"));
    }
    wave_size(&mut header, count as u32);
    dest.write_all(&header)?;
    file.seek(SeekFrom::Start(44 + first * align))?;
    transfer(clip, &mut file, dest, count)?;
    if count % 2 != 0 {
        dest.write_all(&[0])?;
    }
    Ok(Some("wav"))
}

fn pcm(h: &[u8; 44]) -> Option<(f64, u64)> {
    let value = |i| u16::from_le_bytes([h[i], h[i + 1]]);
    let channels = value(22);
    let align = value(32);
    let bits = value(34);
    let rate = u32::from_le_bytes(h[24..28].try_into().ok()?);
    let wave = &h[8..20] == b"WAVEfmt \x10\0\0\0";
    let plain = &h[..4] == b"RIFF" && wave && &h[36..40] == b"data";
    let layout = matches!(value(20), 1 | 3)
        && matches!(bits, 8 | 16 | 24 | 32 | 64)
        && (1..=32).contains(&channels)
        && channels * (bits / 8) == align;
    (plain && layout && rate != 0).then_some((rate as f64, align as u64))
}

pub(super) fn wave_size(header: &mut [u8; 44], count: u32) {
    let size = 36 + count + count % 2;
    header[4..8].copy_from_slice(&size.to_le_bytes());
    header[40..44].copy_from_slice(&count.to_le_bytes());
}

fn transfer(
    clip: &Clip,
    input: &mut impl Read,
    dest: &mut File,
    mut remaining: u64,
) -> ResultOf<()> {
    while remaining > 0 {
        clip.check()?;
        let n = remaining.min(1 << 20);
        if io::copy(&mut input.take(n), dest)? != n {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        remaining -= n;
    }
    Ok(())
}

fn properties(header: &str) -> Option<(u64, f64)> {
    let mut fields = header.split_ascii_whitespace();
    if fields.next()? != "YUV4MPEG2" {
        return None;
    }
    let field = |c: char| fields.clone().find_map(|s| s.strip_prefix(c));
    let width: u64 = field('W')?.parse().ok()?;
    let height: u64 = field('H')?.parse().ok()?;
    let (n, d) = field('F').unwrap_or("25:1").split_once(':')?;
    let fps = n.parse::<f64>().ok()? / d.parse::<f64>().ok()?;
    if width.max(height) > 16888 || width.min(height) == 0 {
        return None;
    }
    let chroma = field('C').unwrap_or("420");
    let plane = |x, y| width.div_ceil(x) * height.div_ceil(y);
    let samples = match chroma {
        "mono" => 0,
        "420" | "420jpeg" | "420mpeg2" | "420paldv" => plane(2, 2),
        "422" => plane(2, 1),
        "444" => plane(1, 1),
        _ => return None,
    };
    let bytes = width * height + samples * 2;
    (0.001..=1000.).contains(&fps).then_some((bytes, fps))
}

fn line(file: &mut BufReader<&mut File>) -> ResultOf<String> {
    let mut line = String::new();
    file.take(4096).read_line(&mut line)?;
    if !line.ends_with('\n') {
        return Err(io::Error::other("Missing Y4M frame"));
    }
    Ok(line)
}

fn frame_tag(input: &mut BufReader<&mut File>) -> ResultOf<String> {
    let frame = line(input)?;
    if frame.split_ascii_whitespace().next() != Some("FRAME") {
        return Err(io::Error::other("Bad Y4M frame"));
    }
    Ok(frame)
}

fn y4m(clip: &Clip, file: &mut File, dest: &mut File) -> Format {
    let mut input = BufReader::new(file);
    let header = line(&mut input)?;
    let Some((size, fps)) = properties(&header) else {
        return Ok(None);
    };
    let first = (clip.start * fps).floor() as u64;
    let after = (clip.end * fps).ceil() as u64;
    if first >= after || after > 1_000_000 {
        return Err(io::Error::other("Invalid Y4M frame range"));
    }
    dest.write_all(header.as_bytes())?;
    let mut bytes = header.len() as u64;
    for index in 0..after {
        clip.check()?;
        let frame = frame_tag(&mut input)?;
        if index < first {
            input.seek_relative(size as i64)?;
            continue;
        }
        bytes += size + frame.len() as u64;
        if bytes > LIMIT {
            return Err(io::Error::other(TOO_LARGE));
        }
        dest.write_all(frame.as_bytes())?;
        transfer(clip, &mut input, dest, size)?;
    }
    Ok(Some("y4m"))
}
