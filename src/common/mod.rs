//! Fondasi lintas domain (`Layer 0`) tanpa ketergantungan ke modul domain lain.
//!
//! - [`arch`]: satu tabel arsitektur (aset engine, jniLibs, loader, qemu, ELF).
//! - [`error`]: tipe error bersama (`BoxError`) & ekstraksi pesan error HTTP/HTML.
//! - [`fs`]: pembacaan JSON aman & penulisan file atomik (`0o600` untuk kredensial).
//! - [`time`]: timestamp Unix epoch & konversi/parsing ISO-8601 UTC.
//! - [`machine_home`]: guard batas folder `system/` + daftar legacy transisi.
//! - [`system_dir`]: helper `config_dir/system`, migrasi terkunci entri mesin,
//!   translasi path sesi lama.

pub(crate) mod arch;
pub mod error;
pub(crate) mod machine_home;
pub(crate) mod guard_receipt;
pub(crate) mod lossy_map;
pub(crate) mod process_group;
pub(crate) mod retry;
pub(crate) mod skills;
pub(crate) mod system_dir;
pub(crate) mod thinking;
pub(crate) mod fs;
pub(crate) mod time;

pub use error::BoxError;
