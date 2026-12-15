//! Chave, usuário e senha da ProfitDLL no Gerenciador de Credenciais do
//! Windows: o próprio Windows cifra com a conta de quem está logado.
//!
//! A mesa só grava, apaga e pergunta se existe. Quem lê é o gravador, na hora
//! do login. Nada daqui vai para arquivo, log, `Debug` ou tela. Senha de
//! roteamento (ordens) não entra aqui.

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use serde_json::{json, Value};

const NOME: &str = "WR Trade IA: ProfitDLL (só dados)";
const CRED_TYPE_GENERIC: u32 = 1;
const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;
const ERROR_NOT_FOUND: u32 = 1168;
const MAX_CAMPO: usize = 256;

#[repr(C)]
struct CredentialW {
    flags: u32,
    tipo: u32,
    target_name: *const u16,
    comment: *const u16,
    last_written: [u32; 2],
    blob_size: u32,
    blob: *const u8,
    persist: u32,
    attribute_count: u32,
    attributes: *const c_void,
    target_alias: *const u16,
    user_name: *const u16,
}

#[link(name = "advapi32")]
extern "system" {
    fn CredWriteW(cred: *const CredentialW, flags: u32) -> i32;
    fn CredReadW(nome: *const u16, tipo: u32, flags: u32, cred: *mut *mut CredentialW) -> i32;
    fn CredDeleteW(nome: *const u16, tipo: u32, flags: u32) -> i32;
    fn CredFree(p: *const c_void);
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLastError() -> u32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// O que é guardado. Sem `Debug`, para nunca sair num log por descuido.
pub struct Segredo {
    pub chave: String,
    pub usuario: String,
    pub senha: String,
}

/// Confere e guarda, por cima do que houver.
pub fn guardar(chave: &str, usuario: &str, senha: &str) -> Result<(), String> {
    // colar costuma trazer espaço; na senha o espaço pode ser de propósito
    guardar_em(NOME, &Segredo { chave: chave.trim().into(), usuario: usuario.trim().into(), senha: senha.into() })
}

/// `None` quando não há nada guardado.
pub fn ler() -> Result<Option<Segredo>, String> {
    ler_de(NOME)
}

pub fn existe() -> bool {
    matches!(ler(), Ok(Some(_)))
}

/// Apagar o que não existe não é erro.
pub fn apagar() -> Result<(), String> {
    apagar_de(NOME)
}

fn guardar_em(nome: &str, s: &Segredo) -> Result<(), String> {
    for (campo, v) in [("a chave de ativação", &s.chave), ("o usuário", &s.usuario), ("a senha", &s.senha)] {
        if v.is_empty() {
            return Err(format!("preencha {campo}"));
        }
        if v.len() > MAX_CAMPO || v.chars().any(char::is_control) {
            return Err(format!("confira {campo}: texto longo demais ou com caractere inválido"));
        }
    }
    let blob = json!({"chave": s.chave, "usuario": s.usuario, "senha": s.senha}).to_string();
    let (alvo, dono) = (wide(nome), wide("ProfitDLL"));
    let c = CredentialW {
        flags: 0, tipo: CRED_TYPE_GENERIC, target_name: alvo.as_ptr(), comment: null(),
        last_written: [0; 2], blob_size: blob.len() as u32, blob: blob.as_ptr(),
        persist: CRED_PERSIST_LOCAL_MACHINE, attribute_count: 0, attributes: null(),
        target_alias: null(), user_name: dono.as_ptr(),
    };
    // SAFETY: todos os ponteiros vivem até o fim da chamada, que copia tudo.
    match unsafe { CredWriteW(&c, 0) } {
        0 => Err(format!("o Windows não guardou a chave (erro {})", unsafe { GetLastError() })),
        _ => Ok(()),
    }
}

fn ler_de(nome: &str) -> Result<Option<Segredo>, String> {
    let alvo = wide(nome);
    let mut p: *mut CredentialW = null_mut();
    // SAFETY: em sucesso `p` aponta para um registro do Windows, válido até
    // o CredFree; o conteúdo é copiado antes disso.
    let blob = unsafe {
        if CredReadW(alvo.as_ptr(), CRED_TYPE_GENERIC, 0, &mut p) == 0 {
            return match GetLastError() {
                ERROR_NOT_FOUND => Ok(None),
                e => Err(format!("o Windows não leu a chave guardada (erro {e})")),
            };
        }
        let c = &*p;
        let b = if c.blob.is_null() { Vec::new() }
                else { std::slice::from_raw_parts(c.blob, c.blob_size as usize).to_vec() };
        CredFree(p as *const c_void);
        b
    };
    let v: Value = serde_json::from_slice(&blob).unwrap_or(Value::Null);
    let campo = |k: &str| v[k].as_str().map(String::from);
    match (campo("chave"), campo("usuario"), campo("senha")) {
        (Some(chave), Some(usuario), Some(senha)) => Ok(Some(Segredo { chave, usuario, senha })),
        _ => Err("a chave guardada está ilegível; guarde de novo".into()),
    }
}

fn apagar_de(nome: &str) -> Result<(), String> {
    let alvo = wide(nome);
    // SAFETY: `alvo` termina em zero e vive até o fim da chamada.
    if unsafe { CredDeleteW(alvo.as_ptr(), CRED_TYPE_GENERIC, 0) } != 0 {
        return Ok(());
    }
    match unsafe { GetLastError() } {
        ERROR_NOT_FOUND => Ok(()),
        e => Err(format!("o Windows não apagou a chave (erro {e})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(chave: &str, usuario: &str, senha: &str) -> Segredo {
        Segredo { chave: chave.into(), usuario: usuario.into(), senha: senha.into() }
    }

    /// Usa o cofre de verdade, com nome próprio do teste, e apaga no fim.
    #[test]
    fn guarda_le_troca_e_apaga() {
        let nome = format!("WR Trade IA: teste {}", std::process::id());
        assert!(ler_de(&nome).unwrap().is_none());
        guardar_em(&nome, &s("ABC-1", "fulano@exemplo", " sênha \"1\" ")).unwrap();
        let l = ler_de(&nome).unwrap().unwrap();
        assert_eq!((l.chave.as_str(), l.usuario.as_str(), l.senha.as_str()),
                   ("ABC-1", "fulano@exemplo", " sênha \"1\" "));
        guardar_em(&nome, &s("ABC-2", "u", "s")).unwrap();
        assert_eq!(ler_de(&nome).unwrap().unwrap().chave, "ABC-2");
        apagar_de(&nome).unwrap();
        assert!(ler_de(&nome).unwrap().is_none());
        apagar_de(&nome).unwrap();
    }

    #[test]
    fn recusa_campo_vazio_ou_estranho_sem_repetir_o_conteudo() {
        let nome = "WR Trade IA: teste nunca gravado";
        assert!(guardar_em(nome, &s("", "u", "s")).unwrap_err().contains("chave"));
        assert!(guardar_em(nome, &s("c", "u", "")).unwrap_err().contains("senha"));
        let e = guardar_em(nome, &s("c", "u", "segredo\n")).unwrap_err();
        assert!(e.contains("senha") && !e.contains("segredo"));
        assert!(guardar_em(nome, &s(&"x".repeat(257), "u", "s")).is_err());
        assert!(ler_de(nome).unwrap().is_none());
    }
}
