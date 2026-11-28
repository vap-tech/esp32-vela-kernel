//! Vela syscall/startup ABI requirements carried by an ELF PT_NOTE.
//! Major changes break compatibility. Minor changes only add compatible APIs.
pub const MAJOR: u32 = 1;
pub const MINOR: u32 = 0;
pub const NOTE_TYPE: u32 = 1;
pub const NOTE_OWNER: &[u8] = b"VELA\0";
/// Linux ELIBBAD. The executable requires an unsupported Vela ABI.
pub const INCOMPATIBLE_ERRNO: u32 = 80;

/// ELF32 little-endian note, padded to four bytes. No pointers or relocations.
#[repr(C, align(4))]
pub struct Note(pub [u32; 7]);
pub const NOTE: Note = Note([5, 8, NOTE_TYPE, 0x414c4556, 0, MAJOR, MINOR]);
