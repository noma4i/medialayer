pub fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
    bytes.extend(width.to_be_bytes());
    bytes.extend(height.to_be_bytes());
    bytes.extend([8, 6, 0, 0, 0]);
    bytes
}

pub fn gif(width: u16, height: u16) -> Vec<u8> {
    let mut bytes = b"GIF89a".to_vec();
    bytes.extend(width.to_le_bytes());
    bytes.extend(height.to_le_bytes());
    bytes
}

fn riff(chunk: &[u8], body: &[u8]) -> Vec<u8> {
    let mut bytes = b"RIFF\0\0\0\0WEBP".to_vec();
    bytes.extend(chunk);
    bytes.extend((body.len() as u32).to_le_bytes());
    bytes.extend(body);
    bytes
}

pub fn webp_lossy(width: u16, height: u16) -> Vec<u8> {
    let mut body = vec![0, 0, 0, 0x9d, 0x01, 0x2a];
    body.extend(width.to_le_bytes());
    body.extend(height.to_le_bytes());
    riff(b"VP8 ", &body)
}

pub fn webp_lossless(width: u32, height: u32) -> Vec<u8> {
    let mut body = vec![0x2f];
    body.extend(((width - 1) | ((height - 1) << 14)).to_le_bytes());
    riff(b"VP8L", &body)
}

pub fn webp_extended(width: u32, height: u32) -> Vec<u8> {
    let mut body = vec![0, 0, 0, 0];
    body.extend(&(width - 1).to_le_bytes()[..3]);
    body.extend(&(height - 1).to_le_bytes()[..3]);
    riff(b"VP8X", &body)
}

fn segment(marker: u8, payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0xff, marker];
    bytes.extend((payload.len() as u16 + 2).to_be_bytes());
    bytes.extend(payload);
    bytes
}

fn exif(orientation: u16, little: bool) -> Vec<u8> {
    let short = |value: u16| if little { value.to_le_bytes() } else { value.to_be_bytes() };
    let long = |value: u32| if little { value.to_le_bytes() } else { value.to_be_bytes() };
    let mut payload = b"Exif\0\0".to_vec();
    payload.extend(if little { b"II" } else { b"MM" });
    payload.extend(short(42));
    payload.extend(long(8));
    payload.extend(short(1));
    payload.extend(short(0x0112));
    payload.extend(short(3));
    payload.extend(long(1));
    payload.extend(short(orientation));
    payload.extend([0, 0]);
    payload.extend(long(0));
    segment(0xe1, &payload)
}

pub fn jpeg(width: u16, height: u16, turn: Option<(u16, bool)>) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xd8];
    bytes.extend(segment(0xe0, b"JFIF\0filler"));
    if let Some((orientation, little)) = turn {
        bytes.extend(exif(orientation, little));
    }
    let mut frame = vec![8];
    frame.extend(height.to_be_bytes());
    frame.extend(width.to_be_bytes());
    frame.extend([1, 1, 0x11, 0]);
    bytes.extend(segment(0xc0, &frame));
    bytes
}

pub fn padded(mut head: Vec<u8>, length: usize) -> Vec<u8> {
    head.resize(length, 0);
    head
}

pub struct Heif {
    pub major: &'static [u8; 4],
    pub compatible: &'static [&'static [u8; 4]],
    pub width: u32,
    pub height: u32,
    pub turn: Option<u8>,
    pub wide: bool,
    pub big_box: bool,
    pub open_ended: bool,
    pub empty_link: bool,
}

pub fn heif_default() -> Heif {
    Heif { major: b"heic", compatible: &[b"mif1"], width: 4000, height: 3000, turn: None, wide: false, big_box: false, open_ended: false, empty_link: false }
}

fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut bytes = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    bytes.extend(kind);
    bytes.extend(body);
    bytes
}

fn ispe(width: u32, height: u32) -> Vec<u8> {
    let mut body = vec![0; 4];
    body.extend(width.to_be_bytes());
    body.extend(height.to_be_bytes());
    boxed(b"ispe", &body)
}

pub fn heif(spec: &Heif) -> Vec<u8> {
    let mut brands = spec.major.to_vec();
    brands.extend([0; 4]);
    brands.extend(spec.compatible.iter().flat_map(|brand| brand.iter().copied()));
    let mut bytes = boxed(b"ftyp", &brands);
    let mut ipco = ispe(999, 1);
    ipco.extend(ispe(spec.width, spec.height));
    if let Some(turn) = spec.turn {
        ipco.extend(boxed(b"irot", &[turn | 0xfc]));
    }
    let mut links: Vec<u8> = if spec.turn.is_some() { vec![2, 3] } else { vec![2] };
    if spec.empty_link {
        links.insert(0, 0);
    }
    let mut ipma = vec![0, 0, 0, spec.wide as u8, 0, 0, 0, 2];
    let item = |id: u16, indices: &[u8]| {
        let mut entry = id.to_be_bytes().to_vec();
        entry.push(indices.len() as u8);
        for index in indices {
            if spec.wide {
                entry.extend(u16::from(*index).to_be_bytes());
            } else {
                entry.push(*index);
            }
        }
        entry
    };
    ipma.extend(item(1, &[1]));
    ipma.extend(item(2, &links));
    let mut iprp = boxed(b"ipco", &ipco);
    iprp.extend(boxed(b"ipma", &ipma));
    let mut meta = vec![0; 4];
    meta.extend(boxed(b"pitm", &[0, 0, 0, 0, 0, 2]));
    meta.extend(boxed(b"iprp", &iprp));
    if spec.big_box {
        bytes.extend(1u32.to_be_bytes());
        bytes.extend(b"meta");
        bytes.extend((meta.len() as u64 + 16).to_be_bytes());
    } else if spec.open_ended {
        bytes.extend(0u32.to_be_bytes());
        bytes.extend(b"meta");
    } else {
        bytes.extend(((meta.len() + 8) as u32).to_be_bytes());
        bytes.extend(b"meta");
    }
    bytes.extend(meta);
    bytes
}

pub fn jpeg_behind_app_segments(width: u16, height: u16, orientation: u16, app_segments: usize) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xd8];
    bytes.extend(exif(orientation, true));
    for _ in 0..app_segments {
        bytes.extend(segment(0xe5, &vec![7; 65533]));
    }
    let mut frame = vec![8];
    frame.extend(height.to_be_bytes());
    frame.extend(width.to_be_bytes());
    frame.extend([1, 1, 0x11, 0]);
    bytes.extend(segment(0xc0, &frame));
    bytes
}

pub fn jpeg_without_frame(app_segments: usize) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xd8];
    for _ in 0..app_segments {
        bytes.extend(segment(0xe5, &vec![7; 65533]));
    }
    bytes
}

pub fn heif_behind_mdat(spec: &Heif, mdat_bytes: usize) -> Vec<u8> {
    let whole = heif(spec);
    let ftyp = u32::from_be_bytes([whole[0], whole[1], whole[2], whole[3]]) as usize;
    let mut bytes = whole[..ftyp].to_vec();
    bytes.extend(boxed(b"mdat", &vec![9; mdat_bytes]));
    bytes.extend(&whole[ftyp..]);
    bytes
}
