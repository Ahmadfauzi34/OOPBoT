//! Satu tabel arsitektur: "mesin ini arsitekturnya apa, asetnya yang mana"
//! dijawab di sini, bukan asumsi tersebar. Baris Linux adalah data pondasi
//! host server kelak (belum dibangun); menambahnya tidak mengubah bentuk.
//! APK hanya membawa arm64-v8a; baris x86_64 untuk binary engine Termux
//! yang dijalankan native oleh emulator.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Arch {
    Aarch64Android,
    X86_64Android,
    X86_64Linux,
    Aarch64Linux,
}

#[allow(dead_code)] // baris Linux + kolom pondasi host server belum semua dibaca
pub(crate) struct ArchRow {
    pub arch: Arch,
    pub uname_names: &'static [&'static str],
    pub target_triple: &'static str,
    pub engine_asset: &'static str,
    pub jni_abi: Option<&'static str>,
    pub glibc_loader: Option<&'static str>,
    pub qemu_bin: Option<&'static str>,
    pub qemu_package: Option<&'static str>,
    /// ELF e_machine (little-endian u16 di offset 18).
    pub elf_machine: u16,
    pub llama_available: bool,
}

pub(crate) const ARCH_TABLE: &[ArchRow] = &[
    ArchRow {
        arch: Arch::Aarch64Android,
        uname_names: &["aarch64", "arm64"],
        target_triple: "aarch64-linux-android",
        engine_asset: "oopbot-aarch64-linux-android",
        jni_abi: Some("arm64-v8a"),
        glibc_loader: Some("ld-linux-aarch64.so.1"),
        qemu_bin: Some("qemu-aarch64"),
        qemu_package: Some("qemu-user-aarch64"),
        elf_machine: 183,
        llama_available: true,
    },
    ArchRow {
        arch: Arch::X86_64Android,
        uname_names: &["x86_64", "amd64"],
        target_triple: "x86_64-linux-android",
        engine_asset: "oopbot-x86_64-linux-android",
        jni_abi: Some("x86_64"),
        glibc_loader: Some("ld-linux-x86-64.so.2"),
        qemu_bin: Some("qemu-x86_64"),
        qemu_package: Some("qemu-user-x86-64"),
        elf_machine: 62,
        llama_available: true,
    },
    ArchRow {
        arch: Arch::X86_64Linux,
        uname_names: &["x86_64", "amd64"],
        target_triple: "x86_64-unknown-linux-musl",
        engine_asset: "oopbot-x86_64-linux",
        jni_abi: None,
        glibc_loader: None,
        qemu_bin: None,
        qemu_package: None,
        elf_machine: 62,
        llama_available: false,
    },
    ArchRow {
        arch: Arch::Aarch64Linux,
        uname_names: &["aarch64", "arm64"],
        target_triple: "aarch64-unknown-linux-musl",
        engine_asset: "oopbot-aarch64-linux",
        jni_abi: None,
        glibc_loader: None,
        qemu_bin: None,
        qemu_package: None,
        elf_machine: 183,
        llama_available: false,
    },
];

impl Arch {
    pub(crate) fn row(self) -> &'static ArchRow {
        ARCH_TABLE
            .iter()
            .find(|r| r.arch == self)
            .expect("tabel lengkap")
    }

    /// Baris Android dari `uname -m` Termux. Tak dikenal = None: pemanggil
    /// wajib error jujur sebelum unduhan, bukan menebak aset.
    pub(crate) fn android_from_uname(uname: &str) -> Option<Arch> {
        ARCH_TABLE
            .iter()
            .find(|r| r.jni_abi.is_some() && r.uname_names.contains(&uname.trim()))
            .map(|r| r.arch)
    }

    /// Arsitektur biner yang sedang jalan: engine x86_64 hanya lahir di
    /// mesin x86_64, jadi ia tahu dirinya sendiri.
    pub(crate) fn current() -> Option<Arch> {
        match (std::env::consts::ARCH, std::env::consts::OS) {
            ("aarch64", "android") => Some(Arch::Aarch64Android),
            ("x86_64", "android") => Some(Arch::X86_64Android),
            ("x86_64", "linux") => Some(Arch::X86_64Linux),
            ("aarch64", "linux") => Some(Arch::Aarch64Linux),
            _ => None,
        }
    }
}

pub(crate) fn unsupported_arch_message(found: &str) -> String {
    format!(
        "unsupported architecture {found:?}: OOPBoT supports aarch64 and x86_64 (Android/Termux)"
    )
}

/// Cek byte mesin ELF cocok baris tabel sebelum exec pertama. Bukan ELF
/// (mis. skrip) = Ok: yang dicek hanya aset tertukar, bukan format lain.
pub(crate) fn check_elf_machine(bytes: &[u8], arch: Arch) -> Result<(), String> {
    if bytes.len() < 20 || &bytes[..4] != b"\x7fELF" {
        return Ok(());
    }
    let machine = u16::from_le_bytes([bytes[18], bytes[19]]);
    let expected = arch.row().elf_machine;
    if machine == expected {
        Ok(())
    } else {
        Err(format!(
            "downloaded engine is for ELF machine {machine}, but this device needs {} ({}) — wrong architecture asset, refusing to run it",
            expected,
            arch.row().target_triple
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uname_maps_to_android_asset_and_unknown_refuses() {
        assert_eq!(
            Arch::android_from_uname("aarch64"),
            Some(Arch::Aarch64Android)
        );
        assert_eq!(
            Arch::android_from_uname("x86_64"),
            Some(Arch::X86_64Android)
        );
        assert_eq!(Arch::android_from_uname("armv7l"), None);
        assert_eq!(Arch::android_from_uname("i686"), None);
        assert_eq!(
            Arch::Aarch64Android.row().engine_asset,
            "oopbot-aarch64-linux-android"
        );
        assert_eq!(
            Arch::X86_64Android.row().engine_asset,
            "oopbot-x86_64-linux-android"
        );
        assert!(unsupported_arch_message("armv7l").contains("armv7l"));
    }

    #[test]
    fn elf_machine_mismatch_refused_before_exec() {
        let mut elf = vec![0u8; 20];
        elf[..4].copy_from_slice(b"\x7fELF");
        elf[18..20].copy_from_slice(&183u16.to_le_bytes());
        assert!(check_elf_machine(&elf, Arch::Aarch64Android).is_ok());
        assert!(check_elf_machine(&elf, Arch::X86_64Android).is_err());
        assert!(check_elf_machine(b"#!/bin/sh\n", Arch::X86_64Android).is_ok());
    }
}
