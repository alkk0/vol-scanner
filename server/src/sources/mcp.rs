//! Appel d'un outil sur un serveur MCP public (JSON-RPC sur HTTP) : c'est la porte que Kiwi.com et Skiplagged
//! ouvrent officiellement aux programmes, sans compte ni clé.

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::time::Duration;

pub async fn appeler(http: &reqwest::Client, adresse: &str, outil: &str, arguments: Value) -> Result<Value> {
    let corps = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": outil, "arguments": arguments } });
    for essai in 0..2 {
        let r = http
            .post(adresse)
            .header("Accept", "application/json, text/event-stream")
            .json(&corps)
            .send()
            .await?;
        let statut = r.status();
        if statut.as_u16() == 429 {
            bail!("trop de demandes, réessaie plus tard");
        }
        if statut.is_server_error() && essai == 0 {
            tokio::time::sleep(Duration::from_secs(2)).await;
            continue;
        }
        if !statut.is_success() {
            bail!("réponse {statut}");
        }
        return lire(&r.text().await?);
    }
    bail!("pas de réponse")
}

/// La réponse arrive en JSON simple ou en flux d'événements (lignes « data: »).
fn lire(texte: &str) -> Result<Value> {
    let brut = texte.lines().filter_map(|l| l.strip_prefix("data:")).next_back().unwrap_or(texte);
    let v: Value = serde_json::from_str(brut.trim()).map_err(|e| anyhow!("réponse illisible ({e})"))?;
    if let Some(m) = v["error"]["message"].as_str() {
        bail!("{m}");
    }
    let r = &v["result"];
    let contenu = r["content"][0]["text"].as_str().unwrap_or("");
    if r["isError"].as_bool() == Some(true) {
        bail!("{}", contenu.chars().take(160).collect::<String>());
    }
    if r["structuredContent"].is_object() {
        return Ok(r["structuredContent"].clone());
    }
    serde_json::from_str(contenu).map_err(|_| anyhow!("{}", contenu.chars().take(160).collect::<String>()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_les_deux_formats() {
        let flux = "event: message\ndata: {\"result\":{\"structuredContent\":{\"a\":1}}}\n\n";
        assert_eq!(lire(flux).unwrap()["a"], 1);
        assert_eq!(lire("{\"result\":{\"content\":[{\"text\":\"{\\\"a\\\":2}\"}]}}").unwrap()["a"], 2);
        assert!(lire("{\"result\":{\"isError\":true,\"content\":[{\"text\":\"non\"}]}}").is_err());
        assert!(lire("{\"error\":{\"message\":\"x\"}}").is_err());
    }
}
