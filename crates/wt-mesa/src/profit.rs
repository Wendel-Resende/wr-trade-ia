//! Ligação da mesa com o gravador da ProfitDLL (`wt_gravar_profit`).
//!
//! A DLL roda em outro processo: se ela travar, a mesa continua. A mesa só
//! lê a pasta gravada, com o mesmo motor da Binance. Só dados, sem ordens.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// Programa do gravador, ao lado do executável da mesa.
fn gravador() -> Result<PathBuf, String> {
    let nome = format!("wt_gravar_profit{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(&nome))).filter(|p| p.exists())
        .ok_or_else(|| format!("{nome} não está ao lado da mesa; compile com \
                                cargo build --release -p wt-core --bin wt_gravar_profit"))
}

/// Comando do gravador, com a entrada aberta: fechar a entrada (parar, ou a
/// mesa cair) encerra a gravação com a fita completa.
pub fn comando(raiz: &Path, simbolo: &str, pasta: &str) -> Result<Command, String> {
    let mut c = Command::new(gravador()?);
    c.arg("--simbolo").arg(simbolo).arg("--saida").arg(pasta).arg("--parar-com-a-entrada")
        .arg("--dll").arg(std::env::var("PROFIT_DLL").map(PathBuf::from)
            .unwrap_or_else(|_| raiz.join("ProfitDLL").join("DLLs").join("Win64").join("ProfitDLL.dll")))
        .stdin(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // sem janela preta de console
    }
    Ok(c)
}

/// Encerra a captura. Quem recebeu a entrada aberta tem alguns segundos para
/// fechar a fita; os outros (captura da Binance) param na hora, como antes.
pub fn encerrar(c: &mut Child) {
    if let Some(entrada) = c.stdin.take() {
        drop(entrada);
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(4) {
            if !matches!(c.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let _ = c.kill();
    let _ = c.wait();
}

/// Motivo que o gravador deixou na pasta, quando falhou.
pub fn falha(pasta: &str) -> Option<String> {
    std::fs::read_to_string(Path::new(pasta).join("falha.txt")).ok().filter(|s| !s.trim().is_empty())
}

/// Chave, usuário e senha no cofre do Windows. A tela grava e apaga; daqui
/// só volta se existe, nunca o conteúdo.
#[cfg(windows)]
pub mod chave {
    use serde_json::{json, Value};
    use wt_core::connectors::profit::cofre;

    pub fn situacao() -> Value {
        let ambiente = ["PROFIT_ACTIVATION_KEY", "PROFIT_USER", "PROFIT_PASSWORD"].iter()
            .all(|k| std::env::var_os(k).is_some());
        json!({"guardada": cofre::existe(), "ambiente": ambiente})
    }
    pub use cofre::{apagar, guardar};
}

#[cfg(not(windows))]
pub mod chave {
    pub fn situacao() -> serde_json::Value {
        serde_json::json!({"guardada": false, "ambiente": false})
    }
    pub fn guardar(_: &str, _: &str, _: &str) -> Result<(), String> {
        Err("a ProfitDLL só roda no Windows x64".into())
    }
    pub fn apagar() -> Result<(), String> {
        Ok(())
    }
}

/// Pedido de pregão passado em andamento (um por vez).
#[derive(Default)]
pub struct Pregao(Mutex<Option<(Child, String)>>);

impl Pregao {
    pub fn pedir(&self, raiz: &Path, simbolo: &str, dia: &str, de: &str, ate: &str) -> Result<(), String> {
        if wt_core::fita_b3::ativo_b3_conhecido(simbolo).is_none() {
            return Err("pregão passado só existe para contratos da B3: WIN ou WDO".into());
        }
        let mut g = self.0.lock().unwrap();
        if g.is_some() {
            return Err("já há um pregão sendo baixado".into());
        }
        let pasta = raiz.join("data").join("b3")
            .join(format!("pregao-{simbolo}-{}-{}", dia.replace(|c: char| !c.is_ascii_digit(), ""), crate::wall_ms()))
            .to_string_lossy().into_owned();
        let c = comando(raiz, simbolo, &pasta)?
            .arg("--dia").arg(dia).arg("--de").arg(de).arg("--ate").arg(ate)
            .spawn().map_err(|e| format!("não consegui abrir o gravador: {e}"))?;
        *g = Some((c, pasta));
        Ok(())
    }

    /// `baixando`, `pronto` (com a pasta), `falha` (com o motivo) ou `nenhum`.
    pub fn situacao(&self) -> Value {
        let mut g = self.0.lock().unwrap();
        let Some((c, pasta)) = g.as_mut() else { return json!({"estado": "nenhum"}) };
        let r = match c.try_wait() {
            Ok(None) => return json!({"estado": "baixando"}),
            Ok(Some(s)) if s.success() => json!({"estado": "pronto", "pasta": pasta}),
            _ => json!({"estado": "falha",
                        "motivo": falha(pasta).unwrap_or_else(|| "o gravador fechou sem dizer o motivo".into())}),
        };
        *g = None;
        r
    }

    pub fn cancelar(&self) {
        if let Some((mut c, _)) = self.0.lock().unwrap().take() {
            encerrar(&mut c);
        }
    }
}
