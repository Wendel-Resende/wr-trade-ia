//! r49: exportação em CSV do que a mesa já processou (negócios, velas e
//! volume por preço), para análise fora da plataforma (Python, planilha).
//!
//! Só leitura do estado: exporta o que foi processado até o instante da
//! mesa, nada adiante na fita. Valores inteiros (micros, sats) vão junto
//! dos decimais, para a conta fora não depender de arredondamento.
//! Separador vírgula, ponto decimal, horários em UTC.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use wt_core::fita_mesa::LinhaNegocio;

/// Uma vela agregada como a mesa guarda (bucket → valores).
pub struct VelaCsv {
    pub ini_ms: i64,
    pub o: i64,
    pub h: i64,
    pub l: i64,
    pub c: i64,
    pub vol_sats: u64,
    pub compra_sats: u64,
    pub venda_sats: u64,
    pub n: u64,
}

/// Decimal de um inteiro escalado (micros = 6 casas, sats = 8), com sinal,
/// zeros à direita aparados.
pub fn decimal(v: i128, casas: u32) -> String {
    let escala = 10i128.pow(casas);
    let sinal = if v < 0 { "-" } else { "" };
    let a = v.unsigned_abs() as u128;
    let e = escala as u128;
    let (int, frac) = (a / e, a % e);
    if frac == 0 {
        return format!("{sinal}{int}");
    }
    let f = format!("{frac:0w$}", w = casas as usize);
    format!("{sinal}{int}.{}", f.trim_end_matches('0'))
}

/// Negócios processados, um por linha, com o saldo acumulado da sessão.
/// `conta = 0` marca reenvio exato (fica fora do saldo e das métricas).
pub fn csv_negocios(negocios: &[LinhaNegocio], hora: &dyn Fn(i64) -> String) -> String {
    let mut s = String::from(
        "linha,recep_ms,recep_utc,exec_ms,preco,preco_micros,qtd,qtd_sats,agressor,conta,\
         saldo_compra,saldo_venda,saldo_liquido,saldo_liquido_sats\n",
    );
    for n in negocios {
        let liq = n.saldo_compra_sats as i128 - n.saldo_venda_sats as i128;
        let _ = writeln!(
            s,
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            n.linha,
            n.recep_ms,
            hora(n.recep_ms),
            n.t_ms.map(|t| t.to_string()).unwrap_or_default(),
            decimal(n.preco_micros as i128, 6),
            n.preco_micros,
            decimal(n.qtd_sats as i128, 8),
            n.qtd_sats,
            n.agressor,
            u8::from(n.conta),
            decimal(n.saldo_compra_sats as i128, 8),
            decimal(n.saldo_venda_sats as i128, 8),
            decimal(liq, 8),
            liq,
        );
    }
    s
}

/// Velas do período base da mesa. Desconhecido entra no volume e fica
/// fora do saldo, como na tela.
pub fn csv_velas(velas: &[VelaCsv], periodo_ms: i64, hora: &dyn Fn(i64) -> String) -> String {
    let mut s = String::from(
        "ini_ms,ini_utc,periodo_ms,abertura,maxima,minima,fechamento,volume,compra,venda,\
         desconhecido,saldo,saldo_sats,saldo_acumulado,saldo_acumulado_sats,negocios\n",
    );
    // velas desde o início da sessão: o acumulado é o delta cumulativo
    let mut acum: i128 = 0;
    for v in velas {
        let desc = v.vol_sats.saturating_sub(v.compra_sats + v.venda_sats);
        let saldo = v.compra_sats as i128 - v.venda_sats as i128;
        acum += saldo;
        let _ = writeln!(
            s,
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            v.ini_ms,
            hora(v.ini_ms),
            periodo_ms,
            decimal(v.o as i128, 6),
            decimal(v.h as i128, 6),
            decimal(v.l as i128, 6),
            decimal(v.c as i128, 6),
            decimal(v.vol_sats as i128, 8),
            decimal(v.compra_sats as i128, 8),
            decimal(v.venda_sats as i128, 8),
            decimal(desc as i128, 8),
            decimal(saldo, 8),
            saldo,
            decimal(acum, 8),
            acum,
            v.n,
        );
    }
    s
}

/// Volume por preço (no passo do ativo), do menor para o maior preço.
pub fn csv_volume_preco(vp: &BTreeMap<i64, (u64, u64, u64)>) -> String {
    let mut s = String::from("preco,preco_micros,volume,compra,venda,desconhecido,saldo\n");
    for (&p, &(tot, buy, sell)) in vp {
        let _ = writeln!(
            s,
            "{},{},{},{},{},{},{}",
            decimal(p as i128, 6),
            p,
            decimal(tot as i128, 8),
            decimal(buy as i128, 8),
            decimal(sell as i128, 8),
            decimal(tot.saturating_sub(buy + sell) as i128, 8),
            decimal(buy as i128 - sell as i128, 8),
        );
    }
    s
}

/// Nome da pasta da exportação pelo relógio de parede (UTC), sem `:`.
pub fn nome_pasta(agora_ms: i64, hora: &dyn Fn(i64) -> String) -> String {
    // "AAAA-MM-DD HH:MM:SS.mmm" → "AAAAMMDD-HHMMSS-mmm"
    let h = hora(agora_ms);
    let so: String = h.chars().filter(|c| c.is_ascii_digit()).collect();
    if so.len() >= 17 {
        format!("{}-{}-{}", &so[..8], &so[8..14], &so[14..17])
    } else {
        agora_ms.to_string()
    }
}

/// Grava os arquivos em `<pasta da sessão>/exportacoes/<carimbo>/`. Não
/// sobrescreve: se a pasta do carimbo já existir, acrescenta um número.
pub fn gravar(pasta_sessao: &Path, carimbo: &str, arquivos: &[(&str, String)]) -> Result<PathBuf, String> {
    if !pasta_sessao.is_dir() {
        return Err(format!("pasta da sessão não encontrada: {}", pasta_sessao.display()));
    }
    let base = pasta_sessao.join("exportacoes");
    let mut destino = base.join(carimbo);
    let mut k = 2;
    while destino.exists() {
        destino = base.join(format!("{carimbo}-{k}"));
        k += 1;
    }
    std::fs::create_dir_all(&destino).map_err(|e| format!("não criou {}: {e}", destino.display()))?;
    for (nome, conteudo) in arquivos {
        std::fs::write(destino.join(nome), conteudo)
            .map_err(|e| format!("não gravou {nome}: {e}"))?;
    }
    Ok(destino)
}

#[cfg(test)]
mod testes {
    use super::*;

    fn neg(linha: u64, p: i64, q: u64, ag: &'static str, sc: u64, sv: u64, conta: bool) -> LinhaNegocio {
        LinhaNegocio {
            linha, t: 0, preco_micros: p, qtd_sats: q, agressor: ag, e_ms: None,
            t_ms: Some(1_000 + linha as i64), recep_ms: 2_000 + linha as i64,
            saldo_compra_sats: sc, saldo_venda_sats: sv, conta, compradora: None, vendedora: None,
        }
    }

    #[test]
    fn decimal_com_sinal_e_casas() {
        assert_eq!(decimal(90_000_010_000, 6), "90000.01");
        assert_eq!(decimal(1, 8), "0.00000001");
        assert_eq!(decimal(-150_000_000, 8), "-1.5");
        assert_eq!(decimal(0, 8), "0");
        assert_eq!(decimal(5_000_000, 6), "5");
    }

    #[test]
    fn negocios_trazem_inteiros_e_saldo() {
        let h = |ms: i64| format!("h{ms}");
        let ns = [
            neg(1, 90_000_010_000, 1_000_000, "buy", 1_000_000, 0, true),
            neg(2, 90_000_000_000, 3_000_000, "sell", 1_000_000, 3_000_000, true),
            neg(3, 90_000_000_000, 3_000_000, "sell", 1_000_000, 3_000_000, false),
        ];
        let c = csv_negocios(&ns, &h);
        let l: Vec<&str> = c.lines().collect();
        assert_eq!(l.len(), 4);
        assert_eq!(l[0].split(',').count(), 14);
        assert_eq!(l[1], "1,2001,h2001,1001,90000.01,90000010000,0.01,1000000,buy,1,0.01,0,0.01,1000000");
        assert!(l[2].ends_with(",sell,1,0.01,0.03,-0.02,-2000000"));
        assert!(l[3].contains(",sell,0,"));
    }

    #[test]
    fn velas_separam_desconhecido_do_saldo() {
        let h = |_: i64| "x".to_string();
        let v = [VelaCsv { ini_ms: 1000, o: 1_000_000, h: 3_000_000, l: 1_000_000, c: 2_000_000,
                           vol_sats: 10, compra_sats: 6, venda_sats: 3, n: 4 },
                 VelaCsv { ini_ms: 2000, o: 2_000_000, h: 2_000_000, l: 2_000_000, c: 2_000_000,
                           vol_sats: 5, compra_sats: 0, venda_sats: 5, n: 1 }];
        let c = csv_velas(&v, 1000, &h);
        let l: Vec<&str> = c.lines().collect();
        assert_eq!(l[1], "1000,x,1000,1,3,1,2,0.0000001,0.00000006,0.00000003,0.00000001,0.00000003,3,0.00000003,3,4");
        assert!(l[2].ends_with(",-0.00000005,-5,-0.00000002,-2,1"), "{}", l[2]);
        assert_eq!(l[0].split(',').count(), l[1].split(',').count());
    }

    #[test]
    fn volume_por_preco_em_ordem() {
        let mut vp = BTreeMap::new();
        vp.insert(2_000_000, (5, 1, 4));
        vp.insert(1_000_000, (3, 3, 0));
        let c = csv_volume_preco(&vp);
        let l: Vec<&str> = c.lines().collect();
        assert!(l[1].starts_with("1,1000000,"));
        assert_eq!(l[2], "2,2000000,0.00000005,0.00000001,0.00000004,0,-0.00000003");
    }

    #[test]
    fn grava_sem_sobrescrever() {
        let dir = std::env::temp_dir().join(format!("wt-exp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = gravar(&dir, "20261214-010203-004", &[("a.csv", "x\n".into())]).unwrap();
        let b = gravar(&dir, "20261214-010203-004", &[("a.csv", "y\n".into())]).unwrap();
        assert_ne!(a, b);
        assert!(b.ends_with("20261214-010203-004-2"));
        assert_eq!(std::fs::read_to_string(a.join("a.csv")).unwrap(), "x\n");
        assert!(gravar(&dir.join("nao-existe"), "c", &[]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nome_da_pasta_sem_dois_pontos() {
        let h = |_: i64| "2026-12-14 01:02:03.004".to_string();
        assert_eq!(nome_pasta(0, &h), "20261214-010203-004");
    }
}
