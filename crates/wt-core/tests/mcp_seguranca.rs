//! O servidor MCP, visto de fora como um agente o vê: não oferece aprovação
//! nem kill switch, não devolve código de aprovação e não consegue aprovar a
//! própria proposta nem com acesso ao mesmo banco.
//!
//! Sobe o binário `wt_mcp` de verdade, apontado para um endpoint MT5 que não
//! existe (porta 9 do loopback). Nada sai da máquina.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use serde_json::{json, Value};
use wt_core::governance::store::{GovernanceStore, Role};
use wt_core::governance::policy::{PortfolioContext, RiskPolicy};
use wt_core::governance::types::{IntentStatus, Side, TradeProposal};
use wt_core::governance::workflow::{GovernedWorkflow, Submission};

struct Mcp {
    child: std::process::Child,
    out: BufReader<std::process::ChildStdout>,
    next_id: i64,
}

impl Mcp {
    fn start(db: &std::path::Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_wt_mcp"))
            .args(["--endpoint", "http://127.0.0.1:9/mcp", "--db"])
            .arg(db)
            .args(["--limits", "/nao/existe/limits.json"])
            .env("WR_MT5_MCP_KEY", "chave-de-teste")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("subir wt_mcp");
        let out = BufReader::new(child.stdout.take().unwrap());
        Self { child, out, next_id: 1 }
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let stdin = self.child.stdin.as_mut().unwrap();
        writeln!(stdin, "{req}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        self.out.read_line(&mut line).unwrap();
        serde_json::from_str::<Value>(&line).unwrap()["result"].clone()
    }

    fn tool(&mut self, name: &str, args: Value) -> Value {
        let r = self.call("tools/call", json!({ "name": name, "arguments": args }));
        let text = r["content"][0]["text"].as_str().unwrap_or("{}").to_string();
        serde_json::from_str(&text).unwrap_or(json!({}))
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

fn temp_db(name: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("wt-mcp-{name}-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&p);
    p
}

#[test]
fn mcp_nao_expoe_aprovacao_nem_kill_switch() {
    let db = temp_db("lista");
    let mut mcp = Mcp::start(&db);
    mcp.call("initialize", json!({}));
    let tools = mcp.call("tools/list", json!({}));
    let names: Vec<String> = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    assert!(names.contains(&"trade.propose".to_string()));
    assert!(names.contains(&"killswitch.get".to_string()));
    for proibida in ["trade.approve", "trade.reject", "killswitch.set"] {
        assert!(!names.contains(&proibida.to_string()), "{proibida} exposta no MCP");
    }
    // chamar mesmo assim não faz nada
    let r = mcp.tool("trade.approve", json!({ "intent_id": "x", "code": "123456" }));
    assert!(r["error"].as_str().unwrap_or("").contains("desconhecida"), "{r}");
    let r = mcp.tool("killswitch.set", json!({ "enabled": true }));
    assert!(r["error"].as_str().unwrap_or("").contains("desconhecida"), "{r}");
    let ks = mcp.tool("killswitch.get", json!({}));
    assert_eq!(ks["enabled"], json!(false));
    let _ = std::fs::remove_file(&db);
}

#[test]
fn agente_nao_aprova_a_propria_proposta() {
    let db = temp_db("autoaprova");
    // operador libera a operação na tela
    GovernanceStore::open(&db, Role::Operator).unwrap().kill_switch_release().unwrap();

    let mut mcp = Mcp::start(&db);
    mcp.call("initialize", json!({}));
    let p = mcp.tool(
        "trade.propose",
        json!({ "symbol": "WDOF27", "side": "buy", "quantity": 1,
                "ref_price_micros": 5_000_000_000_i64, "rationale": "teste" }),
    );
    // sem MT5 o patrimônio é desconhecido e o risco reprova (fail-closed);
    // em nenhum caso volta código de aprovação
    assert!(p.get("approval_code").is_none(), "{p}");
    assert!(!p.to_string().contains("approval_code"));

    // uma proposta que o risco aprovou fica em Draft (criada pelo agente
    // direto no banco, com patrimônio informado)
    let agent = GovernanceStore::open(&db, Role::Agent).unwrap();
    let wf = GovernedWorkflow::new(&agent, RiskPolicy::default());
    let proposal = TradeProposal {
        spec: Default::default(),
        id: "p-agente".into(),
        symbol: "WDOF27".into(),
        side: Side::Buy,
        quantity: 1,
        ref_price_micros: 5_000_000_000,
        contract_multiplier: 1.0,
        rationale: "teste".into(),
        source: "ai-local".into(),
        created_at: chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
    };
    let intent_id = match wf
        .submit(&proposal, PortfolioContext { portfolio_value_micros: 100_000_000_000 })
        .unwrap()
    {
        Submission::PendingApproval { intent } => intent.id,
        other => panic!("{other:?}"),
    };
    // o agente não aprova pelo banco
    assert!(agent.set_intent_status(&intent_id, IntentStatus::Approved).is_err());
    // e o MCP não envia uma intenção em Draft
    let r = mcp.tool("trade.execute", json!({ "intent_id": intent_id }));
    assert!(r.get("error").is_some(), "{r}");
    assert_eq!(agent.intent_status(&intent_id).unwrap(), IntentStatus::Draft);
    let _ = std::fs::remove_file(&db);
}
