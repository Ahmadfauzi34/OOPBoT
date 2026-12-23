//! Entrypoint binary `oopbot`: dispatcher tipis menuju mode `host`, `rpc`, `catalog`,
//! `scan-models`, atau antarmuka CLI interaktif / single-prompt (`oopbot::interfaces::cli`).
//!
//! Cabang dispatcher lewat profil permukaan (`interfaces::profile`): `rpc`
//! dan `host rpc` adalah profil persistent-agent, CLI profil hemat token,
//! sisanya utilitas netral. Perilaku tiap mode tidak berubah oleh profil;
//! profil menyatakan janjinya dan tes matriksnya mem-pin pemetaannya.

use oopbot::common::BoxError;
use oopbot::config::builtin_catalog_json;
use oopbot::interfaces::cli;
use oopbot::interfaces::profile::SurfaceProfile;

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    let args = match cli::parse_args() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("❌ {}", e);
            std::process::exit(2);
        }
    };
    cli::load_env();

    let profile = SurfaceProfile::for_mode(args.mode.as_deref(), args.host_mode.as_deref());
    match (profile, args.mode.as_deref()) {
        // Host bridge: sub-mode rpc (persistent) maupun utilitas netral
        // (files/git/terminal/dll) sama-sama masuk lewat run_host_mode.
        (SurfaceProfile::RpcPersistent | SurfaceProfile::Neutral, Some("host")) => {
            let host_mode = args.host_mode.unwrap_or_else(|| "rpc".to_string());
            let port = args.host_port.unwrap_or(0);
            if port == 0 {
                eprintln!("❌ Port host tidak valid");
                std::process::exit(1);
            }
            oopbot::interfaces::host::run_host_mode(&host_mode, port).await
        }
        (SurfaceProfile::RpcPersistent, _) => {
            oopbot::interfaces::rpc::run_rpc_mode(
                args.session,
                args.system_append,
                args.extensions,
            )
            .await
        }
        (SurfaceProfile::Neutral, Some("catalog")) => {
            println!("{}", serde_json::to_string(&builtin_catalog_json())?);
            Ok(())
        }
        (SurfaceProfile::Neutral, Some("scan-models")) => cli::run_scan_models().await,
        (SurfaceProfile::Neutral, Some("mcp-schedules")) => {
            oopbot::interfaces::mcp_schedules::run_mcp_schedules_mode().await
        }
        // CliLean: REPL/single-prompt efemeral, keluar = selesai.
        _ => cli::run_interactive_or_prompt(args).await,
    }
}
