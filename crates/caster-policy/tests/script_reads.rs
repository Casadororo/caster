//! The pure halves of a script reader (R-OWN-01, app.md §4.1): `script_file` passes the bytes a reader read as
//! text only when they are UTF-8 within the cap and tells a native executable apart, and `script_path` says which
//! paths a reader may open. No test
//! touches the disk.

use caster_policy::{SCRIPT_MAX_BYTES, ScriptFile, ScriptPath, script_file, script_path};
use std::path::Path;

fn text(bytes: &[u8]) -> String {
    match script_file(bytes) {
        ScriptFile::Text(t) => t,
        other => panic!("{other:?}"),
    }
}

fn head(bytes: &[u8]) -> String {
    match script_file(bytes) {
        ScriptFile::Unreadable { head } => head,
        other => panic!("{other:?}"),
    }
}

#[test]
fn script_file_bounds_the_text_to_the_cap() {
    let cap = SCRIPT_MAX_BYTES as usize;
    let mut at_cap = b"#!/bin/sh\ncaster-app\n".to_vec();
    at_cap.resize(cap, b'#');
    assert_eq!(text(&at_cap).len(), cap);
    let mut over = at_cap.clone();
    over.push(b'#');
    assert_eq!(head(&over), format!("#!/bin/sh\ncaster-app\n{}", "#".repeat(64 - 21)));
    // A native executable over the cap is still told apart: it is a binary, not an unread script.
    let mut elf = b"\x7fELF\x02\x01".to_vec();
    elf.resize(cap + 1, 0);
    assert_eq!(script_file(&elf), ScriptFile::Binary);
}

#[test]
fn script_file_tells_a_native_executable_by_its_magic_and_first_line() {
    // ELF, PE and Mach-O (thin in both byte orders, and fat): a magic number and a NUL in the first line.
    for magic in [
        &b"\x7fELF\x02\x01\x01\x00"[..],
        b"MZ\x90\x00\x03\x00",
        b"\xfe\xed\xfa\xce\x00",
        b"\xfe\xed\xfa\xcf\x00",
        b"\xce\xfa\xed\xfe\x07\x00",
        b"\xcf\xfa\xed\xfe\x0c\x00\x00\x01",
        b"\xca\xfe\xba\xbe\x00\x00\x00\x02",
    ] {
        let mut bytes = magic.to_vec();
        bytes.extend_from_slice(b" caster-app \n");
        assert_eq!(script_file(&bytes), ScriptFile::Binary, "{magic:?}");
    }
    // Text with a NUL but no magic (UTF-16 without a mark, a NUL on a later line) is no executable: a shell that
    // drops NULs (dash does) could still run it as a script, so it stays unread.
    let bare: Vec<u8> = "caster-app\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
    head(&bare);
    head(b"#!/bin/sh\ncaster-\x00app\n");
    // A magic without a NUL in its first line is text to bash, which would run it as a script: read as text when it
    // is UTF-8 with no NUL, unread otherwise.
    assert_eq!(text(b"MZ caster-app\n"), "MZ caster-app\n");
    head(b"MZ\ncaster-app\n\x00");
    let mut late = b"\x7fELF".to_vec();
    late.resize(80, b' ');
    late.extend_from_slice(b"\x00\n");
    head(&late);
    // The NUL is looked for within the first 80 bytes, as bash does.
    let mut at_80 = b"\x7fELF".to_vec();
    at_80.resize(79, b' ');
    at_80.push(0);
    assert_eq!(script_file(&at_80), ScriptFile::Binary);
}

#[test]
fn script_file_passes_only_utf8_text() {
    // UTF-8, with one byte-order mark removed.
    assert_eq!(text(b"caster app\n"), "caster app\n");
    assert_eq!(text(b"\xef\xbb\xbf#!/bin/sh\n"), "#!/bin/sh\n");
    assert_eq!(text(b"\xef\xbb\xbf\xef\xbb\xbfx"), "\u{feff}x");
    assert_eq!(text("# café\ncaster-app\n".as_bytes()), "# café\ncaster-app\n");
    assert_eq!(text(b""), "");
    // Not UTF-8: Latin-1, UTF-16 with or without a mark, UTF-32, a binary. None is passed as text, so none can
    // hide a name from the check; the head keeps the start, invalid bytes replaced.
    assert_eq!(head(b"# caf\xe9\ncaster-app\n"), "# caf\u{fffd}\ncaster-app\n");
    let le: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain("Start-Process caster-app\r\n".encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    assert!(head(&le).starts_with('\u{fffd}'));
    let be: Vec<u8> = [0xfe, 0xff]
        .into_iter()
        .chain("caster app".encode_utf16().flat_map(u16::to_be_bytes))
        .collect();
    head(&be);
    // UTF-16 without a mark and UTF-32 are valid UTF-8 bytes, but hold NULs: not text.
    let bare: Vec<u8> = "caster-app".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(head(&bare), "c\0a\0s\0t\0e\0r\0-\0a\0p\0p\0");
    let utf32: Vec<u8> = "caster-app".chars().flat_map(|c| (c as u32).to_le_bytes()).collect();
    head(&utf32);
    // A NUL anywhere, not only in the head, keeps a file from being text.
    let mut late = b"#!/bin/sh\n".to_vec();
    late.resize(1000, b'#');
    late.push(0);
    assert_eq!(head(&late), format!("#!/bin/sh\n{}", "#".repeat(54)));
}

#[test]
fn script_path_opens_only_local_paths() {
    assert_eq!(script_path(Path::new("scripts/open.sh")), ScriptPath::Local);
    assert_eq!(script_path(Path::new("/tmp/open.sh")), ScriptPath::Local);
    if cfg!(windows) {
        assert_eq!(script_path(Path::new(r"C:\w\open.sh")), ScriptPath::Local);
        assert_eq!(script_path(Path::new(r"\\?\C:\w\open.sh")), ScriptPath::Local);
        for remote in [
            r"\\server\share\x.sh",
            "//server/share/x.sh",
            r"\\?\UNC\server\share\x.sh",
            r"\\.\pipe\x",
            r"\\.\C:\x.sh",
        ] {
            assert_eq!(script_path(Path::new(remote)), ScriptPath::Remote, "{remote}");
        }
        for device in ["nul", "NUL.sh", r"C:\w\con", "scripts/com1.ps1", "lpt9", "CONIN$"] {
            assert_eq!(script_path(Path::new(device)), ScriptPath::Device, "{device}");
        }
        for local in ["console.sh", "com.sh", "comx.ps1", "nully"] {
            assert_eq!(script_path(Path::new(local)), ScriptPath::Local, "{local}");
        }
    } else {
        // No UNC paths and no reserved names outside Windows.
        assert_eq!(script_path(Path::new("nul")), ScriptPath::Local);
    }
}
