use super::exif::{orientation, turns_quarter};
use super::ImageSize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Jpeg,
    Heif,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SizeResume {
    format: Format,
    offset: u64,
    turn: u16,
}

impl SizeResume {
    pub fn offset(&self) -> u64 {
        self.offset
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeProbe {
    Size(ImageSize),
    SizeResume(SizeResume),
    Unknown,
}

pub fn parse(bytes: &[u8]) -> Option<ImageSize> {
    match probe(bytes) {
        SizeProbe::Size(size) => Some(size),
        _ => None,
    }
}

pub fn probe(head: &[u8]) -> SizeProbe {
    let found = match head {
        [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, ..] => png(head).into(),
        [b'G', b'I', b'F', b'8', ..] => gif(head).into(),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => webp(head).into(),
        [0xff, 0xd8, ..] => jpeg_scan(head, 0, 2, 1),
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => heif(head),
        _ => SizeProbe::Unknown,
    };
    valid(found)
}

pub fn resume(at: &SizeResume, window: &[u8]) -> SizeProbe {
    let found = match at.format {
        Format::Jpeg => jpeg_scan(window, at.offset, 0, at.turn),
        Format::Heif => heif_walk(window, at.offset, 0),
    };
    match valid(found) {
        SizeProbe::SizeResume(next) if next.offset <= at.offset => SizeProbe::Unknown,
        other => other,
    }
}

fn valid(found: SizeProbe) -> SizeProbe {
    match found {
        SizeProbe::Size(size) if size.width == 0 || size.height == 0 => SizeProbe::Unknown,
        other => other,
    }
}

impl From<Option<ImageSize>> for SizeProbe {
    fn from(size: Option<ImageSize>) -> SizeProbe {
        size.map_or(SizeProbe::Unknown, SizeProbe::Size)
    }
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn le16(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?)))
}

fn le24(bytes: &[u8], at: usize) -> Option<u32> {
    let part = bytes.get(at..at + 3)?;
    Some(u32::from(part[0]) | u32::from(part[1]) << 8 | u32::from(part[2]) << 16)
}

fn png(bytes: &[u8]) -> Option<ImageSize> {
    (bytes.get(12..16)? == b"IHDR").then_some(())?;
    Some(ImageSize { width: be32(bytes, 16)?, height: be32(bytes, 20)? })
}

fn gif(bytes: &[u8]) -> Option<ImageSize> {
    Some(ImageSize { width: le16(bytes, 6)?, height: le16(bytes, 8)? })
}

fn webp(bytes: &[u8]) -> Option<ImageSize> {
    match bytes.get(12..16)? {
        b"VP8 " => {
            (bytes.get(23..26)? == [0x9d, 0x01, 0x2a]).then_some(())?;
            Some(ImageSize { width: le16(bytes, 26)? & 0x3fff, height: le16(bytes, 28)? & 0x3fff })
        }
        b"VP8L" => {
            (*bytes.get(20)? == 0x2f).then_some(())?;
            let packed = u32::from_le_bytes(bytes.get(21..25)?.try_into().ok()?);
            Some(ImageSize { width: (packed & 0x3fff) + 1, height: ((packed >> 14) & 0x3fff) + 1 })
        }
        b"VP8X" => Some(ImageSize { width: le24(bytes, 24)? + 1, height: le24(bytes, 27)? + 1 }),
        _ => None,
    }
}

fn jpeg_scan(bytes: &[u8], base: u64, from: usize, turn: u16) -> SizeProbe {
    let (mut at, mut turn) = (from, turn);
    loop {
        while bytes.get(at).is_some_and(|byte| *byte != 0xff) { at += 1; }
        let start = at;
        let again = |turn: u16| SizeProbe::SizeResume(SizeResume { format: Format::Jpeg, offset: base + start as u64, turn });
        let mut marker_at = at + 1;
        while bytes.get(marker_at) == Some(&0xff) { marker_at += 1; }
        let Some(&marker) = bytes.get(marker_at) else { return again(turn) };
        at = marker_at + 1;
        match marker {
            0x01 | 0xd0..=0xd7 => continue,
            0xd9 | 0xda => return SizeProbe::Unknown,
            _ => {}
        }
        let Some(length) = bytes.get(at..at + 2).map(|pair| usize::from(u16::from_be_bytes([pair[0], pair[1]]))) else { return again(turn) };
        if length < 2 {
            return SizeProbe::Unknown;
        }
        let frame = matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc);
        let wanted = frame || (marker == 0xe1 && turn == 1);
        let Some(segment) = bytes.get(at + 2..at + length) else {
            return if wanted { again(turn) } else { SizeProbe::SizeResume(SizeResume { format: Format::Jpeg, offset: base + (at + length) as u64, turn }) };
        };
        if marker == 0xe1 && turn == 1 {
            turn = orientation(segment);
        } else if frame {
            let (Some(height), Some(width)) = (segment.get(1..3), segment.get(3..5)) else { return SizeProbe::Unknown };
            let size = ImageSize { height: u32::from(u16::from_be_bytes([height[0], height[1]])), width: u32::from(u16::from_be_bytes([width[0], width[1]])) };
            return SizeProbe::Size(if turns_quarter(turn) { size.swapped() } else { size });
        }
        at += length;
    }
}

const HEIF_BRANDS: [&[u8; 4]; 9] = [b"heic", b"heix", b"heim", b"heis", b"hevc", b"mif1", b"msf1", b"avif", b"avis"];

struct Boxed<'a> {
    kind: &'a [u8],
    body: usize,
    end: usize,
}

fn boxed(bytes: &[u8], at: usize, limit: usize) -> Option<Boxed<'_>> {
    let size = be32(bytes, at)? as usize;
    let kind = bytes.get(at + 4..at + 8)?;
    let (header, total) = match size {
        0 => (8, limit.checked_sub(at)?),
        1 => (16, usize::try_from(u64::from_be_bytes(bytes.get(at + 8..at + 16)?.try_into().ok()?)).ok()?),
        _ => (8, size),
    };
    let end = at.checked_add(total)?.min(limit);
    (total >= header && at + header <= end).then_some(())?;
    Some(Boxed { kind, body: at + header, end })
}

fn children(bytes: &[u8], from: usize, to: usize) -> impl Iterator<Item = Boxed<'_>> {
    let mut at = from;
    std::iter::from_fn(move || {
        let found = boxed(bytes, at, to)?;
        at = found.end;
        Some(found)
    })
}

fn heif(bytes: &[u8]) -> SizeProbe {
    let Some(ftyp) = boxed(bytes, 0, bytes.len()) else { return SizeProbe::Unknown };
    let Some(brands) = bytes.get(ftyp.body..ftyp.end) else { return SizeProbe::Unknown };
    let known = |brand: &[u8]| HEIF_BRANDS.iter().any(|item| item.as_slice() == brand);
    let listed = brands.get(0..4).is_some_and(known) || brands.get(8..).is_some_and(|rest| rest.as_chunks::<4>().0.iter().any(|brand| known(brand)));
    if !listed {
        return SizeProbe::Unknown;
    }
    heif_walk(bytes, 0, ftyp.end)
}

fn heif_walk(bytes: &[u8], base: u64, from: usize) -> SizeProbe {
    let mut at = from;
    loop {
        let again = |offset: u64| SizeProbe::SizeResume(SizeResume { format: Format::Heif, offset, turn: 0 });
        let (Some(size), Some(kind)) = (be32(bytes, at), bytes.get(at + 4..at + 8)) else { return again(base + at as u64) };
        let (header, total) = match size {
            0 => (8, (bytes.len() - at) as u64),
            1 => match bytes.get(at + 8..at + 16) {
                Some(wide) => (16, u64::from_be_bytes([wide[0], wide[1], wide[2], wide[3], wide[4], wide[5], wide[6], wide[7]])),
                None => return again(base + at as u64),
            },
            _ => (8, u64::from(size)),
        };
        let Some(end) = (at as u64).checked_add(total).filter(|_| total >= header as u64) else { return SizeProbe::Unknown };
        if kind != b"meta" {
            if end >= bytes.len() as u64 {
                return again(base.saturating_add(end));
            }
            at = end as usize;
            continue;
        }
        if end > bytes.len() as u64 {
            return again(base + at as u64);
        }
        return meta_size(bytes, &Boxed { kind, body: at + header, end: end as usize }).into();
    }
}

fn meta_size(bytes: &[u8], meta: &Boxed<'_>) -> Option<ImageSize> {
    let (mut primary, mut ipco, mut ipma) = (None, None, None);
    for item in children(bytes, meta.body + 4, meta.end) {
        match item.kind {
            b"pitm" => primary = Some(if *bytes.get(item.body)? == 0 { be_item(bytes, item.body + 4, 2)? } else { be_item(bytes, item.body + 4, 4)? }),
            b"iprp" => {
                for inner in children(bytes, item.body, item.end) {
                    match inner.kind {
                        b"ipco" => ipco = Some(inner),
                        b"ipma" => ipma = Some(inner),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let (primary, ipco, ipma) = (primary?, ipco?, ipma?);
    let indices = associations(bytes, &ipma, primary)?;
    let (mut size, mut turn) = (None, 0);
    for index in indices {
        if index == 0 {
            continue;
        }
        let property = children(bytes, ipco.body, ipco.end).nth(index - 1)?;
        match property.kind {
            b"ispe" => size = Some(ImageSize { width: be32(bytes, property.body + 4)?, height: be32(bytes, property.body + 8)? }),
            b"irot" => turn = *bytes.get(property.body)? & 3,
            _ => {}
        }
    }
    let size = size?;
    Some(if turn % 2 == 1 { size.swapped() } else { size })
}

fn be_item(bytes: &[u8], at: usize, width: usize) -> Option<u32> {
    let part = bytes.get(at..at + width)?;
    Some(part.iter().fold(0, |value, byte| value << 8 | u32::from(*byte)))
}

fn associations(bytes: &[u8], ipma: &Boxed<'_>, primary: u32) -> Option<Vec<usize>> {
    let version = *bytes.get(ipma.body)?;
    let wide = bytes.get(ipma.body + 3)? & 1 == 1;
    let id_width = if version == 0 { 2 } else { 4 };
    let count = be32(bytes, ipma.body + 4)?;
    let mut at = ipma.body + 8;
    for _ in 0..count {
        let id = be_item(bytes, at, id_width)?;
        let links = usize::from(*bytes.get(at + id_width)?);
        at += id_width + 1;
        let step = if wide { 2 } else { 1 };
        if id != primary {
            at += links * step;
            continue;
        }
        return (0..links).map(|link| {
            let raw = be_item(bytes, at + link * step, step)?;
            Some((raw & if wide { 0x7fff } else { 0x7f }) as usize)
        }).collect();
    }
    None
}
