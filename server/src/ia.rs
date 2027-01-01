//! IA par une API compatible OpenAI (Groq gratuit par défaut).
//! Réglages : ia_url (« groq » ou une adresse), ia_cle, ia_modele (plusieurs, séparés par des virgules).
//! Quand un modèle a épuisé son quota (429 avec une longue attente), on passe au suivant.

use crate::App;
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

static EPUISES: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

fn epuise(modele: &str) -> bool {
    let g = EPUISES.lock().unwrap_or_else(|e| e.into_inner());
    g.as_ref().and_then(|m| m.get(modele)).map(|t| *t > Instant::now()).unwrap_or(false)
}

fn marquer_epuise(modele: &str, secondes: f64) {
    let mut g = EPUISES.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(HashMap::new)
        .insert(modele.to_string(), Instant::now() + Duration::from_secs_f64(secondes));
}

pub fn configuree(app: &App) -> bool {
    !app.reglage("ia_cle").is_empty()
}

fn url(app: &App) -> String {
    let u = app.reglage("ia_url");
    let base = match u.to_lowercase().as_str() {
        "" | "groq" => "https://api.groq.com/openai/v1".to_string(),
        "gemini" => "https://generativelanguage.googleapis.com/v1beta/openai".to_string(),
        "mistral" => "https://api.mistral.ai/v1".to_string(),
        "openrouter" => "https://openrouter.ai/api/v1".to_string(),
        _ => u.clone(),
    };
    format!("{}/chat/completions", base.trim_end_matches('/'))
}

/// Délai demandé par l'API : en-tête retry-after, ou « try again in 7m12.5s » dans le message (Groq).
fn attente(entetes: &reqwest::header::HeaderMap, message: &str) -> f64 {
    let mut a: f64 = entetes
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0);
    if let Some(i) = message.find("try again in") {
        let reste = &message[i + 12..];
        let mut total = 0.0;
        let mut nombre = String::new();
        for ch in reste.trim_start().chars() {
            if ch.is_ascii_digit() || ch == '.' {
                nombre.push(ch);
            } else if ch == 'h' || ch == 'm' || ch == 's' {
                let x: f64 = nombre.parse().unwrap_or(0.0);
                total += match ch {
                    'h' => x * 3600.0,
                    'm' => x * 60.0,
                    _ => x,
                };
                nombre.clear();
                if ch == 's' {
                    break;
                }
            } else {
                break;
            }
        }
        a = a.max(total);
    }
    if a <= 0.0 {
        20.0
    } else {
        a
    }
}

enum Echec {
    Quota(f64),
    Autre(String),
}

async fn essai(app: &App, modele: &str, systeme: &str, demande: &str, max_tokens: u32, en_json: bool) -> Result<String, Echec> {
    let adresse = url(app);
    let mut corps = json!({
        "model": modele,
        "messages": [{"role": "system", "content": systeme}, {"role": "user", "content": demande}],
        "temperature": 0.3,
        "max_tokens": max_tokens,
    });
    if en_json {
        corps["response_format"] = json!({"type": "json_object"});
    }
    if modele.contains("gpt-oss") {
        corps["reasoning_effort"] = json!("low");
    } else if modele.contains("qwen") && adresse.contains("groq") {
        corps["reasoning_effort"] = json!("none");
    }
    let mut attendu = 0.0;
    let mut derniere = String::new();
    for _ in 0..5 {
        let r = app
            .http
            .post(&adresse)
            .bearer_auth(app.reglage("ia_cle"))
            .timeout(Duration::from_secs(120))
            .json(&corps)
            .send()
            .await
            .map_err(|e| Echec::Autre(e.to_string()))?;
        let statut = r.status();
        let entetes = r.headers().clone();
        let texte = r.text().await.unwrap_or_default();
        if statut.as_u16() == 429 || statut.is_server_error() {
            let a = attente(&entetes, &texte);
            if a > 60.0 || attendu + a > 150.0 {
                return Err(Echec::Quota(a.max(300.0)));
            }
            tracing::info!("IA : {statut} de {modele}, nouvel essai dans {a:.0} s");
            tokio::time::sleep(Duration::from_secs_f64(a)).await;
            attendu += a;
            continue;
        }
        if statut.is_client_error() {
            derniere = format!("{statut} {}", texte.chars().take(300).collect::<String>());
            if statut.as_u16() == 400 && texte.to_lowercase().contains("json") {
                continue; // JSON invalide produit par le modèle : on redemande
            }
            return Err(Echec::Autre(derniere));
        }
        let v: Value = serde_json::from_str(&texte).map_err(|e| Echec::Autre(e.to_string()))?;
        let contenu = v["choices"][0]["message"]["content"].as_str().unwrap_or("").trim().to_string();
        if contenu.is_empty() {
            derniere = "réponse vide".into();
            continue;
        }
        tracing::info!("IA : {modele}, {} jetons", v["usage"]["total_tokens"]);
        return Ok(contenu);
    }
    Err(Echec::Autre(if derniere.is_empty() { "trop d'essais".into() } else { derniere }))
}

pub async fn demander(app: &App, systeme: &str, demande: &str, max_tokens: u32, en_json: bool) -> Result<String> {
    if !configuree(app) {
        bail!("Pas de clé IA (Réglages ou IA_CLE dans .env)");
    }
    let modeles: Vec<String> = app
        .reglage("ia_modele")
        .split(',')
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())
        .collect();
    let mut derniere = String::from("tous les modèles ont épuisé leur quota");
    for m in &modeles {
        if epuise(m) {
            continue;
        }
        match essai(app, m, systeme, demande, max_tokens, en_json).await {
            Ok(t) => return Ok(t),
            Err(Echec::Quota(s)) => {
                tracing::warn!("IA : quota de {m} épuisé, pause de {s:.0} s");
                marquer_epuise(m, s);
            }
            Err(Echec::Autre(e)) => {
                tracing::warn!("IA : {m} : {e}");
                derniere = e;
            }
        }
    }
    Err(anyhow!("IA indisponible ({derniere})"))
}

/// Demande une réponse JSON et la lit, même entourée de texte ou de ```json.
pub async fn json(app: &App, systeme: &str, demande: &str, max_tokens: u32) -> Result<Value> {
    let t = demander(app, systeme, demande, max_tokens, true).await?;
    let (Some(a), Some(b)) = (t.find('{'), t.rfind('}')) else {
        bail!("réponse de l'IA sans JSON")
    };
    Ok(serde_json::from_str(&t[a..=b])?)
}
