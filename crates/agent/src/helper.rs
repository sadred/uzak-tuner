//! 32-bit vendor DLL'leri için yardımcı süreç istemcisi.
//!
//! 64-bit ajan, x86 D-PDU runtime'ını (ör. Softing EDIC 1.20.042) yükleyemez. Bu istemci
//! `ut-dpdu-helper.exe` (32-bit) sürecini başlatır; RPC zarfları **kalıtılmış stdin/stdout**
//! borularından 4 bayt uzunluk + `UTR1` çerçevesiyle taşınır. Dış port açılmaz.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use ut_dpdu_api::{local, RpcEnvelope, RpcReplyEnvelope};

pub struct HelperClient {
    child: Child,
    stdin: std::process::ChildStdin,
    stdout: std::process::ChildStdout,
}

impl HelperClient {
    /// Helper'ı verilen vendor DLL'i ile başlatır.
    pub fn spawn(helper_exe: &Path, vendor_dll: &Path) -> anyhow::Result<Self> {
        let mut child = Command::new(helper_exe)
            .arg(vendor_dll)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| anyhow::anyhow!("helper başlatılamadı ({}): {e}", helper_exe.display()))?;
        let stdin = child.stdin.take().ok_or_else(|| anyhow::anyhow!("helper stdin yok"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow::anyhow!("helper stdout yok"))?;
        Ok(Self { child, stdin, stdout })
    }

    pub fn call(&mut self, env: &RpcEnvelope) -> anyhow::Result<RpcReplyEnvelope> {
        local::write_envelope(&mut self.stdin, env)?;
        let reply = local::read_reply(&mut self.stdout)?;
        Ok(reply)
    }

    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for HelperClient {
    fn drop(&mut self) {
        let _ = self.stdin.flush();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Helper'ın okunabilir olup olmadığını sınar (1 baytlık yoklama değil: süreç canlı mı).
pub fn probe(stdout: &mut std::process::ChildStdout) -> bool {
    let mut b = [0u8; 1];
    !matches!(stdout.read(&mut b), Ok(1))
}
