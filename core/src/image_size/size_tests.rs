use super::fixtures::*;
use super::*;

fn size(width: u32, height: u32) -> Option<ImageSize> {
    Some(ImageSize { width, height })
}

#[test]
fn inv_image_42_the_head_of_png_gif_webp_and_jpeg_gives_the_pixel_size_with_the_exif_turn() {
    assert_eq!(parse(&png(640, 480)), size(640, 480));
    assert_eq!(parse(&gif(320, 200)), size(320, 200));
    assert_eq!(parse(&webp_lossy(400, 300)), size(400, 300));
    assert_eq!(parse(&webp_lossless(1024, 513)), size(1024, 513));
    assert_eq!(parse(&webp_extended(4000, 3000)), size(4000, 3000));
    assert_eq!(parse(&jpeg(800, 600, None)), size(800, 600));
    assert_eq!(parse(&jpeg(800, 600, Some((1, true)))), size(800, 600));
    assert_eq!(parse(&jpeg(800, 600, Some((6, true)))), size(600, 800));
    assert_eq!(parse(&jpeg(800, 600, Some((8, false)))), size(600, 800));
    assert_eq!(parse(&jpeg(800, 600, Some((3, false)))), size(800, 600));
}

#[test]
fn inv_image_42_a_cut_or_foreign_head_gives_no_size() {
    let jpeg_head = jpeg(800, 600, Some((6, true)));
    for (head, needed) in [(png(640, 480), 24), (gif(320, 200), 10), (webp_extended(4000, 3000), 30), (jpeg_head.clone(), jpeg_head.len())] {
        assert!(parse(&head[..needed]).is_some(), "{needed} bytes are enough");
        for length in 0..needed {
            assert_eq!(parse(&head[..length]), None, "{length} of {needed} bytes");
        }
    }
    assert_eq!(parse(b"%PDF-1.7 not an image at all"), None);
    assert_eq!(parse(&png(0, 480)), None);
    assert_eq!(ImageSize::decode(&ImageSize { width: 7, height: 9 }.encode()), size(7, 9));
    assert_eq!(ImageSize::decode("7x"), None);
    assert_eq!(ImageSize::decode("0x9"), None);
}

#[test]
fn inv_image_42_the_head_of_heif_gives_the_primary_item_size_with_the_irot_turn() {
    let plain = heif_default();
    assert_eq!(parse(&heif(&plain)), size(4000, 3000));
    assert_eq!(parse(&heif(&Heif { turn: Some(0), ..heif_default() })), size(4000, 3000));
    assert_eq!(parse(&heif(&Heif { turn: Some(1), ..heif_default() })), size(3000, 4000));
    assert_eq!(parse(&heif(&Heif { turn: Some(2), ..heif_default() })), size(4000, 3000));
    assert_eq!(parse(&heif(&Heif { turn: Some(3), ..heif_default() })), size(3000, 4000));
    assert_eq!(parse(&heif(&Heif { major: b"avif", compatible: &[], ..heif_default() })), size(4000, 3000));
    assert_eq!(parse(&heif(&Heif { major: b"abcd", compatible: &[b"zzzz", b"mif1"], ..heif_default() })), size(4000, 3000));
    assert_eq!(parse(&heif(&Heif { major: b"abcd", compatible: &[b"zzzz"], ..heif_default() })), None);
    assert_eq!(parse(&heif(&Heif { wide: true, turn: Some(1), ..heif_default() })), size(3000, 4000));
    assert_eq!(parse(&heif(&Heif { big_box: true, ..heif_default() })), size(4000, 3000));
    assert_eq!(parse(&heif(&Heif { open_ended: true, ..heif_default() })), size(4000, 3000));
    assert_eq!(parse(&heif(&Heif { empty_link: true, turn: Some(1), ..heif_default() })), size(3000, 4000));
}

#[test]
fn inv_image_42_a_cut_heif_head_gives_no_size_and_never_panics() {
    let full = heif(&Heif { turn: Some(1), ..heif_default() });
    let first = (0..=full.len()).find(|length| parse(&full[..*length]).is_some()).expect("the full head parses");
    for length in 0..first {
        assert_eq!(parse(&full[..length]), None, "{length} of {first} bytes");
    }
    assert_eq!(parse(&full), size(3000, 4000));
}

#[test]
fn inv_image_42_real_heic_files_give_the_displayed_size() {
    assert_eq!(parse(include_bytes!("testdata/photo.heic")), size(3000, 4000));
    assert_eq!(parse(include_bytes!("testdata/corners.heic")), size(80, 120));
}

const HEAD: usize = 1024 * 1024;

fn reach(bytes: &[u8]) -> Option<ImageSize> {
    let mut found = probe(&bytes[..HEAD.min(bytes.len())]);
    for _ in 0..8 {
        let SizeProbe::SizeResume(at) = found else { break };
        let from = at.offset() as usize;
        found = resume(&at, &bytes[from.min(bytes.len())..(from + HEAD).min(bytes.len())]);
    }
    match found {
        SizeProbe::Size(size) => Some(size),
        _ => None,
    }
}

#[test]
fn inv_image_121_a_jpeg_frame_header_past_the_head_is_found_by_segment_lengths_with_the_exif_turn() {
    let bytes = jpeg_behind_app_segments(4000, 3000, 6, 20);
    assert!(bytes.len() > HEAD);
    let SizeProbe::SizeResume(at) = probe(&bytes[..HEAD]) else { panic!("the head holds no frame header") };
    assert!(at.offset() > HEAD as u64 - 65_536 && (at.offset() as usize) < bytes.len());
    let window = &bytes[at.offset() as usize..(at.offset() as usize + HEAD).min(bytes.len())];
    assert_eq!(resume(&at, window), SizeProbe::Size(ImageSize { width: 3000, height: 4000 }));
    assert_eq!(parse(&bytes[..HEAD]), None);
    assert_eq!(parse(&bytes), size(3000, 4000));
    assert_eq!(reach(&jpeg_behind_app_segments(4000, 3000, 1, 20)), size(4000, 3000));
}

#[test]
fn inv_image_121_a_heif_meta_box_past_the_head_is_found_by_the_box_lengths() {
    let bytes = heif_behind_mdat(&Heif { turn: Some(1), ..heif_default() }, 2 * HEAD);
    let SizeProbe::SizeResume(at) = probe(&bytes[..HEAD]) else { panic!("the head holds no meta box") };
    let ftyp = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    assert_eq!(at.offset() as usize, ftyp + 8 + 2 * HEAD, "the mdat is skipped by its size");
    let window = &bytes[at.offset() as usize..];
    assert_eq!(resume(&at, window), SizeProbe::Size(ImageSize { width: 3000, height: 4000 }));
    assert_eq!(reach(&bytes), size(3000, 4000));
}

#[test]
fn inv_image_121_a_cut_window_gives_unknown_or_resume_and_never_panics_or_loops() {
    let jpeg_bytes = jpeg_behind_app_segments(4000, 3000, 6, 20);
    let heif_bytes = heif_behind_mdat(&heif_default(), 2 * HEAD);
    for (bytes, first) in [(&jpeg_bytes, probe(&jpeg_bytes[..HEAD])), (&heif_bytes, probe(&heif_bytes[..HEAD]))] {
        let SizeProbe::SizeResume(at) = first else { panic!("no resume") };
        let from = at.offset() as usize;
        for length in (0..=bytes.len() - from).step_by(997).chain([0, 1, 2, 3, 7, 8, 9, 15, 16, 17]) {
            let window = &bytes[from..from + length.min(bytes.len() - from)];
            if let SizeProbe::SizeResume(next) = resume(&at, window) {
                assert!(next.offset() > at.offset(), "{length}: the window did not advance");
            }
        }
        assert_eq!(resume(&at, &[]), SizeProbe::Unknown);
    }
    assert_eq!(reach(&jpeg_without_frame(330)), None);
}
