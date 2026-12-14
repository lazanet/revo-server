//! The wire layers of the PES 2021 client's client-server match link
//! (`game_sycom:"SC"`), from the datagram cipher up to the msp member list.
//!
//! Every layout and constant here is READ from the client image and checked
//! against the first live run through the forwarding relay: the tests decrypt
//! and checksum datagrams of that run byte for byte. Addresses and the
//! reasoning are in `docs/konami-game-relay.md`, section "The SC wire
//! protocol". Layer names follow the client's own RTTI (`kps::dlcp`, `Npmp`,
//! `kps::lltcp`, `Clltcp`, `kps::msp`).
//!
//! PES 2017 links the same `kps` libraries (the same 109 class names in its
//! RTTI), and its Team Play lobby speaks this link to the address
//! `CMD_GET_GAMERELAY` names. READ from its image, the same as here: the
//! cipher, the IV, the exchange key, N, the DLCP frame and checksum, the key
//! exchange, Npmp, the lltcp unit and item layout, the clltcp flag byte, the
//! msp port 5 and ports 5-15, the member list and the msp data header. The
//! one difference is the CS link key ([`LINK_KEY_CS_PES2017`]). Section "PES
//! 2017" of `docs/konami-game-relay.md` has the addresses.
//!
//! PES 2014 links an older DLCP layer ([`FrameFormat::Signed`],
//! [`Exchange::Xor`]): a one-byte frame header with a 4-bit signature, a
//! 10-byte link key, and a key exchange that XORs instead of running RC4.
//! Section "PES 2014" of the same document has the addresses.

use std::io::Read;

/// READ (`0x1411a3470`, mode 0 `CS`): the link key both ends use until the
/// key exchange gives them a session key.
pub const LINK_KEY_CS: [u8; 256] = [
    0x1b, 0x26, 0xdc, 0xdc, 0x93, 0x50, 0x00, 0x15, 0x23, 0xa3, 0x05, 0xb9, 0x80, 0x91, 0x80, 0x63,
    0x3d, 0xb3, 0x38, 0x3d, 0x2f, 0x35, 0x31, 0x1a, 0x85, 0xd5, 0xa7, 0x2a, 0x41, 0x43, 0xc8, 0xa6,
    0xae, 0xbd, 0xa9, 0xf8, 0x51, 0xc6, 0x2b, 0x52, 0x79, 0x77, 0x83, 0x7a, 0xf0, 0xfe, 0x42, 0xd5,
    0xc2, 0xea, 0x64, 0x82, 0x08, 0x77, 0x4f, 0x16, 0xcb, 0xe2, 0xce, 0x34, 0xf3, 0x3c, 0x66, 0x08,
    0x41, 0xf3, 0x8f, 0xa7, 0x81, 0x30, 0x2b, 0xc4, 0x71, 0x3e, 0x52, 0x8a, 0xb7, 0xba, 0xf2, 0x75,
    0x66, 0x81, 0x93, 0x14, 0xf8, 0x69, 0x1a, 0x3a, 0x60, 0xa8, 0xeb, 0x7b, 0x63, 0x5f, 0x96, 0x0f,
    0x65, 0x69, 0x69, 0xb2, 0x51, 0xe8, 0x7b, 0xdb, 0xa4, 0xc3, 0x83, 0x70, 0xee, 0x3c, 0xf6, 0xf2,
    0x69, 0x56, 0x08, 0x7e, 0xf1, 0xe2, 0x29, 0xcf, 0x1b, 0x67, 0xd3, 0x13, 0x6d, 0x0f, 0x42, 0x27,
    0xab, 0xc5, 0x94, 0x83, 0xdd, 0x32, 0xd2, 0x63, 0xdd, 0xa7, 0x43, 0x41, 0xf5, 0x90, 0x66, 0x85,
    0xc5, 0xbb, 0x86, 0x0f, 0x24, 0x89, 0x2d, 0x08, 0xca, 0xa2, 0x65, 0x7c, 0x0c, 0x72, 0x51, 0x2d,
    0xa3, 0x3e, 0x87, 0x05, 0x04, 0xe0, 0x8c, 0xac, 0xa3, 0x0f, 0x30, 0x58, 0xa1, 0xfa, 0x8e, 0x34,
    0x92, 0x9c, 0xc3, 0xb2, 0xf1, 0x9f, 0xa8, 0xc5, 0x69, 0x66, 0xf5, 0x55, 0x12, 0x3f, 0xba, 0x1a,
    0xc4, 0x53, 0x63, 0x7b, 0x38, 0xdb, 0x8c, 0x65, 0x06, 0xde, 0xe8, 0x7a, 0x67, 0xb0, 0xf1, 0x9f,
    0xf6, 0xab, 0x0e, 0x52, 0xe3, 0x95, 0x73, 0x2b, 0x89, 0x8e, 0x82, 0x26, 0x5b, 0x45, 0x3e, 0x43,
    0xb2, 0x70, 0x2d, 0x25, 0xb0, 0x86, 0x91, 0x77, 0xe5, 0x3a, 0xc8, 0x26, 0x78, 0xf0, 0x6f, 0x6b,
    0xe9, 0x88, 0x62, 0x8b, 0x2b, 0xcc, 0xb2, 0x51, 0x28, 0x8b, 0x79, 0x30, 0xd0, 0xd8, 0x1a, 0x59,
];

/// READ from PES 2017 (`PES2017.exe`, 32-bit, base `0x400000`): the same
/// key's builder `0x35af18e`, mode 0, which the `CS` section names
/// (`0x35a42e5`: mode 0 reads `CS`, 1 `P2P`) and which Team Play's
/// client-server session passes (`TaskMatchSession+0x60` is 0 for the
/// `ip:port` peer). Every other layer of the link is the same code in both
/// clients; this key is the one constant that differs.
pub const LINK_KEY_CS_PES2017: [u8; 256] = [
    0xf1, 0xc6, 0xb5, 0xb6, 0xb0, 0x8b, 0x56, 0x03, 0xcd, 0x22, 0xa7, 0x30, 0x64, 0x34, 0x0a, 0x10,
    0x9f, 0xeb, 0x86, 0x9b, 0x39, 0xd6, 0xe5, 0xd2, 0xd2, 0xf9, 0xf8, 0x96, 0x4a, 0xf9, 0x1e, 0xb8,
    0x98, 0xc9, 0xb6, 0x8c, 0x69, 0xa8, 0xe7, 0xba, 0x7c, 0xcf, 0x43, 0x5b, 0xe0, 0xf7, 0x28, 0x74,
    0xf7, 0x06, 0x4c, 0xc6, 0x1b, 0x9e, 0xee, 0xa3, 0xff, 0x83, 0x51, 0xdd, 0x8e, 0xa2, 0xd1, 0x64,
    0xc7, 0x77, 0xbb, 0x43, 0x1d, 0x15, 0x4e, 0x07, 0xf5, 0x31, 0x77, 0xd1, 0x8c, 0xa3, 0x37, 0xe2,
    0xef, 0xc2, 0x7c, 0x0b, 0x00, 0x17, 0xa6, 0x2f, 0x41, 0xea, 0xa0, 0xe6, 0xfc, 0xc1, 0xe2, 0xe5,
    0x64, 0xcf, 0xf1, 0xd8, 0x12, 0xeb, 0xfb, 0xf3, 0x46, 0xa0, 0x10, 0x76, 0xb9, 0xd4, 0xa1, 0x9f,
    0xc1, 0x96, 0x04, 0x07, 0x5a, 0xc1, 0x4d, 0x20, 0x53, 0x32, 0xff, 0x23, 0xf7, 0x37, 0xec, 0xe9,
    0x31, 0x4b, 0xc3, 0xf3, 0xaa, 0x45, 0x47, 0xe6, 0x1b, 0xd3, 0x00, 0xee, 0x07, 0xa6, 0xd4, 0xce,
    0xfb, 0xd2, 0x64, 0xbc, 0x37, 0x53, 0x45, 0xcd, 0x08, 0x9d, 0x3f, 0x6b, 0x3c, 0x5f, 0x2b, 0x7a,
    0x72, 0x6b, 0x20, 0x00, 0xa8, 0xf3, 0xf3, 0x19, 0xb2, 0x95, 0xc7, 0x8c, 0xf6, 0x79, 0x85, 0xc1,
    0x00, 0x48, 0x8f, 0x26, 0xfb, 0x98, 0x13, 0xd8, 0xe4, 0xd3, 0x0d, 0x3a, 0x34, 0x6f, 0xb3, 0xc1,
    0x75, 0x9b, 0x4b, 0xeb, 0x0c, 0xe6, 0x2e, 0x61, 0x7a, 0x38, 0xa6, 0x87, 0x6d, 0x60, 0x4d, 0xda,
    0xcb, 0x02, 0x98, 0x67, 0x0f, 0x55, 0x9d, 0x15, 0x2f, 0xd6, 0x32, 0x82, 0x6a, 0xbb, 0x09, 0x81,
    0x04, 0x23, 0x7a, 0x42, 0xd7, 0x8a, 0x16, 0xe6, 0x67, 0xa5, 0xb4, 0x03, 0xf6, 0x2a, 0x4f, 0xc9,
    0x7d, 0xa9, 0xf4, 0x30, 0x69, 0x91, 0x16, 0x92, 0xee, 0xd2, 0x3a, 0x40, 0x85, 0x56, 0xd6, 0xce,
];

/// READ from PES 2019 (`PES2019.exe`, image base `0x140000000`): the CS link
/// key is stored inline as 64 dword stores (`mov [rbp+0xb0..0x1ac], imm32`)
/// from `0x141042291`, the second of the two such stores there (the first, from
/// `0x141041f54`, is the other mode's key; PES 2017 orders them the same way).
/// OBSERVED 2026-10-22: five 7-byte key exchange requests from two PES 2019
/// clients open under it with a valid checksum and under no other key here.
/// The exchange key, the IV and the frame layer are PES 2021's (the exchange
/// key is in the image at `0x142774150`).
pub const LINK_KEY_CS_PES2019: [u8; 256] = [
    0xfa, 0xa1, 0xbb, 0x4f, 0x18, 0x80, 0xc1, 0x56, 0x2d, 0xf2, 0xeb, 0x60, 0x96, 0x8b, 0xfa, 0xff,
    0xab, 0xf8, 0x11, 0x3c, 0x78, 0x65, 0xef, 0xd3, 0x59, 0xf3, 0x13, 0x91, 0x96, 0x74, 0x17, 0x99,
    0x78, 0x43, 0x3b, 0x03, 0xaf, 0x15, 0xbd, 0x6c, 0x2c, 0x16, 0x7f, 0xb7, 0x6d, 0x5f, 0x4a, 0x1a,
    0x66, 0x1e, 0x0e, 0x56, 0x80, 0x1e, 0x92, 0x3c, 0x78, 0x7e, 0x74, 0x87, 0xcc, 0xeb, 0xe6, 0xa8,
    0x86, 0x23, 0x94, 0x16, 0x16, 0xc8, 0x28, 0x17, 0xad, 0xa3, 0x96, 0xc3, 0x61, 0xbe, 0x22, 0x2f,
    0xbe, 0x32, 0x86, 0xa7, 0x91, 0xf7, 0x0d, 0xd2, 0xc8, 0x40, 0x1d, 0x9d, 0xcc, 0x32, 0x7a, 0x72,
    0xe4, 0xce, 0x76, 0x32, 0xe3, 0xcb, 0x8c, 0xa3, 0x26, 0x7d, 0x0d, 0x2c, 0x33, 0x50, 0xfa, 0x1d,
    0x87, 0x2d, 0x4f, 0x36, 0x95, 0xde, 0x93, 0xfe, 0x09, 0x35, 0x30, 0x25, 0xc2, 0xfb, 0xf4, 0xa2,
    0xa4, 0x01, 0xdc, 0xf3, 0xd8, 0x75, 0x4e, 0xae, 0xbb, 0xf0, 0xe7, 0xd5, 0x7d, 0x6b, 0x6a, 0x26,
    0xff, 0x59, 0xc7, 0x51, 0xc2, 0x84, 0xb1, 0x47, 0x8f, 0x84, 0xda, 0xc3, 0x12, 0x63, 0x4b, 0x46,
    0xf3, 0x67, 0x67, 0x42, 0x2a, 0x61, 0x24, 0x9a, 0xca, 0x49, 0x54, 0xaa, 0x45, 0x1e, 0x7b, 0xce,
    0xbb, 0xd4, 0xe6, 0x38, 0x95, 0x42, 0x73, 0xa0, 0x94, 0x06, 0xfb, 0xa7, 0x22, 0xaa, 0xed, 0x73,
    0xd5, 0xef, 0x4a, 0xf5, 0x91, 0xf0, 0xc8, 0x63, 0xab, 0xfe, 0x0c, 0xb4, 0x84, 0x07, 0x90, 0x88,
    0x0d, 0x1c, 0x28, 0x3b, 0x4c, 0x9b, 0xec, 0x1c, 0x0f, 0x58, 0x97, 0xe0, 0x2c, 0x3d, 0x16, 0xc8,
    0x42, 0x3b, 0xf8, 0x79, 0x40, 0x4b, 0x63, 0x09, 0x41, 0x99, 0xdd, 0x3e, 0x4d, 0xdb, 0x67, 0x9c,
    0x5e, 0xb3, 0x69, 0x22, 0xb4, 0x2d, 0xc5, 0x19, 0x5f, 0x52, 0xf8, 0xbe, 0x8b, 0x19, 0xfc, 0xa5,
];

/// READ from PES 2018 (`PES2018.exe`, image base `0x140000000`): the CS link
/// key is stored inline as 64 dword stores (`mov [rbp+0xb0..0x1ac], imm32`),
/// the second of two such runs (`0x140f4aef1`; the first, `0x140f4abb4`, is the
/// other mode's key), the order PES 2017 and PES 2019 have. The exchange key,
/// the IV and the frame layer are PES 2021's.
pub const LINK_KEY_CS_PES2018: [u8; 256] = [
    0xc0, 0x3b, 0xa3, 0xfc, 0xf2, 0xb1, 0x98, 0x8a, 0xfc, 0xc6, 0xd2, 0xaa, 0x69, 0x18, 0x08, 0x80,
    0x56, 0x3e, 0xf6, 0x02, 0x00, 0x15, 0xcf, 0x73, 0xbe, 0xc5, 0xcb, 0x69, 0x4b, 0x5b, 0x6f, 0x9c,
    0xd2, 0x4b, 0x88, 0x77, 0x82, 0x22, 0xc8, 0xff, 0xfb, 0x91, 0x29, 0xe7, 0x49, 0x29, 0x6b, 0xbc,
    0x60, 0xa8, 0x7f, 0xa3, 0x7e, 0x42, 0xd4, 0xb5, 0xc8, 0x59, 0xf6, 0xbb, 0x55, 0x53, 0x06, 0xcb,
    0x2e, 0x37, 0x7b, 0x75, 0xf7, 0x00, 0x07, 0x7d, 0x4a, 0xdf, 0x7d, 0xae, 0x97, 0xc8, 0x9c, 0x43,
    0x90, 0x34, 0x92, 0xcb, 0x42, 0x8e, 0x6a, 0xad, 0x23, 0xdf, 0x9c, 0xbb, 0x61, 0x6c, 0x01, 0x18,
    0x3d, 0x13, 0x15, 0xe7, 0x93, 0x10, 0x52, 0xc5, 0x30, 0x14, 0x96, 0xaa, 0x8b, 0x24, 0xac, 0x6c,
    0x47, 0xc9, 0x0b, 0xfe, 0x89, 0x83, 0xb1, 0xe6, 0xc0, 0xaa, 0xd3, 0xa0, 0xae, 0x42, 0x2c, 0xae,
    0x6f, 0xd1, 0x2d, 0x56, 0x5a, 0x1f, 0x3e, 0xdf, 0xcd, 0xec, 0xfa, 0x30, 0x64, 0x41, 0x71, 0xb8,
    0x5a, 0x5b, 0xe3, 0x7c, 0xd7, 0x75, 0xc9, 0x46, 0xd4, 0x72, 0xab, 0x06, 0xcf, 0x42, 0x72, 0x83,
    0x6c, 0x1e, 0xbf, 0x0e, 0x9f, 0xcd, 0xc3, 0x7d, 0xd4, 0xa8, 0xd3, 0xe5, 0xa1, 0x47, 0x98, 0x10,
    0x42, 0x7a, 0xee, 0xa3, 0x66, 0x0f, 0x36, 0xe8, 0x59, 0x3e, 0xef, 0x03, 0x8a, 0xe3, 0x2d, 0x8e,
    0x85, 0x99, 0xb9, 0x7f, 0x75, 0x65, 0x31, 0x6b, 0xdb, 0x19, 0x46, 0xd6, 0x86, 0x6d, 0xd1, 0xee,
    0x3b, 0x01, 0x51, 0x97, 0x17, 0xb7, 0x2b, 0xad, 0x63, 0x3a, 0xcc, 0xed, 0x93, 0x4b, 0x78, 0xac,
    0x9e, 0x3a, 0xb1, 0x3e, 0xa9, 0xee, 0xbf, 0x12, 0x7c, 0x45, 0x3f, 0x93, 0x4d, 0x0a, 0xc7, 0xf2,
    0x0a, 0x56, 0x1b, 0xe0, 0x63, 0x46, 0xf4, 0x54, 0x64, 0xfa, 0xce, 0x6d, 0x6f, 0x35, 0x8b, 0x22,
];

/// READ (`PES2015.exe`, 32-bit, the builder at `0xc0f9d6` stores it as 64
/// immediates at `[ebp-0x110]`; mode 0, `CS`, is the branch taken when the mode
/// is zero, `0xc0f739`; the same builder's mode 1 key, `P2P`, starts
/// `4880ab04`): the link key PES 2015's Team Play lobby opens its link under
/// (INFERRED: PES 2017's lobby does, and this image holds the same exchange
/// key, [`EXCHANGE_KEY`], at `0x1eae8c0`, and the same builder shape).
pub const LINK_KEY_CS_PES2015: [u8; 256] = [
    0x0c, 0x9a, 0xba, 0x5f, 0x41, 0x3c, 0x60, 0xbc, 0x0a, 0xe9, 0x35, 0xab, 0x89, 0x36, 0x3e, 0x54,
    0xbd, 0xd9, 0x2f, 0xdc, 0x1c, 0x62, 0xcf, 0x50, 0xeb, 0xfa, 0x8f, 0x05, 0xbb, 0xef, 0x0f, 0xcd,
    0xa9, 0x72, 0x55, 0x96, 0xf5, 0x4e, 0x47, 0x4d, 0xdc, 0x26, 0x17, 0x73, 0x38, 0xae, 0x02, 0x30,
    0x55, 0x88, 0x4c, 0x35, 0x17, 0xa6, 0x65, 0x8d, 0x22, 0x19, 0x61, 0x7a, 0x23, 0x46, 0xc1, 0xda,
    0x26, 0xb5, 0x8d, 0xc6, 0x90, 0xf8, 0xc6, 0x1f, 0x34, 0x4b, 0xdc, 0x0f, 0x20, 0x33, 0x4e, 0xe8,
    0xb1, 0x63, 0xb6, 0x91, 0x66, 0x6d, 0xcd, 0x4b, 0x72, 0x87, 0x40, 0xbd, 0xca, 0xf2, 0x84, 0x25,
    0x06, 0x90, 0xef, 0xbd, 0xdc, 0xac, 0x64, 0x3a, 0x93, 0xb8, 0xdb, 0x1b, 0xf6, 0xd0, 0x94, 0x8f,
    0x61, 0x0b, 0x01, 0x48, 0x8b, 0x01, 0xa3, 0x8f, 0x2b, 0xaa, 0x35, 0xb8, 0x32, 0x31, 0xc8, 0x63,
    0x60, 0xf2, 0x36, 0xf4, 0x0e, 0x9d, 0xaf, 0xe2, 0x8d, 0xcc, 0xb9, 0x6d, 0x75, 0x4c, 0xb3, 0x78,
    0xc7, 0x4e, 0xd2, 0xfb, 0xf8, 0xad, 0xfe, 0xad, 0x32, 0xef, 0x29, 0x1b, 0x6d, 0xb9, 0x25, 0xd8,
    0xa5, 0xef, 0xf1, 0x41, 0x9b, 0x9e, 0x0d, 0xf3, 0x13, 0x59, 0x25, 0x8a, 0x05, 0x9b, 0x22, 0xb4,
    0xcd, 0x69, 0x9c, 0xc5, 0x0f, 0x99, 0xc7, 0xd5, 0xe6, 0xf1, 0xf7, 0x32, 0xbf, 0xdf, 0xf0, 0xce,
    0x46, 0xe5, 0x16, 0xdf, 0xc4, 0x41, 0x93, 0xf3, 0x10, 0xd5, 0xa2, 0x74, 0x50, 0xed, 0x54, 0xc2,
    0xa6, 0x68, 0xc6, 0x49, 0x92, 0x4a, 0xb3, 0x42, 0x65, 0x6c, 0x02, 0x38, 0x48, 0x9b, 0x15, 0x23,
    0x23, 0xc9, 0x91, 0xfb, 0x27, 0xa5, 0x0e, 0x57, 0x12, 0x22, 0x65, 0x02, 0xdc, 0xc5, 0x4e, 0xd4,
    0x84, 0x54, 0x76, 0xa1, 0xc3, 0xf6, 0x06, 0x2c, 0xfb, 0x71, 0x5a, 0xa4, 0xf1, 0x7d, 0xc1, 0xe2,
];

/// READ (`PES2016.exe`, the builder at `0xd13006`, mode 0 as for PES 2015; the
/// exchange key is at `0x1f50020`): PES 2016's CS link key.
pub const LINK_KEY_CS_PES2016: [u8; 256] = [
    0x1f, 0x9c, 0xe8, 0xfe, 0x21, 0x42, 0x6a, 0x03, 0xba, 0x71, 0xed, 0xf8, 0x72, 0x13, 0x5f, 0x88,
    0x54, 0x8e, 0xb2, 0x4d, 0x31, 0x44, 0x42, 0x82, 0x82, 0xf5, 0x7a, 0x8a, 0x41, 0xa2, 0x35, 0x4c,
    0xef, 0x4c, 0xfe, 0xbf, 0x37, 0x16, 0x8b, 0x11, 0x9d, 0x40, 0xa3, 0x2a, 0x59, 0x8d, 0x64, 0xbc,
    0x7d, 0xfb, 0x1d, 0xae, 0xa2, 0xa1, 0xc0, 0x51, 0xc7, 0x67, 0x73, 0x37, 0x76, 0xa0, 0x8e, 0x23,
    0x10, 0x76, 0x56, 0xf4, 0x43, 0x77, 0x57, 0x35, 0x8e, 0x4f, 0x23, 0x67, 0x91, 0x82, 0x9c, 0x98,
    0xab, 0x04, 0x8e, 0x57, 0xc2, 0x2d, 0xee, 0xb6, 0xc9, 0xf3, 0x1a, 0xa0, 0x00, 0x73, 0xf5, 0xfc,
    0x02, 0x79, 0xb7, 0x47, 0x5d, 0x12, 0xe9, 0x93, 0x04, 0xf8, 0x93, 0x78, 0x9b, 0xce, 0xd1, 0x8b,
    0x53, 0xdc, 0x00, 0xcf, 0x74, 0x2e, 0x96, 0xfe, 0x90, 0xf6, 0xa9, 0x8d, 0xf9, 0xb7, 0x5d, 0xc5,
    0xc8, 0xab, 0x79, 0xcc, 0xee, 0xdb, 0x05, 0xc9, 0x66, 0x89, 0x34, 0x54, 0x22, 0x21, 0x5f, 0x8d,
    0x36, 0x70, 0x79, 0xde, 0x50, 0xd2, 0xd2, 0xe2, 0x1f, 0xa9, 0xa1, 0x9f, 0x43, 0x61, 0x1f, 0xa5,
    0xd6, 0x77, 0xb6, 0x48, 0x1a, 0x73, 0x84, 0x42, 0x7e, 0xc0, 0xb6, 0xe7, 0x5f, 0x88, 0xc6, 0xbc,
    0x3f, 0xbe, 0xd1, 0x7a, 0x00, 0xc8, 0x9f, 0xc3, 0x6c, 0x72, 0x9f, 0xbe, 0x0d, 0xc1, 0xe8, 0x0f,
    0x50, 0xc6, 0x36, 0xb5, 0x23, 0x1d, 0xe8, 0x73, 0x9a, 0x26, 0xe2, 0xcc, 0x2b, 0x01, 0x1d, 0xf8,
    0xb3, 0x2b, 0x11, 0x4d, 0xb0, 0x04, 0x45, 0x6e, 0x6c, 0xdc, 0xa7, 0xe1, 0xb1, 0x78, 0x2f, 0x25,
    0x87, 0xf1, 0xde, 0xbf, 0xd1, 0x9d, 0x96, 0x84, 0x52, 0xd9, 0x67, 0x24, 0xee, 0x97, 0x5b, 0xc3,
    0x01, 0xfe, 0xe6, 0x6e, 0xcd, 0xb8, 0x26, 0x4e, 0x6b, 0x57, 0x4c, 0x4c, 0xa1, 0x9b, 0x06, 0x71,
];

/// READ (`PES2014.exe`, 32-bit, base `0x400000`): the 10-byte key at
/// `0x1c95310`, the second of the two defaults the protocol option
/// constructor `0xe8abc0` copies into every new link's configuration
/// (`0xe8ac86`-`0xe8ac8b`; `0xe8acb0` is the one caller that builds a client's
/// configuration, the roles 1 and 2 both). The link controller keys two things
/// with it: the link cipher (`0xe8a390`, `0xe8a470`, an Arcfour with the same
/// ciphertext feedback and IV as every later client) and the XOR that hides
/// the key exchange's nonce and session key (`0xe8a730`, `0xe89710`, see
/// [`Exchange::Xor`]). The image has no other copy of these bytes and no
/// per-mode builder; the later clients' `CS` and `P2P` option names are not in
/// it. Not yet seen on the wire.
pub const LINK_KEY_CS_PES2014: [u8; 10] =
    [0x90, 0xfe, 0xd7, 0x5b, 0x36, 0x8f, 0x7d, 0x5c, 0x59, 0x69];

/// READ (`PES2014.exe` `0x1c95304`, the first default of `0xe8abc0`): the
/// 10 bytes the link's DLCP signature is taken from before a session key
/// exists (`0xe8a320` hands the configuration's first vector to the signature
/// routine `0xea2010`, `0xea1f70`). After the key exchange the signature comes
/// from the answer's signature key instead ([`Session`]).
pub const SIGNATURE_KEY_PES2014: [u8; 10] =
    [0x1d, 0xb4, 0xd8, 0x8f, 0xe3, 0x51, 0xa4, 0x16, 0xbb, 0xf9];

/// [`signature`] of [`SIGNATURE_KEY_PES2014`], `0x70`: the high nibble every
/// frame under the link key carries.
pub const SIGNATURE_LINK_PES2014: u8 = signature(&SIGNATURE_KEY_PES2014);

/// READ (`PES2014.exe`): the session key N the passive side makes. The
/// configuration's `+0x30` and `+0x38` words are both `0x10`
/// (`0xe8acb0`), and `0xe8af20` takes the signature key's length from the
/// first and `0xe9ed70` the session key's from the second (INFERRED which is
/// which: both are 16, so the answer is the same either way).
pub const SESSION_KEY_LEN_PES2014: usize = 16;

/// A link key a client may open its link under, and the client it is read
/// from, for the logs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct LinkKey {
    pub client: &'static str,
    /// The link key: 256 bytes for PES 2015 and later, 10 for PES 2014.
    pub key: &'static [u8],
    /// The DLCP frame layout this client's link uses.
    pub format: FrameFormat,
    /// How this client's key exchange carries its nonce and the session key.
    pub exchange: Exchange,
}

/// The three DLCP frame layouts the clients carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameFormat {
    /// PES 2016 and later (READ, see [`FRAME_HEADER`]): bit 7 message, bit 6
    /// zlib, six random bits, a 16-bit checksum.
    Wide,
    /// PES 2015 (READ, `PES2015.exe` decode `0x19f5d90`, checksum
    /// `0x19f5790`): a two-byte header. Byte 0 is bit 0 zlib, bit 1 message
    /// and six random bits above them; byte 1 is the complement of the
    /// byte-wise ones'-complement sum of the frame with that byte zero, so a
    /// whole frame sums to 0xff. OBSERVED 2026-10-27: PES 2015's 6-byte key
    /// exchange request (header 2, nonce 4) decrypts under its CS key to this
    /// layout and to nothing the wide layout accepts.
    Narrow,
    /// PES 2014 (READ, `PES2014.exe`, decode `0xeaecf0`, encode `0xeaeee0`):
    /// a one-byte header and no checksum. Bit 0 is zlib over the payload that
    /// follows (the header byte stays outside it), bit 1 the message flag,
    /// bits 2-3 a random number below 3 (`0xea1d80`), bits 4-7 a signature:
    /// the carried value is the 4-bit signature of the link's signature key
    /// (see [`signature`]), checked against the same on receipt (`0xea1e60`,
    /// after `0xea1ea0` clears bits 0-3). The byte is the signature the link
    /// currently expects: [`SIGNATURE_LINK_PES2014`] before the key exchange
    /// is done, the one the answer's signature key gives after.
    Signed(u8),
}

/// How a key exchange carries the active side's nonce and the passive side's
/// session key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exchange {
    /// PES 2015 and later (READ): plain RC4 under [`EXCHANGE_KEY`]; the
    /// request is the 4-byte nonce, the answer the 256-byte session key.
    Rc4,
    /// PES 2014 (READ, `0xe8a730`, `0xe8a870`, `0xe89710`, `0xe8b450`,
    /// `0xea1b40`): the link key is repeated over the data and XORed in. The
    /// request is the 4-byte nonce XOR the key's first four bytes. The answer
    /// is a session key header, `u8 n`, `n` bytes of signature key, then the
    /// session key XOR the link key repeated. The active side takes the
    /// signature key as it is and the session key after the XOR; the
    /// passive side's session key does not depend on the nonce in any way the
    /// active side checks (it never recomputes anything from its nonce, as in
    /// the later layer).
    Xor,
}

impl std::fmt::Debug for LinkKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LinkKey({})", self.client)
    }
}

/// Every client's CS link key. A link takes the first whose key opens a
/// datagram as a key exchange request of that client's own shape
/// ([`LinkKey::request_nonce`]): the frame checksum decides for PES 2015 and
/// later, so a datagram under one client's key does not open under another's
/// (a wrong key fails the 16-bit checksum, the measurement the first live
/// run's decoding rests on). PES 2014's frame has only a 4-bit signature, so
/// its request must also be exactly [`REQUEST_LEN_SIGNED`] bytes with the
/// message flag set.
pub const LINK_KEYS: &[LinkKey] = &[
    LinkKey {
        client: "PES 2021",
        key: &LINK_KEY_CS,
        format: FrameFormat::Wide,
        exchange: Exchange::Rc4,
    },
    LinkKey {
        client: "PES 2017",
        key: &LINK_KEY_CS_PES2017,
        format: FrameFormat::Wide,
        exchange: Exchange::Rc4,
    },
    LinkKey {
        client: "PES 2019",
        key: &LINK_KEY_CS_PES2019,
        format: FrameFormat::Wide,
        exchange: Exchange::Rc4,
    },
    LinkKey {
        client: "PES 2018",
        key: &LINK_KEY_CS_PES2018,
        format: FrameFormat::Wide,
        exchange: Exchange::Rc4,
    },
    LinkKey {
        client: "PES 2015",
        key: &LINK_KEY_CS_PES2015,
        format: FrameFormat::Narrow,
        exchange: Exchange::Rc4,
    },
    LinkKey {
        client: "PES 2016",
        key: &LINK_KEY_CS_PES2016,
        format: FrameFormat::Wide,
        exchange: Exchange::Rc4,
    },
    LinkKey {
        client: "PES 2014",
        key: &LINK_KEY_CS_PES2014,
        format: FrameFormat::Signed(SIGNATURE_LINK_PES2014),
        exchange: Exchange::Xor,
    },
];

/// READ (`0x142bd6dd0`, copied by `0x14205c250`; PES 2017 `0x22995a0`,
/// copied by `0x4243313`): the key the key exchange
/// hides its nonce and its session key under, with plain RC4.
pub const EXCHANGE_KEY: [u8; 16] = [
    0xa9, 0x77, 0xd3, 0x92, 0xdb, 0x0e, 0x55, 0xb9, 0x9d, 0x16, 0x41, 0xc2, 0xd4, 0xf8, 0x27, 0x39,
];

/// READ (`0x142054ee0`, `0x1420552c0`; PES 2017 `0x423bd8b`,
/// `0x423c01a`): the ciphertext-feedback IV.
pub const IV: u8 = 0xea;

/// READ (`0x1411a3470`; PES 2017 `0x35af18e`): the session key length N.
/// The PES 2021 active side accepts any answer of at least this many bytes
/// (`0x14205cb40`); PES 2017's (`0x424369c`) requires exactly this many.
pub const SESSION_KEY_LEN: usize = 256;

/// READ (`_DAT_143539090`): the DLCP header, a flag byte and the checksum.
pub const FRAME_HEADER: usize = 3;

/// DLCP flag byte: a key-exchange message.
pub const FRAME_EXCHANGE: u8 = 0x80;
/// DLCP flag byte: bytes 1.. are zlib.
pub const FRAME_ZLIB: u8 = 0x40;

/// CHOSEN: the most an inflated frame may grow to. The client's own read
/// buffers are 0x800 bytes; this only stops a hostile datagram from making
/// the server allocate without bound.
const INFLATE_LIMIT: u64 = 16 * 1024;

#[derive(Clone)]
struct Rc4 {
    s: [u8; 256],
    i: u8,
    j: u8,
}

impl Rc4 {
    fn new(key: &[u8]) -> Self {
        let mut s = [0u8; 256];
        for (n, b) in s.iter_mut().enumerate() {
            *b = n as u8;
        }
        let mut j: u8 = 0;
        for i in 0..256 {
            j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
            s.swap(i, usize::from(j));
        }
        Self { s, i: 0, j: 0 }
    }

    fn next(&mut self) -> u8 {
        self.i = self.i.wrapping_add(1);
        self.j = self.j.wrapping_add(self.s[usize::from(self.i)]);
        self.s.swap(usize::from(self.i), usize::from(self.j));
        self.s[usize::from(self.s[usize::from(self.i)].wrapping_add(self.s[usize::from(self.j)]))]
    }
}

/// Plain RC4 over `data` (READ `0x1420554a0`): what the key exchange uses.
pub fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut r = Rc4::new(key);
    data.iter().map(|b| b ^ r.next()).collect()
}

/// The per-datagram link cipher (READ: encrypt `0x142054fc0`, decrypt
/// `0x1420553a0`, reset `0x142055580`): RC4 restarted from the same key for
/// every datagram, each byte also XORed with the previous ciphertext byte,
/// the first with [`IV`].
#[derive(Clone)]
pub struct Cipher {
    initial: Rc4,
    format: FrameFormat,
}

impl Cipher {
    pub fn new(key: &[u8]) -> Self {
        Self {
            initial: Rc4::new(key),
            format: FrameFormat::Wide,
        }
    }

    /// The same cipher framing its datagrams as `format`.
    pub fn with_format(mut self, format: FrameFormat) -> Self {
        self.format = format;
        self
    }

    pub fn format(&self) -> FrameFormat {
        self.format
    }

    /// PES 2021's link cipher, which the observed datagrams are under.
    #[cfg(test)]
    pub fn link() -> Self {
        Self::new(&LINK_KEY_CS)
    }

    pub fn for_link(key: &LinkKey) -> Self {
        Self::new(key.key).with_format(key.format)
    }

    #[cfg(test)]
    pub fn encrypt(&self, plain: &[u8]) -> Vec<u8> {
        let mut r = self.initial.clone();
        let mut feedback = IV;
        plain
            .iter()
            .map(|p| {
                feedback ^= p ^ r.next();
                feedback
            })
            .collect()
    }

    /// [`Self::encrypt`] over `buf`, where it stands.
    pub fn encrypt_in_place(&self, buf: &mut [u8]) {
        let mut r = self.initial.clone();
        let mut feedback = IV;
        for b in buf {
            feedback ^= *b ^ r.next();
            *b = feedback;
        }
    }

    /// [`Self::decrypt`] over `buf`, where it stands.
    pub fn decrypt_in_place(&self, buf: &mut [u8]) {
        let mut r = self.initial.clone();
        let mut feedback = IV;
        for b in buf {
            let c = *b;
            *b = c ^ feedback ^ r.next();
            feedback = c;
        }
    }

    #[cfg(test)]
    pub fn decrypt(&self, cipher: &[u8]) -> Vec<u8> {
        let mut r = self.initial.clone();
        let mut feedback = IV;
        cipher
            .iter()
            .map(|&c| {
                let p = c ^ feedback ^ r.next();
                feedback = c;
                p
            })
            .collect()
    }
}

/// READ (`0x14205b870`): the DLCP checksum, the complement of the folded
/// ones'-complement sum of big-endian 16-bit words over the frame with bytes
/// 1 and 2 zero, an odd last byte taken as a high half.
pub fn checksum(frame: &[u8]) -> u16 {
    // Bytes 1 and 2 count as zero, so the first word is byte 0 alone and the
    // second is byte 3 alone.
    let at = |i: usize| u32::from(frame.get(i).copied().unwrap_or(0));
    let mut sum: u32 = at(0) << 8 | at(3);
    if frame.len() > 4 {
        let (words, rest) = frame[4..].as_chunks::<2>();
        for w in words {
            sum += u32::from(u16::from_be_bytes(*w));
        }
        if let [last] = rest {
            sum += u32::from(*last) << 8;
        }
    }
    sum = (sum >> 16) + (sum & 0xffff);
    sum = (sum >> 16) + (sum & 0xffff);
    !(sum as u16)
}

/// The definition [`checksum`] is the fast form of.
#[cfg(test)]
fn checksum_by_the_book(frame: &[u8]) -> u16 {
    let byte = |i: usize| {
        if i == 1 || i == 2 {
            0
        } else {
            frame.get(i).copied().unwrap_or(0)
        }
    };
    let mut sum: u32 = 0;
    for i in (0..frame.len()).step_by(2) {
        sum += u32::from(byte(i)) << 8 | u32::from(byte(i + 1));
    }
    sum = (sum >> 16) + (sum & 0xffff);
    sum = (sum >> 16) + (sum & 0xffff);
    !(sum as u16)
}

/// One DLCP frame after the link cipher: its flag byte (the zlib bit already
/// undone) and its payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub flags: u8,
    pub payload: Vec<u8>,
    /// Whether it arrived compressed, for the logs.
    pub compressed: bool,
}

impl Frame {
    pub fn is_exchange(&self) -> bool {
        self.flags & FRAME_EXCHANGE != 0
    }
}

/// Parse a decrypted datagram as a DLCP frame (READ `0x14205b5c0`), or `None`
/// when it does not checksum, which is also how a datagram under the wrong
/// key is told apart.
#[cfg(test)]
pub fn open_frame(plain: &[u8]) -> Option<Frame> {
    open_frame_owned(plain.to_vec())
}

/// [`open_frame`] for a buffer it may keep: an uncompressed frame becomes its
/// own payload without another copy.
pub fn open_frame_owned(plain: Vec<u8>) -> Option<Frame> {
    if plain.len() < FRAME_HEADER {
        return None;
    }
    let compressed = plain[0] & FRAME_ZLIB != 0;
    if !compressed {
        let carried = u16::from_be_bytes([plain[1], plain[2]]);
        if checksum(&plain) != carried {
            return None;
        }
        let flags = plain[0];
        let mut payload = plain;
        payload.drain(..FRAME_HEADER);
        return Some(Frame {
            flags,
            payload,
            compressed,
        });
    }
    let frame = if compressed {
        let mut rest = Vec::new();
        flate2::read::ZlibDecoder::new(&plain[1..])
            .take(INFLATE_LIMIT)
            .read_to_end(&mut rest)
            .ok()?;
        let mut f = Vec::with_capacity(rest.len() + 1);
        f.push(plain[0] & !FRAME_ZLIB);
        f.extend_from_slice(&rest);
        f
    } else {
        plain.to_vec()
    };
    if frame.len() < FRAME_HEADER {
        return None;
    }
    let carried = u16::from_be_bytes([frame[1], frame[2]]);
    if checksum(&frame) != carried {
        return None;
    }
    Some(Frame {
        flags: frame[0],
        payload: frame[FRAME_HEADER..].to_vec(),
        compressed,
    })
}

/// Build an uncompressed DLCP frame. `flags` carries the message bit and the
/// six random bits; the client's decoder accepts an uncompressed frame
/// whatever its size (READ), so this side never compresses.
#[cfg(test)]
pub fn seal_frame(flags: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(FRAME_HEADER + payload.len());
    f.push(flags & !FRAME_ZLIB);
    f.extend_from_slice(&[0, 0]);
    f.extend_from_slice(payload);
    let c = checksum(&f);
    f[1..3].copy_from_slice(&c.to_be_bytes());
    f
}

/// Decrypt and open a datagram under `cipher`.
pub fn open(cipher: &Cipher, datagram: &[u8]) -> Option<Frame> {
    let mut plain = datagram.to_vec();
    cipher.decrypt_in_place(&mut plain);
    match cipher.format {
        FrameFormat::Wide => open_frame_owned(plain),
        FrameFormat::Narrow => open_frame_narrow_owned(plain),
        FrameFormat::Signed(sig) => open_frame_signed_owned(plain, sig),
    }
}

/// Frame and encrypt a datagram under `cipher`.
pub fn seal(cipher: &Cipher, flags: u8, payload: &[u8]) -> Vec<u8> {
    let mut buf = frame_buffer(cipher, payload.len());
    buf.extend_from_slice(payload);
    seal_buffer(cipher, flags, buf)
}

/// An empty frame under `cipher`'s format: the header's room reserved, the
/// payload to be appended, then [`seal_buffer`]. Builds a datagram with one
/// allocation.
pub fn frame_buffer(cipher: &Cipher, payload_capacity: usize) -> Vec<u8> {
    let header = match cipher.format {
        FrameFormat::Wide => FRAME_HEADER,
        FrameFormat::Narrow => FRAME_HEADER_NARROW,
        FrameFormat::Signed(_) => FRAME_HEADER_SIGNED,
    };
    let mut buf = Vec::with_capacity(header + payload_capacity);
    buf.resize(header, 0);
    buf
}

/// Fill in the header of a [`frame_buffer`] whose payload has been appended
/// (flags, checksum) and encrypt it where it stands. The bytes are those of
/// [`seal`] with the same payload.
pub fn seal_buffer(cipher: &Cipher, flags: u8, mut buf: Vec<u8>) -> Vec<u8> {
    match cipher.format {
        FrameFormat::Wide => {
            buf[0] = flags & !FRAME_ZLIB;
            let c = checksum(&buf);
            buf[1..3].copy_from_slice(&c.to_be_bytes());
        }
        FrameFormat::Narrow => {
            let message = if flags & FRAME_EXCHANGE != 0 { 0x02 } else { 0 };
            buf[0] = message | ((flags & 0x3f) << 2);
            buf[1] = checksum_narrow(&buf);
        }
        FrameFormat::Signed(sig) => buf[0] = signed_header(sig, flags),
    }
    cipher.encrypt_in_place(&mut buf);
    buf
}

/// Bytes in a [`FrameFormat::Narrow`] header.
pub const FRAME_HEADER_NARROW: usize = 2;

/// READ (`PES2015.exe` `0x19f5790`): the byte-wise ones'-complement sum with
/// the end-around carry taken after every byte, complemented, over the frame
/// with byte 1 (the checksum itself) counted as zero.
pub fn checksum_narrow(frame: &[u8]) -> u8 {
    let mut sum: u16 = 0;
    for (i, b) in frame.iter().enumerate() {
        let b = if i == 1 { 0 } else { *b };
        sum += u16::from(b);
        sum = (sum & 0xff) + (sum >> 8);
    }
    sum = (sum & 0xff) + (sum >> 8);
    sum = (sum & 0xff) + (sum >> 8);
    !(sum as u8)
}

/// Parse a decrypted [`FrameFormat::Narrow`] datagram (READ `0x19f5d90`). The
/// flags come back in the wide layout's terms (bit 7 message, six random
/// bits) so one hub serves both.
#[cfg(test)]
pub fn open_frame_narrow(plain: &[u8]) -> Option<Frame> {
    open_frame_narrow_owned(plain.to_vec())
}

/// [`open_frame_narrow`] for a buffer it may keep.
pub fn open_frame_narrow_owned(plain: Vec<u8>) -> Option<Frame> {
    if plain.len() < FRAME_HEADER_NARROW {
        return None;
    }
    let compressed = plain[0] & 0x01 != 0;
    if !compressed {
        if checksum_narrow(&plain) != plain[1] {
            return None;
        }
        let message = if plain[0] & 0x02 != 0 {
            FRAME_EXCHANGE
        } else {
            0
        };
        let flags = message | (plain[0] >> 2);
        let mut payload = plain;
        payload.drain(..FRAME_HEADER_NARROW);
        return Some(Frame {
            flags,
            payload,
            compressed,
        });
    }
    let frame = if compressed {
        let mut rest = Vec::new();
        flate2::read::ZlibDecoder::new(&plain[1..])
            .take(INFLATE_LIMIT)
            .read_to_end(&mut rest)
            .ok()?;
        let mut f = Vec::with_capacity(rest.len() + 1);
        f.push(plain[0] & !0x01);
        f.extend_from_slice(&rest);
        f
    } else {
        plain.to_vec()
    };
    if frame.len() < FRAME_HEADER_NARROW || checksum_narrow(&frame) != frame[1] {
        return None;
    }
    let message = if frame[0] & 0x02 != 0 {
        FRAME_EXCHANGE
    } else {
        0
    };
    Some(Frame {
        flags: message | (frame[0] >> 2),
        payload: frame[FRAME_HEADER_NARROW..].to_vec(),
        compressed,
    })
}

/// Build an uncompressed [`FrameFormat::Narrow`] frame from wide-layout
/// `flags` (bit 7 message, six random bits).
#[cfg(test)]
pub fn seal_frame_narrow(flags: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(FRAME_HEADER_NARROW + payload.len());
    let message = if flags & FRAME_EXCHANGE != 0 { 0x02 } else { 0 };
    f.push(message | ((flags & 0x3f) << 2));
    f.push(0);
    f.extend_from_slice(payload);
    f[1] = checksum_narrow(&f);
    f
}

/// The nonce of a key-exchange request (READ `0x14205cc40`): a 4-byte payload
/// under plain RC4 of [`EXCHANGE_KEY`].
pub fn exchange_request_nonce(frame: &Frame) -> Option<[u8; 4]> {
    if !frame.is_exchange() || frame.payload.len() != 4 {
        return None;
    }
    rc4(&EXCHANGE_KEY, &frame.payload).try_into().ok()
}

#[cfg(test)]
/// The payload of a key-exchange request carrying `nonce`.
pub fn exchange_request_payload(nonce: [u8; 4]) -> Vec<u8> {
    rc4(&EXCHANGE_KEY, &nonce)
}

/// The payload of a key-exchange answer carrying `session_key` (READ
/// `0x14205c960`): the key under plain RC4 of [`EXCHANGE_KEY`].
pub fn exchange_answer_payload(session_key: &[u8]) -> Vec<u8> {
    rc4(&EXCHANGE_KEY, session_key)
}

#[cfg(test)]
/// The session key an answer carries, as the active side takes it (READ
/// `0x14205cb40`: at least N bytes, stored as they are).
pub fn exchange_answer_key(frame: &Frame) -> Option<Vec<u8>> {
    if !frame.is_exchange() || frame.payload.len() < SESSION_KEY_LEN {
        return None;
    }
    Some(rc4(&EXCHANGE_KEY, &frame.payload[..SESSION_KEY_LEN]))
}

/// Bytes in a [`FrameFormat::Signed`] header.
pub const FRAME_HEADER_SIGNED: usize = 1;

/// The length of a PES 2014 key exchange request on the wire: the header and
/// the 4-byte nonce.
pub const REQUEST_LEN_SIGNED: usize = FRAME_HEADER_SIGNED + 4;

/// READ (`PES2014.exe` `0xea1f70`): the 4-bit signature of a signature key,
/// in the high nibble of a byte. XOR every byte of the key together, then XOR
/// the result's two nibbles into one; the low nibble is left zero for the
/// header's flags.
pub const fn signature(key: &[u8]) -> u8 {
    let mut x = 0u8;
    let mut i = 0;
    while i < key.len() {
        x ^= key[i];
        i += 1;
    }
    ((x >> 4) ^ (x & 0x0f)) << 4
}

/// The first byte of a [`FrameFormat::Signed`] frame (READ `0xea1d80` and
/// `0xeaeee0`): the signature, a random number below 3 in bits 2-3, then the
/// message flag in bit 1. `flags` is the wide layout's (bit 7 message, six
/// random bits). The zlib bit is never set here; the hub does not compress.
fn signed_header(sig: u8, flags: u8) -> u8 {
    let message = if flags & FRAME_EXCHANGE != 0 { 0x02 } else { 0 };
    (sig & 0xf0) | (((flags & 0x3f) % 3) << 2) | message
}

/// Parse a decrypted [`FrameFormat::Signed`] datagram (READ `0xeaecf0`) whose
/// link expects signature `sig`. The flags come back in the wide layout's
/// terms (bit 7 message, the two random bits below) so one hub serves all
/// three. A wrong key gives a wrong signature nibble 15 times in 16 and is
/// otherwise told apart by the caller (a request's length, a payload that
/// parses).
#[cfg(test)]
pub fn open_frame_signed(plain: &[u8], sig: u8) -> Option<Frame> {
    open_frame_signed_owned(plain.to_vec(), sig)
}

/// [`open_frame_signed`] for a buffer it may keep.
pub fn open_frame_signed_owned(plain: Vec<u8>, sig: u8) -> Option<Frame> {
    let head = *plain.first()?;
    if head & 0xf0 != sig & 0xf0 {
        return None;
    }
    let compressed = head & 0x01 != 0;
    let message = if head & 0x02 != 0 { FRAME_EXCHANGE } else { 0 };
    let flags = message | ((head >> 2) & 0x03);
    let payload = if compressed {
        let mut rest = Vec::new();
        flate2::read::ZlibDecoder::new(&plain[FRAME_HEADER_SIGNED..])
            .take(INFLATE_LIMIT)
            .read_to_end(&mut rest)
            .ok()?;
        rest
    } else {
        let mut p = plain;
        p.drain(..FRAME_HEADER_SIGNED);
        p
    };
    Some(Frame {
        flags,
        payload,
        compressed,
    })
}

/// Build an uncompressed [`FrameFormat::Signed`] frame from wide-layout
/// `flags`.
#[cfg(test)]
pub fn seal_frame_signed(sig: u8, flags: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(FRAME_HEADER_SIGNED + payload.len());
    f.push(signed_header(sig, flags));
    f.extend_from_slice(payload);
    f
}

fn xor_repeated(key: &[u8], data: &[u8]) -> Vec<u8> {
    data.iter()
        .enumerate()
        .map(|(i, b)| b ^ key[i % key.len()])
        .collect()
}

/// What a key exchange gives a link: the session key, the frame layout the
/// link continues in, and the answer payload that carries both to the client.
pub struct Session {
    pub key: Vec<u8>,
    pub format: FrameFormat,
    pub answer: Vec<u8>,
}

impl LinkKey {
    /// The nonce of a key exchange request in `frame`, if it is one in this
    /// client's shape (READ `0x14205cc40`; PES 2014 `0xe8a730`).
    pub fn request_nonce(&self, frame: &Frame) -> Option<[u8; 4]> {
        match self.exchange {
            Exchange::Rc4 => exchange_request_nonce(frame),
            Exchange::Xor => {
                if !frame.is_exchange() || frame.payload.len() != 4 {
                    return None;
                }
                xor_repeated(self.key, &frame.payload).try_into().ok()
            }
        }
    }

    /// The payload of a request carrying `nonce`.
    #[cfg(test)]
    pub fn request_payload(&self, nonce: [u8; 4]) -> Vec<u8> {
        match self.exchange {
            Exchange::Rc4 => exchange_request_payload(nonce),
            Exchange::Xor => xor_repeated(self.key, &nonce),
        }
    }

    /// Make a session for a link that asked: a key of this side's choosing
    /// (the active side keeps whatever arrives, READ `0x14205cb40`,
    /// `0xe8b450`), and for PES 2014 a signature key beside it.
    pub fn new_session(&self, random: &mut dyn FnMut(&mut [u8])) -> Session {
        match self.exchange {
            Exchange::Rc4 => {
                let mut key = vec![0u8; SESSION_KEY_LEN];
                random(&mut key);
                let answer = exchange_answer_payload(&key);
                Session {
                    key,
                    format: self.format,
                    answer,
                }
            }
            Exchange::Xor => {
                let mut key = vec![0u8; SESSION_KEY_LEN_PES2014];
                random(&mut key);
                let mut sig_key = vec![0u8; SESSION_KEY_LEN_PES2014];
                random(&mut sig_key);
                let mut answer = vec![sig_key.len() as u8];
                answer.extend_from_slice(&sig_key);
                answer.extend_from_slice(&xor_repeated(self.key, &key));
                Session {
                    key,
                    format: FrameFormat::Signed(signature(&sig_key)),
                    answer,
                }
            }
        }
    }

    /// The session an answer in `frame` gives its active side, as the client
    /// takes it (READ `0x14205cb40`; PES 2014 `0xea1b40`, `0xe8b450`).
    #[cfg(test)]
    pub fn take_session(&self, frame: &Frame) -> Option<(Vec<u8>, FrameFormat)> {
        match self.exchange {
            Exchange::Rc4 => exchange_answer_key(frame).map(|k| (k, self.format)),
            Exchange::Xor => {
                if !frame.is_exchange() {
                    return None;
                }
                let p = &frame.payload;
                let n = usize::from(*p.first()?);
                let sig_key = p.get(1..1 + n)?;
                let masked = &p[1 + n..];
                if masked.is_empty() {
                    return None;
                }
                Some((
                    xor_repeated(self.key, masked),
                    FrameFormat::Signed(signature(sig_key)),
                ))
            }
        }
    }
}

/// Npmp flag: an acknowledgement (u32, u8) follows the flag byte.
pub const NPMP_ACK: u8 = 0x40;
/// Npmp flag: the sender asks for this datagram's sequence to be
/// acknowledged (READ: set by `0x141263d70`, rate-limited, on the send side
/// `0x142025890`; the receiver stores the sequence with its arrival time,
/// `0x14203c7b0`, and its next datagram carries [`NPMP_ACK`] with that
/// sequence and the time it held it, `0x14203c6d0`). The requester turns the
/// answer into a round-trip time (`0x14203c530`). OBSERVED about every 0.5 s
/// once a link is up.
pub const NPMP_ACK_REQUEST: u8 = 0x80;

/// The Npmp header (READ `0x14203d8b0`, `0x14203d6f0`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Npmp<'a> {
    pub seq: u32,
    pub flags: u8,
    pub ack: Option<(u32, u8)>,
    pub payload: &'a [u8],
}

pub fn parse_npmp(b: &[u8]) -> Option<Npmp<'_>> {
    if b.len() < 5 {
        return None;
    }
    let seq = u32::from_be_bytes(b[0..4].try_into().ok()?);
    let flags = b[4];
    let (ack, rest) = if flags & NPMP_ACK != 0 {
        if b.len() < 10 {
            return None;
        }
        (
            Some((u32::from_be_bytes(b[5..9].try_into().ok()?), b[9])),
            &b[10..],
        )
    } else {
        (None, &b[5..])
    };
    Some(Npmp {
        seq,
        flags,
        ack,
        payload: rest,
    })
}

/// An Npmp header with no acknowledgement, then `payload`.
#[cfg(test)]
pub fn write_npmp(seq: u32, payload: &[u8]) -> Vec<u8> {
    write_npmp_with(seq, 0, None, payload)
}

/// An Npmp header with `flags` (only [`NPMP_ACK_REQUEST`] is taken from
/// them) and, when given, the acknowledgement of a requested sequence: the
/// sequence and how long the sender held it, a byte (READ `0x14203c6d0`:
/// anything that does not fit a byte is not acknowledged at all).
#[cfg(test)]
pub fn write_npmp_with(seq: u32, flags: u8, ack: Option<(u32, u8)>, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(10 + payload.len());
    write_npmp_header(&mut out, seq, flags, ack);
    out.extend_from_slice(payload);
    out
}

/// The header [`write_npmp_with`] puts before its payload.
pub fn write_npmp_header(out: &mut Vec<u8>, seq: u32, flags: u8, ack: Option<(u32, u8)>) {
    out.extend_from_slice(&seq.to_be_bytes());
    out.push((flags & NPMP_ACK_REQUEST) | if ack.is_some() { NPMP_ACK } else { 0 });
    if let Some((s, held)) = ack {
        out.extend_from_slice(&s.to_be_bytes());
        out.push(held);
    }
}

/// lltcp unit flag: data items follow.
pub const UNIT_ITEMS: u8 = 0x02;
/// lltcp unit flag: part B follows. Its layout is unread
/// (`0x142058380`/`0x142057f20`).
pub const UNIT_PART_B: u8 = 0x01;

/// One reliable item: the sequence of its first message and the messages it
/// holds, each message taking one sequence number (OBSERVED, ninth live run:
/// a client resent a 15-message item 0 as an item starting at 1 holding its
/// messages 2-15, and acknowledged a 15-message item with 15). Messages are each at most 255 bytes and never empty (READ `0x1420559b0`,
/// `0x142055c50`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub seq: u32,
    pub messages: Vec<Vec<u8>>,
}

/// One stream's unit of an lltcp payload (READ `0x1420507b0`, `0x14204f0f0`,
/// `0x1420574d0`, parse `0x1420506b0`, `0x1420511a0`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    pub stream: u8,
    /// The high nibble of the second byte. OBSERVED equal to the stream id
    /// in every unit of the run; what sets it on the client (`0x14204f230`)
    /// is not read, so this side mirrors the stream id.
    pub kind: u8,
    /// The next message sequence the sender expects on this stream.
    pub ack: u32,
    pub items: Vec<Item>,
}

/// Why an lltcp payload did not parse to the end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnitError {
    Truncated,
    /// A unit with part B, whose layout is unread, so nothing after it can be
    /// found. The units before it are returned.
    PartB {
        stream: u8,
    },
    /// A message of zero bytes inside an item.
    EmptyMessage,
}

/// Parse an lltcp payload into its units. On [`UnitError::PartB`] the units
/// parsed before it are still returned.
pub fn parse_units(mut b: &[u8]) -> (Vec<Unit>, Option<UnitError>) {
    let mut units = Vec::new();
    while !b.is_empty() {
        if b.len() < 6 {
            return (units, Some(UnitError::Truncated));
        }
        let stream = b[0] >> 4;
        let kind = b[1] >> 4;
        let flags = b[1] & 0x0f;
        let ack = u32::from_be_bytes([b[2], b[3], b[4], b[5]]);
        b = &b[6..];
        let mut items = Vec::new();
        if flags & UNIT_ITEMS != 0 {
            let Some((&count, rest)) = b.split_first() else {
                return (units, Some(UnitError::Truncated));
            };
            b = rest;
            for _ in 0..=count {
                if b.len() < 6 {
                    return (units, Some(UnitError::Truncated));
                }
                let seq = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
                let len = usize::from(u16::from_be_bytes([b[4], b[5]])) + 1;
                b = &b[6..];
                if b.len() < len {
                    return (units, Some(UnitError::Truncated));
                }
                let (mut body, rest) = b.split_at(len);
                b = rest;
                let mut messages = Vec::new();
                while let Some((&n, rest)) = body.split_first() {
                    let n = usize::from(n);
                    if n == 0 {
                        return (units, Some(UnitError::EmptyMessage));
                    }
                    if rest.len() < n {
                        return (units, Some(UnitError::Truncated));
                    }
                    messages.push(rest[..n].to_vec());
                    body = &rest[n..];
                }
                items.push(Item { seq, messages });
            }
        }
        units.push(Unit {
            stream,
            kind,
            ack,
            items,
        });
        if flags & UNIT_PART_B != 0 {
            return (units, Some(UnitError::PartB { stream }));
        }
    }
    (units, None)
}

/// Append `unit` to `out`. Items must hold at least one message, each of 1
/// to 255 bytes, and a unit at most 256 items; callers keep to that.
#[cfg(test)]
pub fn write_unit(out: &mut Vec<u8>, unit: &Unit) {
    out.push(unit.stream << 4);
    let flags = if unit.items.is_empty() { 0 } else { UNIT_ITEMS };
    out.push(unit.kind << 4 | flags);
    out.extend_from_slice(&unit.ack.to_be_bytes());
    if !unit.items.is_empty() {
        out.push((unit.items.len() - 1) as u8);
        for item in &unit.items {
            out.extend_from_slice(&item.seq.to_be_bytes());
            let len: usize = item.messages.iter().map(|m| 1 + m.len()).sum();
            out.extend_from_slice(&((len - 1) as u16).to_be_bytes());
            for m in &item.messages {
                out.push(m.len() as u8);
                out.extend_from_slice(m);
            }
        }
    }
}

/// Clltcp control flags, one byte per message on stream 0 (READ
/// `0x142045f20`, state handlers `0x142045970`-`0x142045d80`).
pub mod clltcp {
    pub const SYN: u8 = 0x80;
    pub const FIN: u8 = 0x40;
    /// Handled by none of the states read; RST-like.
    pub const RST: u8 = 0x20;
    pub const ACK: u8 = 0x10;
    pub const KEEPALIVE_REQUEST: u8 = 0x08;
    pub const KEEPALIVE_RESPONSE: u8 = 0x04;
}

/// The stream the clltcp handshake runs on (OBSERVED: the client's SYN came on
/// stream 0 in every attempt of the run).
pub const CONNECTION_STREAM: u8 = 0;

/// READ (`0x142004410`, `mov al,5`): the msp port `CsClientSession` opens.
/// A port is the lltcp stream of the same number (READ: `0x142042ff0` sends
/// a port's data through the lltcp send `0x14202f7b0` with the port as the
/// stream id; `0x142004420` accepts ports 5-15).
pub const MSP_PORT: u8 = 5;

/// The lltcp stream that opens and closes ports (READ: the domain update
/// `0x142043364` runs the port controller at `+0x188` over stream 1 once the
/// connection is up, receive `0x142040cf0` -> `0x14203b0a0`, send
/// `0x142040e90` -> `0x14203b4c0`). OBSERVED: `80 05` on stream 1 right after
/// the clltcp ACK, and `40 05` when the client gives up about 20 s later.
pub const PORT_STREAM: u8 = 1;

/// A port-control message: one flag byte and the port (READ, encoder
/// `0x142051770`; the flag bits are indices 0-3 written as 0x80, 0x40, 0x20,
/// 0x10).
pub mod port {
    /// Open (index 0). Received alone on a passive side it creates the port
    /// in state 1 (`0x14203b1b0`).
    pub const SYN: u8 = 0x80;
    /// Close (index 1, `0x14203af30`): a passive side answers FIN|ACK
    /// (`0x14203b2f0` with index 1 and 3).
    pub const FIN: u8 = 0x40;
    /// Reset (index 2): what the controller sends on a protocol error
    /// (`0x14203b5c0`).
    pub const RST: u8 = 0x20;
    /// Index 3. With SYN it moves an opening port from state 0 to 2, open
    /// (`0x14203aea0`); with FIN it removes a closing one.
    pub const ACK: u8 = 0x10;

    /// The validity check of `0x14203aba0`: SYN not with FIN or RST, FIN not
    /// with RST, RST alone, ACK not with RST.
    pub fn valid(flags: u8) -> bool {
        let (syn, fin, rst, ack) = (
            flags & SYN != 0,
            flags & FIN != 0,
            flags & RST != 0,
            flags & ACK != 0,
        );
        !(syn && (fin || rst))
            && !(fin && rst)
            && !(rst && (syn || fin || ack))
            && flags & 0x0f == 0
    }
}

/// READ (`0x142005710`): one member list entry. `node` 0-31.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Member {
    /// The receiving client itself (bit 7 clear).
    Myself(u8),
    /// The server (bits 7 and 6).
    Server(u8),
    /// Another member (bit 7 alone).
    Other(u8),
}

pub fn member_list(entries: &[Member]) -> Vec<u8> {
    entries
        .iter()
        .map(|m| match *m {
            Member::Myself(n) => n & 0x1f,
            Member::Server(n) => 0xc0 | (n & 0x1f),
            Member::Other(n) => 0x80 | (n & 0x1f),
        })
        .collect()
}

#[cfg(test)]
pub fn parse_member_list(b: &[u8]) -> Vec<Member> {
    b.iter()
        .map(|&e| match e >> 6 {
            0 | 1 => Member::Myself(e & 0x1f),
            3 => Member::Server(e & 0x1f),
            _ => Member::Other(e & 0x1f),
        })
        .collect()
}

/// Reassemble the records in one data-port item. OBSERVED (third live run,
/// port 15): the first message starts with a u16 BE of 0x4000 plus the
/// record's length, then data; each further message starts with one byte of
/// 0x80 plus the data it carries; the messages are at most 16 bytes. 15
/// messages, `40dd` then thirteen `8f` and one `8c`, carried 221 bytes, which
/// is 0xdd. INFERRED framing; where the client builds it is not read (below
/// the port send `0x142042ff0`, in the lltcp stream write `0x142039340`).
/// The relay forwards items verbatim and uses this only to log what went by.
pub fn port_records(messages: &[Vec<u8>]) -> Vec<Vec<u8>> {
    let mut r = Reassembler::default();
    messages.iter().filter_map(|m| r.push(m)).collect()
}

/// Port-record reassembly across items: feed each lltcp message of a data
/// port in order, get each record when its last piece arrives.
#[derive(Debug, Default, Clone)]
pub struct Reassembler {
    current: Option<(usize, Vec<u8>)>,
}

impl Reassembler {
    pub fn push(&mut self, m: &[u8]) -> Option<Vec<u8>> {
        if m.len() >= 2 && m[0] & 0xc0 == 0x40 {
            let total = usize::from(u16::from_be_bytes([m[0], m[1]]) & 0x3fff);
            self.current = Some((total, m[2..].to_vec()));
        } else if let (Some((_, data)), Some((&h, rest))) = (self.current.as_mut(), m.split_first())
        {
            if h & 0x80 != 0 {
                data.extend_from_slice(rest);
            }
        }
        let (total, data) = self.current.as_ref()?;
        if data.len() < *total {
            return None;
        }
        let record = data[..*total].to_vec();
        self.current = None;
        Some(record)
    }
}

/// Split a record into lltcp messages the way the client's multiplay layer
/// does (OBSERVED, the
/// client's 221-byte record): 16-byte messages, the first a u16 of 0x4000
/// plus the record length then 14 bytes, the rest one byte of 0x80 plus the
/// count then up to 15 bytes.
#[cfg_attr(not(test), allow(dead_code))]
pub fn frame_record(record: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let head = record.len().min(14);
    let mut first = (0x4000u16 | (record.len() as u16 & 0x3fff))
        .to_be_bytes()
        .to_vec();
    first.extend_from_slice(&record[..head]);
    out.push(first);
    for chunk in record[head..].chunks(15) {
        let mut m = vec![0x80 | chunk.len() as u8];
        m.extend_from_slice(chunk);
        out.push(m);
    }
    out
}

/// How a data port carries node addresses, by the mode the game opened it
/// with (OBSERVED, run-11 and run-13 traces of `0x141ff8f30`: port 14 mode
/// 1; ports 10, 12 and 15 mode 2; ports 9, 11 and 13 mode 0, opened when
/// the match loads). READ (`0x141ff97a0`): a client reads every port not in mode 0
/// through the msp header, taking the source node from the bit-14 field;
/// a message without bit 14 is dropped. READ (`0x141ff9b10`): in mode 1 a
/// client's send to a member carries bit 15 and the member's node.
/// OBSERVED: the client's records on port 15 carry no header (its mode-2
/// sends do not go through `0x141ff9b10`; no `[CSSEND]` in the trace).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortMode {
    /// Mode 1: client records start with an msp header naming the peer.
    Addressed,
    /// Mode 2: client records carry no header and go to every member.
    Shared,
    /// Port 9 (mode 0): the in-match command stream, which a client in the
    /// SC role reads only as frames the server built ([`lockstep_frame`]).
    Lockstep,
}

pub fn port_mode(port: u8) -> Option<PortMode> {
    match port {
        14 => Some(PortMode::Addressed),
        10 | 12 | 15 => Some(PortMode::Shared),
        9 => Some(PortMode::Lockstep),
        // Mode 0 (9, 11, 13): a client's read reports itself as the source
        // and its sends may only name itself (READ `0x141ff97a0`,
        // `0x141ff9b10`), so nothing on them names a peer. No data has been
        // seen on them; the relay keeps forwarding such items verbatim.
        _ => None,
    }
}

/// The client name of PES 2014's link ([`LINK_KEYS`]).
pub const CLIENT_PES2014: &str = "PES 2014";

/// [`port_mode`] for a link of `client`.
///
/// PES 2014 sets each port's mode where it opens the match and room ports
/// (READ, `PES2014.exe`: the Team Play room's opener `0xad8bd9` and the match
/// opener `0xae9626`, each a per-title branch on the session type, 0 being
/// `CS` by the strings `0x1befedc`/`0x1befee4`; the mode is the first dword
/// of the channel spec `0xad0d80` fills and `0xaed410` switches on, 0 to 3).
/// For a `CS` session: port 10 mode 1, port 11 mode 2, port 7 mode 0, port 8
/// mode 2, port 9 mode 2, port 13 mode 0. What the modes do is READ in the
/// same client: send to a node `0xaec7d0` (mode 0 raw and only to itself,
/// mode 1 behind an msp header naming the destination), broadcast
/// `0xaec7b0` (mode 2 or 3 only, raw), read `0xaec810` (mode 0 raw and
/// attributed to the client itself, any other mode through the msp header,
/// which must carry a source). So ports 8, 9 and 11 are [`PortMode::Shared`]
/// and port 10 is [`PortMode::Addressed`]. Port 7 is the server-built
/// lockstep stream (as PES 2017's port 9), port 13 stays verbatim and port 9
/// is not a lockstep stream here.
/// OBSERVED: the room layer's documents on port 11 (a `u16` length, one JSON
/// document and a newline, no msp header) and the match load's first items on
/// port 8 (`34010000...` from one node, `04000000` from the other) were sent
/// raw; treating port 11 as mode 0 left both clients resending
/// `CMD_READY_FLAG` for minutes. Other ports are as [`port_mode`].
pub fn port_mode_for(client: &str, port: u8) -> Option<PortMode> {
    if client == CLIENT_PES2014 {
        match port {
            8 | 9 | 11 => return Some(PortMode::Shared),
            10 => return Some(PortMode::Addressed),
            // READ: port 7 is the match's command stream (the decoder
            // `FUN_017eebc0`); a mode 0 channel in the `CS` session type
            // accepts a message only as a server-built frame whose first byte
            // is `node << 3` (the parser `FUN_00aeeed0` takes `byte >> 3` as the
            // source and the rest as the commands), the same layout as
            // [`lockstep_frame`]. Port 13 is never read by the client.
            7 => return Some(PortMode::Lockstep),
            13 => return None,
            _ => {}
        }
    }
    port_mode(port)
}

/// CHOSEN: the player mask the relay puts on a node's commands: list
/// position 0 alone, the mask the traced client gave its own first packet
/// (`[TX9] mask=80`, run 17). Each human of a co-op match is one node with
/// one player.
pub const LOCKSTEP_MASK: u8 = 0x80;

/// One port-9 command packet as a client in the SC role (role 0) reads it.
///
/// READ: the reader (`0x141244740`, role-0 paths A and D) passes every port-9
/// message through the frame parser (`0x14125b180`) and drops it unless that
/// yields a frame; the frame's node becomes the packet's source, which picks
/// the player list it is applied to (`0x142177340`, table at
/// `MatchOnlineSession+0x7d0`). The frame is serialised by `0x14125b3a0`: one
/// byte of `node << 3 | mask >> 5`, then the command bytes; the parser
/// (`0x14125b200`) reads node = byte >> 3, mask = byte << 5, commands = the
/// rest (not empty). A client's own
/// sends go out unframed (`0x141244e80` clears the mask while its frame table
/// is empty), which is why the relay must build the frame. OBSERVED (run 17):
/// the peer's unframed `80` never reached the command receiver.
pub fn lockstep_frame(node: u8, commands: &[u8]) -> Vec<u8> {
    let mut out = vec![(node & 0x1f) << 3 | LOCKSTEP_MASK >> 5];
    out.extend_from_slice(commands);
    out
}

/// The header a server puts on a record it delivers: bit 14 and the source
/// node in bits 4-8 (READ `0x141ff97a0` with `0x1420051e0`).
pub fn source_header(node: u8) -> [u8; 2] {
    (0x4000u16 | (u16::from(node & 0x1f) << 4)).to_be_bytes()
}

/// The `msgid` of a record that is a zlib-compressed MessagePack map, as the
/// observed `CMD_REVISION_CHECK` is. For logs only.
pub fn record_msgid(record: &[u8]) -> Option<String> {
    let mut plain = Vec::new();
    flate2::read::ZlibDecoder::new(record)
        .take(INFLATE_LIMIT)
        .read_to_end(&mut plain)
        .ok()?;
    let at = plain.windows(6).position(|w| w == b"\xa5msgid")? + 6;
    let (len, start) = match *plain.get(at)? {
        b @ 0xa0..=0xbf => (usize::from(b & 0x1f), at + 1),
        0xd9 => (usize::from(*plain.get(at + 1)?), at + 2),
        _ => return None,
    };
    String::from_utf8(plain.get(start..start + len)?.to_vec()).ok()
}

/// READ (`_DAT_143539020`): the shortest msp data message, its header.
#[cfg_attr(not(test), allow(dead_code))]
pub const MSP_HEADER: usize = 2;

/// The u16 header of an msp data message (READ `0x1420051e0`,
/// `0x142005390`): bit 15 and bits 9-13 the source node, bit 14 and bits 4-8
/// the destination node. OBSERVED not on the data ports of a CS session
/// ([`port_records`]); where msp uses it is not read, so the relay does not.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MspHeader {
    pub source: Option<u8>,
    pub destination: Option<u8>,
}

#[cfg_attr(not(test), allow(dead_code))]
impl MspHeader {
    pub fn parse(b: &[u8]) -> Option<Self> {
        if b.len() < MSP_HEADER {
            return None;
        }
        let h = u16::from_be_bytes([b[0], b[1]]);
        Some(Self {
            source: (h & 0x8000 != 0).then_some(((h >> 9) & 0x1f) as u8),
            destination: (h & 0x4000 != 0).then_some(((h >> 4) & 0x1f) as u8),
        })
    }

    pub fn encode(self) -> [u8; 2] {
        let mut h: u16 = 0;
        if let Some(s) = self.source {
            h |= (u16::from(s & 0x1f) | 0x40) << 9;
        }
        if let Some(d) = self.destination {
            h |= (u16::from(d & 0x1f) | 0x400) << 4;
        }
        h.to_be_bytes()
    }
}

#[cfg(test)]
pub(crate) mod tests {

    /// A cheap deterministic byte stream.
    fn noise(len: usize, mut x: u32) -> Vec<u8> {
        (0..len)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn the_fast_checksum_is_the_definition() {
        for len in 0..400 {
            for seed in 0..4 {
                let frame = noise(len, seed * 7 + len as u32);
                assert_eq!(checksum(&frame), checksum_by_the_book(&frame), "{len}");
            }
        }
        let ones = vec![0xff; 70_000];
        assert_eq!(checksum(&ones), checksum_by_the_book(&ones));
    }

    #[test]
    fn a_buffer_sealed_in_place_is_the_datagram_seal_made() {
        for key in LINK_KEYS {
            let cipher = Cipher::for_link(key);
            for len in [0usize, 1, 5, 6, 99, 100, 1100] {
                let payload = noise(len, len as u32);
                for flags in [0x05u8, 0x80, 0x3f, 0xbf] {
                    let frame = match cipher.format() {
                        FrameFormat::Wide => seal_frame(flags, &payload),
                        FrameFormat::Narrow => seal_frame_narrow(flags, &payload),
                        FrameFormat::Signed(sig) => seal_frame_signed(sig, flags, &payload),
                    };
                    let by_copies = cipher.encrypt(&frame);
                    assert_eq!(seal(&cipher, flags, &payload), by_copies);
                    let mut buf = frame_buffer(&cipher, payload.len());
                    buf.extend_from_slice(&payload);
                    assert_eq!(seal_buffer(&cipher, flags, buf), by_copies);
                    let opened = open(&cipher, &by_copies).expect("opens");
                    assert_eq!(opened.payload, payload);
                    let mut in_place = by_copies.clone();
                    cipher.decrypt_in_place(&mut in_place);
                    assert_eq!(in_place, cipher.decrypt(&by_copies));
                }
            }
        }
    }

    use super::*;

    pub(crate) fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    // OBSERVED, the first live run through the forwarding relay (2026-10-01):
    // datagrams of its first attempt, as the relay logged them.
    /// Client B's key-exchange request.
    const B_REQUEST: &str = "e814548f1a6aff";
    /// Client A's key-exchange request.
    const A_REQUEST: &str = "c093578d4cb884";
    /// B's answer to A's request: the session key of that link.
    const B_ANSWER: &str = "e132f38ae1915fef07045d40151e514034a8896a51270966370dd25806cb31d17060e056b78c8d5d306a338ca3833d8c66a1b866418b109a1327f24e2d5150b07e27aa49b8e9bafd667857bcb5156b69bcfc76fbc51cfabf4a54217b5430f2d2d2f269cb43534c5e0eda2f31ce4f0d5cfcaee43cdf10c0bd10f2623a1f2b426fff269a37d2e2b1782ea60bc2f5e20becb6a38c5c0345118517e60ac7fa32a7eb59752f07b6f1e2ffb5c658aea0ded9b2bf174b55a7c089ac332d5bc416f2d51aba0dd3dcf8a20ea9a0b8a5dce68dd4f8af7ae4fc10744ecf37f4cd5bf18f240955343d24eef2a799ce27dc250eba1dbf284f29f8b047064ce1fdc2d5337c7f4ee67a67";
    /// A's first datagram under the session key: Npmp 0, acknowledgements
    /// only, compressed (17 bytes on the wire for a 20-byte frame).
    const A_FIRST: &str = "dff72068a183179b2e94c8925d258fc1d9";
    /// A's Npmp 2, acknowledgements only, uncompressed.
    const A_ACKS: &str = "ba39db4871cd5ad766d8c4ba751308578fddd1be";
    /// A's clltcp SYN, zlib-compressed on the wire.
    const A_SYN: &str = "f6de0991d7a8fdb0c1b76bd5deb8b477237c721ffdfd458317a144";
    /// B's clltcp SYN, also compressed.
    const B_SYN: &str = "e5cd1ac284f5a0ed9c267c0e4d274cc3d359753af89c24c57d1a17f3";

    /// What the hub asks of a datagram under `key`: that it open and be a
    /// request in that client's shape.
    fn as_request(key: &LinkKey, datagram: &[u8]) -> Option<[u8; 4]> {
        let frame = open(&Cipher::for_link(key), datagram)?;
        key.request_nonce(&frame)
    }

    fn session_key() -> Vec<u8> {
        let answer =
            open(&Cipher::link(), &hex(B_ANSWER)).expect("the answer checksums under the link key");
        exchange_answer_key(&answer).expect("an answer carries a key")
    }

    /// The two clients' CS link keys are not interchangeable: the observed
    /// PES 2021 requests do not open under PES 2017's key, and a request
    /// built under PES 2017's opens only under its own.
    #[test]
    fn a_request_opens_only_under_its_own_clients_link_key() {
        let pes2017 = Cipher::for_link(&LINK_KEYS[1]);
        for observed in [A_REQUEST, B_REQUEST] {
            assert!(open(&Cipher::link(), &hex(observed)).is_some());
            assert!(open(&pes2017, &hex(observed)).is_none());
        }
        for nonce in [
            [0, 0, 0, 0],
            [0xda, 0xd5, 0x2c, 0xb9],
            [1, 2, 3, 4],
            [0xff; 4],
        ] {
            for b0 in [0x80, 0x93, 0xbf] {
                let request = seal(&pes2017, b0, &exchange_request_payload(nonce));
                assert_eq!(request.len(), 7, "7 bytes on the wire, as PES 2021's");
                let frame = open(&pes2017, &request).expect("opens under its own key");
                assert_eq!(exchange_request_nonce(&frame), Some(nonce));
                assert!(
                    open(&Cipher::link(), &request).is_none(),
                    "nonce {nonce:?} flags {b0:#x}"
                );
            }
        }
    }

    /// PES 2015's and PES 2016's keys are READ from their images (mode 0 of the
    /// link key builder), so a request built under one opens under it alone.
    #[test]
    fn a_pes2015_or_pes2016_request_opens_only_under_its_own_link_key() {
        let keys: Vec<&LinkKey> = LINK_KEYS.iter().collect();
        for client in ["PES 2015", "PES 2016"] {
            let own = keys.iter().find(|k| k.client == client).expect("listed");
            let cipher = Cipher::for_link(own);
            for nonce in [[0, 0, 0, 0], [1, 2, 3, 4], [0xff; 4]] {
                for b0 in [0x80, 0x93, 0xbf] {
                    let request = seal(&cipher, b0, &exchange_request_payload(nonce));
                    assert_eq!(
                        request.len(),
                        if client == "PES 2015" { 6 } else { 7 },
                        "{client}"
                    );
                    let frame = open(&cipher, &request).expect("opens under its own key");
                    assert_eq!(exchange_request_nonce(&frame), Some(nonce));
                    for other in keys.iter().filter(|k| k.client != client) {
                        assert!(
                            as_request(other, &request).is_none(),
                            "{client} request opened under {}",
                            other.client
                        );
                    }
                }
            }
        }
    }

    /// OBSERVED 2026-10-27, two retail PES 2015 clients in a Team Play room:
    /// the key exchange requests, 6 bytes each, which no wide-layout key
    /// opened. Client A resent the same nonce with new random bits (its
    /// first, second and fourth datagrams below); B asked once.
    #[test]
    fn pes2015_requests_open_in_the_narrow_layout_under_its_own_key() {
        let own = LINK_KEYS.iter().find(|k| k.client == "PES 2015").unwrap();
        assert_eq!(own.format, FrameFormat::Narrow);
        let cipher = Cipher::for_link(own);
        let mut nonces = Vec::new();
        for observed in [
            "7ae7e421a33f",
            "0a474481039f",
            "2a878441c35f",
            "dae7e421a33f",
            "363cdaccf3cf",
        ] {
            let frame = open(&cipher, &hex(observed)).expect("opens under PES 2015's key");
            assert!(frame.is_exchange(), "{observed}");
            assert!(!frame.compressed);
            nonces.push(exchange_request_nonce(&frame).expect("a 4-byte payload"));
            for other in LINK_KEYS.iter().filter(|k| k.client != "PES 2015") {
                assert!(
                    as_request(other, &hex(observed)).is_none(),
                    "{observed} opened under {}",
                    other.client
                );
            }
        }
        assert_eq!(nonces[0], nonces[1]);
        assert_eq!(nonces[0], nonces[2]);
        assert_eq!(nonces[0], nonces[3]);
        assert_ne!(nonces[0], nonces[4]);
    }

    #[test]
    fn narrow_frames_round_trip_and_reject_a_flipped_byte() {
        for payload in [&b""[..], b"\x01", b"abc", &[0xff; 300]] {
            for flags in [0x00, FRAME_EXCHANGE | 0x2a, 0x3f] {
                let frame = seal_frame_narrow(flags, payload);
                assert_eq!(frame.len(), FRAME_HEADER_NARROW + payload.len());
                let opened = open_frame_narrow(&frame).expect("its own checksum");
                assert_eq!(opened.payload, payload);
                assert_eq!(opened.flags, flags & (FRAME_EXCHANGE | 0x3f));
                assert_eq!(opened.is_exchange(), flags & FRAME_EXCHANGE != 0);
                let mut bad = frame.clone();
                let last = bad.len() - 1;
                bad[last] ^= 0x10;
                assert!(open_frame_narrow(&bad).is_none());
            }
        }
        assert!(
            open_frame_narrow(&[0x02]).is_none(),
            "shorter than a header"
        );
    }

    #[test]
    fn a_pes2019_request_opens_only_under_its_own_link_key() {
        // OBSERVED 2026-10-22: the first 7-byte datagrams of two PES 2019
        // clients, sent to a relay that answered `SC`.
        let pes2019 = Cipher::for_link(&LINK_KEYS[2]);
        for observed in [
            "fd983f13bbe4f3",
            "c45a503079df9a",
            "cbaca6c68f296c",
            "c25a503079df9a",
            "dc4a402069cf8a",
        ] {
            let frame = open(&pes2019, &hex(observed)).expect("opens under its own key");
            assert!(frame.is_exchange());
            assert!(open(&Cipher::link(), &hex(observed)).is_none());
            assert!(open(&Cipher::for_link(&LINK_KEYS[1]), &hex(observed)).is_none());
        }
    }

    /// READ (`PES2014.exe` `0xea1f70`, `0xe8abc0`): the signature of the
    /// link's signature key, by hand. The bytes XOR to `0xbc`, whose nibbles
    /// `b` and `c` XOR to `7`.
    #[test]
    fn pes2014_signature_is_the_xor_of_the_key_folded_to_a_nibble() {
        assert_eq!(signature(&SIGNATURE_KEY_PES2014), 0x70);
        assert_eq!(signature(&SIGNATURE_KEY_PES2014), SIGNATURE_LINK_PES2014);
        assert_eq!(signature(&[]), 0);
        assert_eq!(signature(&[0xab]), 0x10);
        assert_eq!(signature(&[0x12, 0x34]), 0x40);
        assert_eq!(signature(&[0x55, 0x55]), 0);
    }

    fn pes2014() -> &'static LinkKey {
        LINK_KEYS
            .iter()
            .find(|k| k.client == "PES 2014")
            .expect("listed")
    }

    /// A key exchange request by hand from the READ layout: the nonce XOR the
    /// link key's first four bytes, behind one header byte holding the link
    /// signature `7`, a random number of 0 in bits 2-3 and the message flag.
    #[test]
    fn pes2014_request_is_five_bytes_by_the_read_layout() {
        let key = pes2014();
        assert_eq!(key.format, FrameFormat::Signed(0x70));
        let nonce = [1, 2, 3, 4];
        let payload = key.request_payload(nonce);
        assert_eq!(payload, [0x91, 0xfc, 0xd4, 0x5f]);
        let plain = seal_frame_signed(0x70, FRAME_EXCHANGE, &payload);
        assert_eq!(plain, [0x72, 0x91, 0xfc, 0xd4, 0x5f]);
        let cipher = Cipher::for_link(key);
        let wire = cipher.encrypt(&plain);
        assert_eq!(wire.len(), REQUEST_LEN_SIGNED);
        assert_eq!(seal(&cipher, FRAME_EXCHANGE, &payload), wire);
        let frame = open(&cipher, &wire).expect("opens under its own key");
        assert!(frame.is_exchange());
        assert!(!frame.compressed);
        assert_eq!(key.request_nonce(&frame), Some(nonce));
        for other in LINK_KEYS.iter().filter(|k| k.client != "PES 2014") {
            assert!(as_request(other, &wire).is_none(), "{}", other.client);
        }
    }

    /// Every nonce and every random value the client can put in bits 2-3
    /// (0 to 2) is a request; a request the sender did not sign with the link
    /// signature is not.
    #[test]
    fn pes2014_requests_carry_the_link_signature_and_nothing_else_opens() {
        let key = pes2014();
        let cipher = Cipher::for_link(key);
        for nonce in [[0; 4], [0xff; 4], [0xda, 0xd5, 0x2c, 0xb9], [9, 8, 7, 6]] {
            for random in 0..3u8 {
                let payload = key.request_payload(nonce);
                let wire = seal(&cipher, FRAME_EXCHANGE | random, &payload);
                let plain = cipher.decrypt(&wire);
                assert_eq!(plain[0] & 0xf0, 0x70);
                assert_eq!((plain[0] >> 2) & 3, random);
                assert_eq!(plain[0] & 3, 2, "message flag, no zlib");
                let frame = open(&cipher, &wire).expect("opens");
                assert_eq!(key.request_nonce(&frame), Some(nonce));
            }
        }
        let payload = key.request_payload([1, 2, 3, 4]);
        let wrong = Cipher::for_link(key).with_format(FrameFormat::Signed(0x30));
        let wire = seal(&wrong, FRAME_EXCHANGE, &payload);
        assert!(open(&cipher, &wire).is_none(), "signature 3 is not 7");
        let plain = seal_frame_signed(0x70, 0, &payload);
        let data = cipher.encrypt(&plain);
        let frame = open(&cipher, &data).expect("opens");
        assert!(!frame.is_exchange());
        assert_eq!(key.request_nonce(&frame), None, "not a message");
    }

    /// The passive side's answer, taken as the client takes it
    /// (`0xea1b40`, `0xe8b450`): the signature key as sent, the session key
    /// after the XOR with the link key. Then the two ends speak the signed
    /// layout with the signature the signature key gives.
    #[test]
    fn pes2014_answer_gives_both_ends_the_same_session() {
        let key = pes2014();
        let mut n = 0u8;
        let mut counter = |b: &mut [u8]| {
            for x in b.iter_mut() {
                n = n.wrapping_add(7);
                *x = n;
            }
        };
        let session = key.new_session(&mut counter);
        assert_eq!(session.key.len(), 16);
        assert_eq!(session.answer.len(), 1 + 16 + 16, "[n][signature key][key]");
        assert_eq!(session.answer[0], 16);
        let sig_key = &session.answer[1..17];
        assert_eq!(session.format, FrameFormat::Signed(signature(sig_key)));
        let masked = &session.answer[17..];
        for (i, b) in masked.iter().enumerate() {
            assert_eq!(*b, session.key[i] ^ LINK_KEY_CS_PES2014[i % 10]);
        }

        let link = Cipher::for_link(key);
        let wire = seal(&link, FRAME_EXCHANGE | 1, &session.answer);
        assert_eq!(wire.len(), FRAME_HEADER_SIGNED + 33);
        let frame = open(&link, &wire).expect("the answer opens under the link key");
        assert!(frame.is_exchange());
        let (taken, format) = key.take_session(&frame).expect("an answer");
        assert_eq!(taken, session.key);
        assert_eq!(format, session.format);

        let server = Cipher::new(&session.key).with_format(session.format);
        let client = Cipher::new(&taken).with_format(format);
        let data = seal(&server, 0x05, b"payload");
        let plain = client.decrypt(&data);
        assert_eq!(plain[0] & 0xf0, signature(sig_key));
        assert_eq!(plain[0] & 2, 0, "a data frame carries no message flag");
        let got = open(&client, &data).expect("opens under the session");
        assert_eq!(got.payload, b"payload");
        assert!(!got.is_exchange());
        // The link key does not open it as a session frame (a different
        // key stream), and the link signature alone does not either.
        let noise = open(&link, &data);
        assert!(noise.is_none() || noise.is_some_and(|f| f.payload != b"payload"));
    }

    /// The header byte stays outside the zlib (`0xeaeb10` inflates from
    /// byte 1), and the decoder takes an uncompressed frame of any size.
    #[test]
    fn signed_frames_round_trip_compressed_or_not() {
        use std::io::Write;
        for payload in [&b""[..], b"\x01", b"abc", &[0xff; 300]] {
            for flags in [0x00, FRAME_EXCHANGE | 0x2a, 0x3f] {
                let frame = seal_frame_signed(0x70, flags, payload);
                assert_eq!(frame.len(), FRAME_HEADER_SIGNED + payload.len());
                let opened = open_frame_signed(&frame, 0x70).expect("its own signature");
                assert_eq!(opened.payload, payload);
                assert_eq!(opened.is_exchange(), flags & FRAME_EXCHANGE != 0);
                assert!(open_frame_signed(&frame, 0x80).is_none());
            }
        }
        let payload = [7u8; 400];
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(&payload).unwrap();
        let mut frame = vec![seal_frame_signed(0x30, 0, &[])[0] | 1];
        frame.extend(z.finish().unwrap());
        assert!(frame.len() < payload.len());
        let opened = open_frame_signed(&frame, 0x30).expect("inflates");
        assert!(opened.compressed);
        assert_eq!(opened.payload, payload);
        assert!(open_frame_signed(&[], 0x30).is_none());
    }

    #[test]
    fn rc4_matches_the_published_test_vector() {
        // RFC 6229's first vector, key 0102030405: the cipher is plain RC4.
        let ks = rc4(&[1, 2, 3, 4, 5], &[0; 8]);
        assert_eq!(ks, hex("b2396305f03dc027"));
    }

    #[test]
    fn observed_key_exchange_requests_open_under_the_link_key() {
        let b = open(&Cipher::link(), &hex(B_REQUEST)).expect("B's request checksums");
        assert_eq!(b.flags, 0x8b);
        assert_eq!(exchange_request_nonce(&b), Some([0xdb, 0x81, 0xa8, 0x10]));
        let a = open(&Cipher::link(), &hex(A_REQUEST)).expect("A's request checksums");
        assert_eq!(a.flags, 0xa3);
        assert_eq!(exchange_request_nonce(&a), Some([0xda, 0xd5, 0x2c, 0xb9]));
        // And re-encoding the request gives the datagram back byte for byte.
        let again = seal(
            &Cipher::link(),
            0xa3,
            &exchange_request_payload([0xda, 0xd5, 0x2c, 0xb9]),
        );
        assert_eq!(again, hex(A_REQUEST));
    }

    #[test]
    fn the_observed_answer_carries_a_session_key_that_opens_the_next_datagrams() {
        let key = session_key();
        assert_eq!(key.len(), SESSION_KEY_LEN);
        assert_eq!(key[..8], hex("797fa84bae2951ee")[..]);
        let session = Cipher::new(&key);
        assert!(
            open(&Cipher::link(), &hex(A_FIRST)).is_none(),
            "not under the link key"
        );
        let first = open(&session, &hex(A_FIRST)).expect("A's first secure datagram checksums");
        assert_eq!(first.flags, 0x3f);
        assert!(first.compressed);
        assert_eq!(
            session.decrypt(&hex(A_FIRST))[0],
            0x7f,
            "the zlib bit on the wire"
        );
        assert_eq!(first.payload, hex("0000000000000000000000101000000000"));

        let acks = open(&session, &hex(A_ACKS)).expect("an uncompressed secure datagram checksums");
        assert!(!acks.compressed);
        assert_eq!(acks.flags, 0x1a);
        assert_eq!(acks.payload, hex("0000000200000000000000101000000000"));
        assert_eq!(
            seal(&session, 0x1a, &acks.payload),
            hex(A_ACKS),
            "re-encoded byte for byte"
        );

        let n = parse_npmp(&first.payload).unwrap();
        assert_eq!((n.seq, n.flags, n.ack), (0, 0, None));
        let (units, err) = parse_units(n.payload);
        assert_eq!(err, None);
        assert_eq!(
            units,
            vec![
                Unit {
                    stream: 0,
                    kind: 0,
                    ack: 0,
                    items: vec![]
                },
                Unit {
                    stream: 1,
                    kind: 1,
                    ack: 0,
                    items: vec![]
                },
            ]
        );
    }

    #[test]
    fn the_observed_syns_inflate_checksum_and_parse() {
        let session = Cipher::new(&session_key());
        for (wire, seq, ack) in [(A_SYN, 1, 0), (B_SYN, 2, 1)] {
            let f = open(&session, &hex(wire)).expect("a compressed SYN checksums");
            assert!(f.compressed);
            assert_eq!(f.flags & FRAME_EXCHANGE, 0);
            let n = parse_npmp(&f.payload).unwrap();
            assert_eq!(n.seq, seq);
            let (units, err) = parse_units(n.payload);
            assert_eq!(err, None);
            assert_eq!(units.len(), 2);
            assert_eq!(units[0].stream, CONNECTION_STREAM);
            assert_eq!(units[0].ack, ack);
            assert_eq!(
                units[0].items,
                vec![Item {
                    seq: 0,
                    messages: vec![vec![clltcp::SYN]]
                }]
            );
            assert_eq!(
                units[1],
                Unit {
                    stream: 1,
                    kind: 1,
                    ack: 0,
                    items: vec![]
                }
            );
            // The unit encoder gives the decompressed layout back exactly.
            let mut again = Vec::new();
            for u in &units {
                write_unit(&mut again, u);
            }
            assert_eq!(again, n.payload);
        }
    }

    #[test]
    fn a_frame_under_the_wrong_key_fails_its_checksum() {
        assert!(open(&Cipher::new(&[1; 256]), &hex(A_FIRST)).is_none());
        assert!(open_frame(&[0x80, 0]).is_none(), "shorter than a header");
    }

    #[test]
    fn npmp_acknowledgements_and_port_control_encode_as_read() {
        let b = write_npmp_with(7, 0, Some((0x0102_0304, 3)), &[0xaa]);
        assert_eq!(b, [0, 0, 0, 7, 0x40, 1, 2, 3, 4, 3, 0xaa]);
        let n = parse_npmp(&b).unwrap();
        assert_eq!(
            (n.seq, n.flags, n.ack, n.payload),
            (7, 0x40, Some((0x0102_0304, 3)), &[0xaa][..])
        );
        assert_eq!(write_npmp(1, &[]), [0, 0, 0, 1, 0]);
        // OBSERVED `80 05` and `40 05`; the answers are SYN|ACK and FIN|ACK.
        assert!(port::valid(0x80) && port::valid(0x40) && port::valid(0x90) && port::valid(0x50));
        assert!(
            port::valid(0x20) && !port::valid(0xc0) && !port::valid(0x30) && !port::valid(0x81)
        );
    }

    /// OBSERVED (third live run): client B's first item on port 15.
    const PORT15_ITEM: [&str; 15] = [
        "40dd78daeb5c9a5b9c9e99b2c9d9d725",
        "8f3ec835cc33d8d3df2fded9c3d5d97b",
        "8f495161660affe282cc94731c79b5f9",
        "8fab0b72124bd2f28b72e333537635ad",
        "8fcd2b884f4c4ece2fcd2b01f2195654",
        "8f9466a6c4e7e7a52e589297989bbacc",
        "8fc8d0c0c4c87045516a596671667ede",
        "8ffad2bcecbcfcf23c7d28bdbe20b128",
        "8f31373e392335393bbeb834f7168382",
        "8f9199a593a181a1ab81a3a3a991b1a1",
        "8fab91b99981b38989a3a581939bb19b",
        "8fabe1fad4bc92a24a542dc68e268eae",
        "8f4e66462646661616e6a640bd866626",
        "8f26966666962ecee6a6c6ab328be38b",
        "8c520b4b538b4b18015b9852d7",
    ];

    pub(crate) fn port15_item() -> Vec<Vec<u8>> {
        PORT15_ITEM.iter().map(|h| hex(h)).collect()
    }

    #[test]
    fn the_observed_port_15_item_is_one_zlib_record() {
        let records = port_records(&port15_item());
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].len(), 221);
        assert_eq!(&records[0][..2], &[0x78, 0xda]);
        assert_eq!(
            record_msgid(&records[0]).as_deref(),
            Some("CMD_REVISION_CHECK")
        );
        // Read as an msp header, `40dd` would name node 13, a node no list
        // gave out; the length reading is the one that fits.
        assert_eq!(
            MspHeader::parse(&hex("40dd")).unwrap().destination,
            Some(13)
        );
    }

    #[test]
    fn the_framer_rebuilds_the_observed_item_byte_for_byte() {
        let item = port15_item();
        let record = port_records(&item).remove(0);
        assert_eq!(frame_record(&record), item);
        let mut r = Reassembler::default();
        let mut got = Vec::new();
        for m in &item {
            got.extend(r.push(m));
        }
        assert_eq!(got, vec![record]);
        assert_eq!(source_header(2), [0x40, 0x20]);
        assert_eq!(
            MspHeader::parse(&source_header(2)),
            Some(MspHeader {
                source: None,
                destination: Some(2)
            })
        );
    }

    #[test]
    fn a_data_port_message_is_read_header_first() {
        // OBSERVED (run 12): the relay's first message to node 1, as the
        // client read it: msp header `40 df` (bit 14, node 13), 14 bytes.
        let sent = hex("40df401078daeb5c9a5b9c9e99b2c9d9");
        assert_eq!(MspHeader::parse(&sent).unwrap().destination, Some(13));
        assert_eq!(sent.len() - MSP_HEADER, 14);
        // The form delivered now: the header, then the sender's own message.
        let first = &port15_item()[0];
        let now = [&source_header(2)[..], first].concat();
        assert_eq!(
            MspHeader::parse(&now),
            Some(MspHeader {
                source: None,
                destination: Some(2)
            })
        );
        assert_eq!(&now[MSP_HEADER..], &first[..]);
    }

    #[test]
    fn member_lists_and_msp_headers_round_trip() {
        let to_a = member_list(&[Member::Myself(1), Member::Server(0), Member::Other(2)]);
        assert_eq!(to_a, [0x01, 0xc0, 0x82]);
        assert_eq!(
            parse_member_list(&to_a),
            [Member::Myself(1), Member::Server(0), Member::Other(2)]
        );
        let h = MspHeader {
            source: Some(1),
            destination: Some(2),
        };
        let b = h.encode();
        assert_eq!(u16::from_be_bytes(b), 0x8000 | 1 << 9 | 0x4000 | 2 << 4);
        assert_eq!(MspHeader::parse(&b), Some(h));
        assert_eq!(
            MspHeader::parse(&[0, 0]),
            Some(MspHeader {
                source: None,
                destination: None
            })
        );
        assert_eq!(MspHeader::parse(&[0]), None);
    }
}
