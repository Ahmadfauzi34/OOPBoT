//! Profil permukaan: kontrak eksplisit dua wajah satu binary.
//!
//! Inti bersama (tools/agent loop/config) dipakai semua mode; yang berbeda
//! adalah janji permukaannya, dan janji itu kini dinyatakan di satu tempat
//! alih-alih tersirat di cabang-cabang dispatcher:
//!
//! - [`SurfaceProfile::RpcPersistent`] — agen persisten siap bangkit (app
//!   Android via host bridge, atau `--mode rpc` langsung): sesi berumur
//!   panjang dan bisa dibuka lagi dari file, steer/antrean/wakeup/dialog UI
//!   sah, dan proses engine boleh diparkir aplikasi selama parkirnya
//!   transparan (predikat parkir di sisi app, `IdleParkState.kt`).
//! - [`SurfaceProfile::CliLean`] — CLI hemat token (REPL/single-prompt):
//!   proses efemeral, keluar = selesai, tanpa wakeup/dialog/antrean
//!   lintas-proses, dan tidak ada stop-idle/parkir di sisi ini.
//! - [`SurfaceProfile::Neutral`] — mode utilitas satu permintaan
//!   (`catalog`, `scan-models`, `mcp-schedules` server MCP jadwal untuk
//!   agen ACP eksternal, sub-mode host selain `rpc`): bukan agen,
//!   tidak menjanjikan apa pun di atas.
//!
//! Dispatcher `main.rs` bercabang lewat profil ini, dan tes matriks di
//! bawah mem-pin profil tiap mode: mode yang berganti profil tanpa
//! keputusan sadar membuat tes merah.

/// Profil permukaan satu mode dispatcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceProfile {
    /// RPC persistent-agent: sesi panjang/resumable, steer/antrean/wakeup/
    /// dialog UI, parkir transparan oleh aplikasi.
    RpcPersistent,
    /// CLI hemat token: efemeral, keluar = selesai, tanpa wakeup/antrean
    /// lintas-proses.
    CliLean,
    /// Utilitas satu permintaan, bukan permukaan agen.
    Neutral,
}

/// Kemampuan yang dijanjikan satu profil permukaan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceCapabilities {
    /// Sesi agen berumur panjang dan bisa dibuka lagi sesudah proses
    /// engine berhenti (parkir/resume), bukan sekadar riwayat di disk.
    pub long_lived_resumable_session: bool,
    /// Steer/follow-up boleh antre saat turn berjalan.
    pub steering_queue: bool,
    /// Wakeup (background selesai / terjadwal) boleh membangunkan agen.
    pub wakeup: bool,
    /// Dialog UI (persetujuan, pertanyaan) lewat permukaan ini.
    pub ui_dialog: bool,
    /// Aplikasi boleh memarkir proses engine saat idle; parkir wajib
    /// transparan (yang menunggu menghalangi parkir, bukan terbuang).
    pub park_eligible: bool,
    /// Proses keluar berarti pekerjaan selesai; tidak ada yang hidup
    /// diam-diam sesudahnya selain background task yang diminta eksplisit.
    pub exit_is_completion: bool,
}

impl SurfaceProfile {
    /// Profil untuk mode dispatcher: `mode` dari `--mode`/`host`,
    /// `host_mode` sub-mode host (`None` berarti default `rpc`, sama
    /// seperti dispatcher). Mode tak dikenal jatuh ke CLI, persis
    /// perilaku dispatcher hari ini — dipin apa adanya, bukan diubah.
    pub fn for_mode(mode: Option<&str>, host_mode: Option<&str>) -> Self {
        match mode {
            Some("rpc") => Self::RpcPersistent,
            Some("host") => match host_mode {
                None | Some("rpc") => Self::RpcPersistent,
                Some(_) => Self::Neutral,
            },
            Some("catalog") | Some("scan-models") | Some("mcp-schedules") => Self::Neutral,
            _ => Self::CliLean,
        }
    }

    /// Kemampuan yang dijanjikan profil ini.
    pub fn capabilities(self) -> SurfaceCapabilities {
        match self {
            Self::RpcPersistent => SurfaceCapabilities {
                long_lived_resumable_session: true,
                steering_queue: true,
                wakeup: true,
                ui_dialog: true,
                park_eligible: true,
                exit_is_completion: false,
            },
            Self::CliLean => SurfaceCapabilities {
                long_lived_resumable_session: false,
                steering_queue: false,
                wakeup: false,
                ui_dialog: false,
                park_eligible: false,
                exit_is_completion: true,
            },
            Self::Neutral => SurfaceCapabilities {
                long_lived_resumable_session: false,
                steering_queue: false,
                wakeup: false,
                ui_dialog: false,
                park_eligible: false,
                exit_is_completion: true,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matriks_mode_dispatcher_ke_profil() {
        use SurfaceProfile::*;
        // RPC persistent-agent: langsung maupun lewat host bridge.
        assert_eq!(SurfaceProfile::for_mode(Some("rpc"), None), RpcPersistent);
        assert_eq!(
            SurfaceProfile::for_mode(Some("host"), Some("rpc")),
            RpcPersistent
        );
        // Sub-mode host kosong = default rpc di dispatcher.
        assert_eq!(SurfaceProfile::for_mode(Some("host"), None), RpcPersistent);
        // Utilitas satu permintaan: netral, bukan permukaan agen.
        for mode in ["catalog", "scan-models", "mcp-schedules"] {
            assert_eq!(SurfaceProfile::for_mode(Some(mode), None), Neutral);
        }
        for sub in [
            "ensure",
            "hello",
            "login",
            "engine_install",
            "engine_login",
            "utility",
            "browse",
            "files",
            "git",
            "terminal",
            "package_install",
            "update_extensions",
            "remote_connect",
            "remote_install",
            "backup_create",
            "backup_restore",
        ] {
            assert_eq!(
                SurfaceProfile::for_mode(Some("host"), Some(sub)),
                Neutral,
                "sub-mode host {sub} harus netral"
            );
        }
        // Tanpa mode = CLI; mode tak dikenal juga jatuh ke CLI hari ini.
        assert_eq!(SurfaceProfile::for_mode(None, None), CliLean);
        assert_eq!(SurfaceProfile::for_mode(Some("bogus"), None), CliLean);
    }

    #[test]
    fn kemampuan_persistent_hanya_di_profil_rpc() {
        let rpc = SurfaceProfile::RpcPersistent.capabilities();
        assert!(rpc.long_lived_resumable_session);
        assert!(rpc.steering_queue);
        assert!(rpc.wakeup);
        assert!(rpc.ui_dialog);
        assert!(rpc.park_eligible);
        assert!(!rpc.exit_is_completion);

        for profile in [SurfaceProfile::CliLean, SurfaceProfile::Neutral] {
            let caps = profile.capabilities();
            assert!(!caps.long_lived_resumable_session, "{profile:?}");
            assert!(!caps.steering_queue, "{profile:?}");
            assert!(!caps.wakeup, "{profile:?}");
            assert!(!caps.ui_dialog, "{profile:?}");
            assert!(!caps.park_eligible, "{profile:?}");
            assert!(caps.exit_is_completion, "{profile:?}");
        }
    }
}
