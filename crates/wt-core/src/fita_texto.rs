//! Fita em memória como texto compacto.
//!
//! Uma linha da gravação já interpretada (`Value`) ocupa perto de dez vezes
//! o texto dela. Aqui fica só o texto, em blocos, e a linha é interpretada
//! na hora do uso. O conteúdo lido é o mesmo: nada é resumido nem descartado.

use std::borrow::Cow;

use serde_json::Value;

use crate::fita_mesa::hora_linha;

/// Linhas de uma gravação, na ordem: já interpretadas (`[Value]`) ou em
/// texto ([`Fita`]). As regras da mesa leem as duas do mesmo jeito.
pub trait Linhas {
    fn total(&self) -> usize;
    /// Linha `i` (0-based). Fora da fita é erro de quem chama (panic).
    fn linha(&self, i: usize) -> Cow<'_, Value>;
    fn hora(&self, i: usize) -> Option<i64> {
        hora_linha(&self.linha(i))
    }
}

impl Linhas for [Value] {
    fn total(&self) -> usize {
        self.len()
    }
    fn linha(&self, i: usize) -> Cow<'_, Value> {
        Cow::Borrowed(&self[i])
    }
}

impl Linhas for Vec<Value> {
    fn total(&self) -> usize {
        self.len()
    }
    fn linha(&self, i: usize) -> Cow<'_, Value> {
        Cow::Borrowed(&self[i])
    }
}

/// Tamanho de cada bloco de texto: crescer não copia o que já está guardado.
const BLOCO: usize = 4 << 20;
const SEM_HORA: i64 = i64::MIN;

#[derive(Clone, Copy)]
struct Pos {
    bloco: u32,
    ini: u32,
    tam: u32,
}

#[derive(Clone, Default)]
pub struct Fita {
    blocos: Vec<String>,
    pos: Vec<Pos>,
    /// hora observada de cada linha: o ritmo do replay não precisa
    /// interpretar a linha para saber se já é a vez dela
    horas: Vec<i64>,
}

impl Fita {
    /// Guarda uma linha que já foi interpretada como `v`.
    pub fn guardar(&mut self, texto: &str, v: &Value) {
        let cabe = self.blocos.last().is_some_and(|b| b.len() + texto.len() <= b.capacity());
        if !cabe {
            self.blocos.push(String::with_capacity(BLOCO.max(texto.len())));
        }
        let n = self.blocos.len() - 1;
        let b = &mut self.blocos[n];
        let ini = b.len();
        b.push_str(texto);
        self.pos.push(Pos { bloco: n as u32, ini: ini as u32, tam: texto.len() as u32 });
        self.horas.push(hora_linha(v).unwrap_or(SEM_HORA));
    }

    pub fn len(&self) -> usize {
        self.pos.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pos.is_empty()
    }

    /// Lê a gravação do disco, linha a linha, entregando cada uma a `ver`
    /// já interpretada. Linha vazia ou que não é JSON fica de fora.
    pub fn ler(arq: &std::path::Path, mut ver: impl FnMut(&Value)) -> std::io::Result<Self> {
        use std::io::BufRead;
        let mut f = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(arq)?);
        let mut fita = Fita::default();
        let mut l = String::new();
        while { l.clear(); f.read_line(&mut l)? > 0 } {
            let t = l.trim();
            if t.is_empty() {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(t) {
                fita.guardar(t, &v);
                ver(&v);
            }
        }
        // sobra do crescimento das listas
        fita.pos.shrink_to_fit();
        fita.horas.shrink_to_fit();
        Ok(fita)
    }
}

impl Linhas for Fita {
    fn total(&self) -> usize {
        self.len()
    }
    fn linha(&self, i: usize) -> Cow<'_, Value> {
        let p = self.pos[i];
        let ini = p.ini as usize;
        let t = &self.blocos[p.bloco as usize][ini..ini + p.tam as usize];
        // só entra texto que já foi interpretado em `guardar`
        Cow::Owned(serde_json::from_str(t).expect("linha já conferida ao guardar"))
    }
    fn hora(&self, i: usize) -> Option<i64> {
        Some(self.horas[i]).filter(|h| *h != SEM_HORA)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn devolve_as_mesmas_linhas_em_varios_blocos() {
        // acentos, linha maior que um bloco e linha sem hora
        let grande = "ç".repeat(BLOCO);
        let linhas = vec![
            json!({"tipo": "trade", "received_local_ms": 5, "raw": {"p": "1.10", "t": 9007199254740993i64}}),
            json!({"tipo": "nota", "texto": grande}),
            json!({"tipo": "fim_coleta", "received_local_ms": 7, "texto": "até já"}),
        ];
        let mut f = Fita::default();
        for v in &linhas {
            f.guardar(&v.to_string(), v);
        }
        assert!(f.blocos.len() >= 2);
        assert_eq!(f.len(), 3);
        for (i, v) in linhas.iter().enumerate() {
            assert_eq!(f.linha(i).as_ref(), v);
            assert_eq!(f.hora(i), hora_linha(v));
        }
        assert_eq!(f.hora(1), None);
    }

    #[test]
    fn ler_pula_linha_vazia_e_invalida() {
        let arq = std::env::temp_dir().join(format!("wt-fita-texto-{}.jsonl", std::process::id()));
        std::fs::write(&arq, "{\"a\":1}\r\n\n  \n{quebrada\n{\"a\":2}").unwrap();
        let mut vistas = Vec::new();
        let f = Fita::ler(&arq, |v| vistas.push(v.clone())).unwrap();
        let _ = std::fs::remove_file(&arq);
        assert_eq!(vistas, vec![json!({"a": 1}), json!({"a": 2})]);
        assert_eq!(f.len(), 2);
        assert_eq!(f.linha(1).as_ref(), &json!({"a": 2}));
    }
}
