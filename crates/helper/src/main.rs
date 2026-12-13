//! 32-bit D-PDU helper — vendor DLL'i bu süreçte yükler, RPC'yi stdin/stdout'tan taşır.
//!
//! Kullanım: `ut-dpdu-helper.exe <PDUAPI_VW.dll>` (ajan tarafından, kalıtılmış borularla).
//! Çerçeve: 4 bayt büyük-endian uzunluk + `UTR1` zarf (ut-dpdu-api::local).
//! Dış port, dosya, kayıt defteri erişimi yok.

use std::io::{self, BufReader, BufWriter};
use ut_dpdu_api::{local, RpcReplyEnvelope};

fn main() -> anyhow::Result<()> {
    let vendor = std::env::args().nth(1).ok_or_else(|| anyhow::anyhow!("kullanım: ut-dpdu-helper <vendor.dll>"))?;
    let api = ut_agent::VendorApi::load(&vendor)?;
    eprintln!(
        "helper hazır: {} · mimari={} · ipc=v2",
        vendor,
        if cfg!(target_pointer_width = "64") { "x64" } else { "x86" }
    );

    let mut stdin = BufReader::new(io::stdin());
    let mut stdout = BufWriter::new(io::stdout());
    loop {
        let env = match local::read_envelope(&mut stdin) {
            Ok(e) => e,
            Err(_) => break, // ajan kapattı
        };
        let reply = ut_agent::dispatch(&api, &env);
        local::write_reply(
            &mut stdout,
            &RpcReplyEnvelope {
                session_id: env.session_id,
                request_id: env.request_id,
                payload: reply,
            },
        )?;
    }
    eprintln!("helper kapanıyor");
    Ok(())
}
