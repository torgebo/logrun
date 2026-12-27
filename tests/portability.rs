//! The program needs nothing of the system it runs on except the kernel.

mod common;

use common::LOGRUN;

/// Kinds of program headers and of entries in the dynamic section, from the ELF specification.
const HEADER_DYNAMIC: u64 = 2;
const HEADER_LOADER: u64 = 3;
const DYNAMIC_END: u64 = 0;
const DYNAMIC_NEEDED: u64 = 1;
const DYNAMIC_ENTRY_SIZE_BYTES: u64 = 16;

const PROGRAM_SIZE_BYTES_MAX: usize = 4_000_000;

/// The number of a given size at a place in the file.
fn number(program: &[u8], start: u64, size_bytes: usize) -> u64 {
    assert!(size_bytes <= 8);
    let start = usize::try_from(start).unwrap();
    let mut bytes = [0; 8];
    bytes[..size_bytes].copy_from_slice(&program[start..start + size_bytes]);
    u64::from_le_bytes(bytes)
}

/// How many libraries the program names in its dynamic section.
fn needed_libraries(program: &[u8], start: u64, size_bytes: u64) -> usize {
    assert!(size_bytes > 0);
    assert_eq!(size_bytes % DYNAMIC_ENTRY_SIZE_BYTES, 0);
    let entries = size_bytes / DYNAMIC_ENTRY_SIZE_BYTES;
    (0..entries)
        .map(|index| number(program, start + index * DYNAMIC_ENTRY_SIZE_BYTES, 8))
        .take_while(|kind| *kind != DYNAMIC_END)
        .filter(|kind| *kind == DYNAMIC_NEEDED)
        .count()
}

/// Goal: the program starts on systems without glibc or any other library. Method: read the headers
/// of its file. A program that needs a loader or a library names it there.
#[test]
fn the_program_needs_no_libraries() {
    let program = std::fs::read(LOGRUN).unwrap();
    assert_eq!(&program[..4], b"\x7fELF");
    assert_eq!(program[4], 2, "the program has 64 bits");
    assert_eq!(program[5], 1, "the program is little-endian");
    let (table, size, count) =
        (number(&program, 32, 8), number(&program, 54, 2), number(&program, 56, 2));
    assert_eq!(size, 56, "the size of a program header");
    assert!(count > 0);
    for header in (0..count).map(|index| table + index * size) {
        let kind = number(&program, header, 4);
        assert_ne!(kind, HEADER_LOADER, "the program needs a loader, so it was not built for musl");
        if kind == HEADER_DYNAMIC {
            let (start, size) = (number(&program, header + 8, 8), number(&program, header + 32, 8));
            let libraries = needed_libraries(&program, start, size);
            assert_eq!(libraries, 0, "the program needs libraries, so it was not built for musl");
        }
    }
}

/// Goal: the program stays small enough to be copied around. Method: compare the size of the
/// release build with the limit of the specification.
#[test]
#[cfg_attr(debug_assertions, ignore = "only for release builds")]
fn the_release_program_is_small() {
    let size = std::fs::read(LOGRUN).unwrap().len();
    assert!(size > 0);
    assert!(size <= PROGRAM_SIZE_BYTES_MAX, "the program has {size} bytes");
}
